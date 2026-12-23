//! WatcherEntity and WatcherAttackGoal, Alex's Caves 2.0.2.

mod possession;

use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, MobNavigator, SET_MOTION, SET_YAW, native_target_predicate},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{
        self, Goal, MobAi, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control,
    },
    mobs::{self, MobMoveTarget, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:watcher";
const ATTACK_SOUND: &str = "alexscaves:watcher_attack";
const ATTACK_LENGTH: i64 = 15;
const ATTACK_FRAME: i64 = 8;
const GROUND_ERROR: f32 = 1.732_050_8;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    possession::require()?;
    let api = entities::require()?;
    api.require_extension(EntitiesExtension::CombatRandom)?;
    api.require_extension(EntitiesExtension::CollisionBox)?;
    api.require_extension(EntitiesExtension::Movement)?;
    let ai = mob_ai::require()?;
    for extension in [
        MobAiExtension::Combat,
        MobAiExtension::NavigationQueries,
        MobAiExtension::RuntimeNavigator,
        MobAiExtension::RandomGroundPosition,
    ] {
        ai.require_extension(extension)?;
    }
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpactActions)?;
    mobs::require_behavior()?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    ai.on_hurt(reg, ID, crate::mob_catalog::before_hurt)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, ID, crate::mob_catalog::move_control)?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    goals.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 3, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
    timed.add_stroll(reg, ID, 3, 1., 100)?;
    timed.add_target(
        reg,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: false,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Hunt>(
            reg,
            &Goal {
                kind: ID,
                key: 0x7761_7463_6868_756e,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )
}

pub(crate) fn accepts_retaliation(candidate: Entity<'_>) -> bool {
    !matches!(
        crate::mob_catalog::logical_entity_id(candidate),
        crate::underzealot::ID | crate::forsaken::ID | ID
    )
}

fn native_can_attack(mob: Entity<'_>, target: i32) -> bool {
    mob_ai::require_goal_control()
        .is_ok_and(|c| c.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK != 0)
}

// A navigator lease lives only as long as the goal, never in the mob's saved
// data. The movement callback otherwise delegates to the ordinary controller.
fn shade_index<T>(action: impl FnOnce(&mut HashSet<[u8; 16]>) -> T) -> T {
    static SHADE: OnceLock<Mutex<HashSet<[u8; 16]>>> = OnceLock::new();
    let mut index = SHADE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    action(&mut index)
}

#[derive(Default)]
struct Shade(Option<[u8; 16]>);

impl Shade {
    fn clear(&mut self) {
        if let Some(id) = self.0.take() {
            shade_index(|active| active.remove(&id));
        }
    }

    fn set(&mut self, mob: Entity<'_>, ai: MobAi, flying: bool) {
        if flying == self.0.is_some() {
            return;
        }
        if !flying {
            if ai.set_navigator(mob, MobNavigator::Ground) {
                self.clear();
            }
        } else if let Some(id) = mobs::require().ok().and_then(|api| api.uuid(mob))
            && ai.set_navigator(mob, MobNavigator::Flying)
        {
            self.0 = Some(id);
            shade_index(|active| active.insert(id));
        }
    }
}

impl Drop for Shade {
    fn drop(&mut self) {
        self.clear();
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn length(vector: [f64; 3]) -> f64 {
    vector.iter().map(|v| v * v).sum::<f64>().sqrt()
}

pub(crate) fn move_control(mob: Entity<'_>, waypoint: Option<MobMoveTarget>) -> bool {
    let Some(id) = mobs::require().ok().and_then(|api| api.uuid(mob)) else {
        return false;
    };
    if !shade_index(|active| active.contains(&id)) {
        return false;
    }
    let (Some(waypoint), Some(view), Some(body)) = (waypoint, mob.view(), mob.body()) else {
        // No waypoint (including the explicit retreat): don't hand the
        // flying body back to the standard ground movement controller.
        return true;
    };
    let direction = delta(view.position, waypoint.position);
    let span = length(direction);
    if span <= f64::EPSILON {
        return true;
    }
    let mut motion: [f64; 3] =
        std::array::from_fn(|i| view.motion[i] + direction[i] * waypoint.speed * 0.025 / span);
    motion[1] += 0.08 + direction[1] / span * 0.1;
    let width = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
    let turn = span >= width && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none());
    mob.change(&EntityChange {
        mask: if turn {
            SET_MOTION | SET_YAW
        } else {
            SET_MOTION
        },
        motion,
        yaw: -(motion[0].atan2(motion[2]).to_degrees() as f32),
        ..Default::default()
    });
    true
}

#[derive(Clone, Copy)]
struct Strike {
    quarry: i32,
    starts: i64,
    paid: bool,
}

#[derive(Default)]
struct Hunt {
    shade: Shade,
    possession: possession::Possession,
    check_path_at: i64,
    can_ground: bool,
    strike: Option<Strike>,
    retreat: Option<([f64; 3], i64)>,
}

impl Hunt {
    fn retained_target(mob: Entity<'_>) -> Option<i32> {
        let target = mob_ai::require().ok()?.target(mob)?;
        native_can_attack(mob, target).then_some(target)
    }

    fn play(mob: Entity<'_>, world: World<'_>) {
        if let Ok(fx) = effects::require() {
            fx.play_entity_sound(world, mob.id(), ATTACK_SOUND, SOUND_HOSTILE, 1., 1.);
        }
    }

    fn choose_retreat(
        mob: Entity<'_>,
        ai: MobAi,
        origin: [f64; 3],
        quarry: [f64; 3],
    ) -> Option<[f64; 3]> {
        let away = delta(quarry, origin);
        (0..15).find_map(|_| {
            let candidate = ai.random_ground_position(mob, 30, 15, false)?;
            let step = delta(origin, candidate);
            (step[0] * away[0] + step[2] * away[2] > 0. && length(step) > 1.).then_some(candidate)
        })
    }

    fn update(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        victim: Entity<'_>,
        now: i64,
        ai: MobAi,
    ) {
        let (Some(own), Some(target), Some(own_body), Some(their_body)) =
            (mob.view(), victim.view(), mob.body(), victim.body())
        else {
            return;
        };
        if !accepts_retaliation(victim) {
            return;
        }
        let gap = length(delta(own.position, target.position));
        self.possession.observe(world, mob, victim, now, gap);
        let visible = ai.can_see(mob, victim);
        let head = (their_body.min[1] + their_body.max[1]) * 0.5;
        ai.look_at(mob, [target.position[0], head, target.position[2]]);
        let retreating = if let Some((destination, until)) = self.retreat
            && until > now
            && length(delta(own.position, destination)) > 1.
        {
            let step = delta(own.position, destination);
            let distance = length(step);
            self.shade.set(mob, ai, true);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: std::array::from_fn(|i| own.motion[i] + step[i] * 0.2 / distance),
                ..Default::default()
            });
            true
        } else {
            self.retreat = None;
            false
        };
        if retreating {
            return;
        }
        if now >= self.check_path_at {
            // The original checks its independent ground navigator even when
            // in shade. Preview with the ground profile, then restore the
            // winning mode; this host doesn't keep both paths cached.
            self.shade.set(mob, ai, false);
            self.can_ground =
                ai.navigation_reaches(mob, target.position, GROUND_ERROR) == Some(true);
            self.check_path_at = now + i64::from(10 + mob.combat_random_int(40).unwrap_or(0));
        }
        self.shade
            .set(mob, ai, !self.can_ground && !(gap < 6. && visible));

        // Both arm animations last 15 ticks and use the same one strike on
        // frame eight. Never transfer a committed wind-up to a new quarry.
        if self
            .strike
            .is_some_and(|phase| now - phase.starts >= ATTACK_LENGTH || phase.quarry != victim.id())
        {
            self.strike = None;
        }
        let reach = own_body.max[0] - own_body.min[0] + their_body.max[0] - their_body.min[0] + 0.5;
        if let Some(phase) = &mut self.strike
            && now - phase.starts >= ATTACK_FRAME
            && !phase.paid
        {
            phase.paid = true;
            if gap <= reach && visible {
                if let Some(amount) = mob.attribute_value("minecraft:attack_damage") {
                    ai.attack(world, mob, victim.id(), amount as f32);
                }
                if let Ok(api) = mobs::require() {
                    api.projectile_knockback(
                        victim,
                        0.5,
                        [
                            target.position[0] - own.position[0],
                            target.position[2] - own.position[2],
                        ],
                        None,
                    );
                }
                self.retreat =
                    Self::choose_retreat(mob, ai, own.position, target.position).map(|to| {
                        (
                            to,
                            now + i64::from(30 + mob.combat_random_int(30).unwrap_or(0)),
                        )
                    });
                ai.stop(mob);
                return;
            }
        }
        if gap > reach {
            ai.walk_to(mob, target.position, 1.);
        } else if visible {
            ai.stop(mob);
            if self.strike.is_none() {
                self.strike = Some(Strike {
                    quarry: victim.id(),
                    starts: now,
                    paid: false,
                });
                Self::play(mob, world);
            }
        }
    }
}

impl StatefulGoal for Hunt {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        Self::retained_target(mob).is_some()
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        Self::retained_target(mob).is_some()
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.check_path_at = 0;
        self.can_ground = false;
        self.retreat = None;
        self.strike = None;
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Some(now) = world.game_time() {
            self.possession.finish(world, mob, now);
        }
        if let Ok(ai) = mob_ai::require() {
            self.shade.set(mob, ai, false);
            ai.stop(mob);
        }
        self.retreat = None;
        self.strike = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(now), Ok(ai), Ok(api)) = (
            Self::retained_target(mob),
            world.game_time(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        api.with_entity(world, id, |victim| self.update(world, mob, victim, now, ai));
    }
}
