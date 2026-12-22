//! Above-ground Corrodent combat and block-light aversion from Alex's Caves 2.0.2.
//! Subterranean routing and native multipart art are separate release mechanics.

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{EntityChange, MobNavigator, SET_HEAD_YAW, SET_YAW, native_target_predicate},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{
        self, Goal, MobAi, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control,
    },
    mobs::{self, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:corrodent";
const BITE: &str = "alexscaves:corrodent_attack";
const BITE_HIT: i64 = 8;
const BITE_WINDOW: i64 = 15;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::RawBrightness)?;
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::RandomGroundPosition)?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpactActions)?;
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
        8,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 9, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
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
    timed.add_stroll(reg, ID, 7, 1., 20)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<GroundEncounter>(
            reg,
            &Goal {
                kind: ID,
                key: 0x636f_7272_6f67_7264,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )
}

fn block_light(world: World<'_>, position: [f64; 3]) -> Option<u8> {
    let [x, y, z] = position.map(|axis| axis.floor() as i32);
    // Suppressing the complete 15-point sky channel leaves native propagated
    // block-light only, including light from real placed or switched blocks.
    world.raw_brightness(Pos { x, y, z }, 15)
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}

fn distance_squared(vector: [f64; 3]) -> f64 {
    vector.iter().map(|axis| axis * axis).sum()
}

fn hostile_target(mob: Entity<'_>) -> Option<i32> {
    let target = mob_ai::require().ok()?.target(mob)?;
    let facts = mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, target);
    (facts & native_target_predicate::CAN_ATTACK != 0).then_some(target)
}

#[derive(Clone, Copy)]
struct Strike {
    target: i32,
    start: i64,
    spent: bool,
}

#[derive(Default)]
struct GroundEncounter {
    avoid_until: i64,
    dark_site: Option<[f64; 3]>,
    strike: Option<Strike>,
}

impl GroundEncounter {
    fn can_run(&self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(body)) = (world.game_time(), mob.view()) else {
            return false;
        };
        match block_light(world, body.position) {
            Some(8..=15) => true,
            Some(_) => now >= self.avoid_until && hostile_target(mob).is_some(),
            None => false,
        }
    }

    fn run_dark(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        ai: MobAi,
        position: [f64; 3],
        now: i64,
    ) {
        self.avoid_until = now.saturating_add(50);
        self.strike = None;
        if let Some(to) = self.dark_site.filter(|to| {
            distance_squared(delta(position, *to)) >= 6.
                && block_light(world, *to).is_some_and(|light| light < 7)
        }) {
            let [dx, _, dz] = delta(position, to);
            // Java rotates the destination vector by +90 degrees before
            // applying the backwards scuttle. Preserve that movement mode.
            let yaw = (-dz.atan2(-dx).to_degrees()) as f32;
            ai.stop(mob);
            mob.change(&EntityChange {
                mask: SET_YAW | SET_HEAD_YAW,
                yaw,
                head_yaw: yaw,
                ..Default::default()
            });
            ai.strafe(mob, -1., 0.);
            return;
        }

        self.dark_site = (0..15).find_map(|_| {
            let to = ai.random_ground_position(mob, 30, 15, false)?;
            (block_light(world, to).is_some_and(|light| light < 7)
                && distance_squared(delta(position, to)) >= 6.)
                .then_some(to)
        });
    }

    fn fight(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        target: Entity<'_>,
        ai: MobAi,
        now: i64,
    ) {
        let (Some(own), Some(prey), Some(own_box), Some(prey_box)) =
            (mob.view(), target.view(), mob.body(), target.body())
        else {
            return;
        };
        let direction = delta(own.position, prey.position);
        let reach = own_box.max[0] - own_box.min[0] + prey_box.max[0] - prey_box.min[0] + 1.;
        let sees = ai.can_see(mob, target);
        let close = distance_squared(direction) < reach * reach;
        ai.look_at(
            mob,
            [
                prey.position[0],
                (prey_box.min[1] + prey_box.max[1]) * 0.5,
                prey.position[2],
            ],
        );
        if self
            .strike
            .is_some_and(|phase| now - phase.start >= BITE_WINDOW || phase.target != target.id())
        {
            self.strike = None;
        }
        if let Some(phase) = &mut self.strike
            && !phase.spent
            && now - phase.start >= BITE_HIT
        {
            phase.spent = true;
            if close
                && sees
                && let Some(base) = mob.attribute_value("minecraft:attack_damage")
            {
                ai.attack(world, mob, target.id(), base as f32 * 1.5);
                if let Ok(native) = mobs::require() {
                    native.projectile_knockback(target, 0.65, [direction[0], direction[2]], None);
                }
            }
        }
        if close && sees {
            ai.stop(mob);
            if self.strike.is_none() {
                self.strike = Some(Strike {
                    target: target.id(),
                    start: now,
                    spent: false,
                });
                if let Ok(sounds) = effects::require() {
                    sounds.play_entity_sound(world, mob.id(), BITE, SOUND_HOSTILE, 1., 1.);
                }
            }
        } else {
            ai.walk_to(mob, prey.position, 1.5);
        }
    }
}

impl StatefulGoal for GroundEncounter {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_run(world, mob)
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_run(world, mob)
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(state), Some(now), Ok(ai)) = (mob.view(), world.game_time(), mob_ai::require())
        else {
            return;
        };
        if block_light(world, state.position).is_some_and(|light| light > 7) {
            self.run_dark(world, mob, ai, state.position, now);
        } else if now >= self.avoid_until
            && let Some(target) = hostile_target(mob)
            && let Ok(entities) = entities::require()
        {
            self.dark_site = None;
            entities.with_entity(world, target, |victim| {
                self.fight(world, mob, victim, ai, now)
            });
        }
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.dark_site = None;
        self.strike = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
            ai.strafe(mob, 0., 0.);
        }
    }
}
