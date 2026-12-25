//! Alex's Caves 2.0.2 Corrodent: fear, safe soil routes and frame-eight bite.
mod burrow;

use crate::burrow_terrain;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        EntityChange, EntityView, MobNavigator, NavigationQuery, SET_HEAD_YAW, SET_MOTION, SET_YAW,
        Vec3, native_target_predicate,
    },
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
    for extension in [
        WorldExtension::DescribeState,
        WorldExtension::CollisionShape,
        WorldExtension::FluidId,
        WorldExtension::MobWorldQueries,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::RidingQueries)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    entities::require()?.require_extension(EntitiesExtension::IncomingDamage)?;
    entities::require()?.require_extension(EntitiesExtension::CombatRandom)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mobs::require_physics()?;
    moddedmc_api::tags::require()?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::RandomGroundAway)?;
    ai.require_extension(MobAiExtension::BoundedRoutes)?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpactActions)?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    effects::require()?.require_entity_sound()
}

/// A released Corrodent subtracts five from the inherited integer fall damage.
/// The native hurt callback is after fall calculation and before mitigation.
pub(crate) fn before_hurt(mob: Entity<'_>, source: &str, amount: f32) -> bool {
    match source {
        "minecraft:in_wall" => false,
        "minecraft:fall" if amount.is_finite() && amount <= 5. => false,
        "minecraft:fall" if amount.is_finite() => {
            // A failed optional write leaves the native amount unchanged.
            let _ = mob.set_incoming_damage(amount - 5.);
            true
        }
        _ => true,
    }
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.on_hurt(reg, ID, crate::mob_catalog::before_hurt)?;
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
    // Suppress the entire sky channel: released fear is block light, not daylight.
    world.raw_brightness(Pos::from_coords(position), 15)
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}

fn distance_squared(vector: [f64; 3]) -> f64 {
    vector.into_iter().map(|axis| axis * axis).sum()
}

fn hostile_target(mob: Entity<'_>) -> Option<i32> {
    let target = mob_ai::require().ok()?.target(mob)?;
    let facts = mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, target);
    (facts & native_target_predicate::CAN_ATTACK != 0).then_some(target)
}

fn prey_position(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    entities::require()
        .ok()?
        .with_entity(world, hostile_target(mob)?, |target| {
            target.view().map(|view| view.position)
        })?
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
    fear_active: bool,
    dark_site: Option<[f64; 3]>,
    last_fear_pos: Option<Pos>,
    next_fear_probe: i64,
    strike: Option<Strike>,
    target: Option<i32>,
    next_burrow_probe: i64,
    after_bite: Option<burrow::Mode>,
    dig: Option<burrow::Dig>,
}

impl GroundEncounter {
    fn can_run(&self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(body)) = (world.game_time(), mob.view()) else {
            return false;
        };
        if self.dig.is_some()
            || self.fear_active
            || burrow::active(world, mob)
            || mob.in_wall() == Some(true)
        {
            return true;
        }
        match block_light(world, body.position) {
            Some(8..=15) => true,
            Some(_) => now >= self.avoid_until && hostile_target(mob).is_some(),
            None => false,
        }
    }

    fn attempt_dig(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        ai: MobAi,
        now: i64,
        mode: burrow::Mode,
        prey: Option<[f64; 3]>,
    ) -> bool {
        let Some(dig) = burrow::Dig::begin(world, mob, now, mode, prey) else {
            return false;
        };
        ai.stop(mob);
        ai.strafe(mob, 0., 0.);
        self.strike = None;
        self.dig = Some(dig);
        true
    }

    fn run_dark(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        ai: MobAi,
        view: EntityView,
        now: i64,
    ) {
        self.fear_active = true;
        self.avoid_until = now.saturating_add(50);
        self.strike = None;
        if let Some(to) = self
            .dark_site
            .filter(|to| distance_squared(delta(view.position, *to)) >= 6.)
        {
            let [dx, _, dz] = delta(view.position, to);
            let yaw = (-dz.atan2(-dx).to_degrees()) as f32;
            ai.stop(mob);
            mob.change(&EntityChange {
                mask: SET_YAW | SET_HEAD_YAW,
                yaw,
                head_yaw: yaw,
                ..Default::default()
            });
            ai.strafe(mob, -1., 0.);
            if view.on_ground && now >= self.next_fear_probe {
                self.next_fear_probe = now + 21;
                let current = Pos::from_coords(view.position);
                let stuck = self
                    .last_fear_pos
                    .is_some_and(|before| burrow_terrain::squared(before, current) < 2.25);
                self.last_fear_pos = Some(current);
                if stuck {
                    self.attempt_dig(world, mob, ai, now, burrow::Mode::Evade, None);
                }
            }
            return;
        }
        self.dark_site = (0..15).find_map(|_| {
            let to = ai.random_ground_away(mob, 30, 15, view.position)?;
            (block_light(world, to).is_some_and(|light| light < 7)
                && distance_squared(delta(view.position, to)) >= 6.)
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
        let width = own_box.max[0] - own_box.min[0];
        let width_sum = width + prey_box.max[0] - prey_box.min[0];
        let reach = width_sum + 1.;
        let distance = distance_squared(direction);
        let close = distance < reach * reach;
        let sees = ai.can_see(mob, target);
        if self.target != Some(target.id()) {
            self.target = Some(target.id());
            self.next_burrow_probe = now + 42;
            self.strike = None;
            self.after_bite = None;
        }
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
            if let Some(mode) = self.after_bite.take()
                && self.attempt_dig(world, mob, ai, now, mode, Some(prey.position))
            {
                return;
            }
        }
        if self.strike.is_none() && now >= self.next_burrow_probe {
            self.next_burrow_probe = now + 42;
            if own.on_ground
                && distance > width_sum * width_sum
                && (!route_to(ai, mob, prey.position, width as f32)
                    || distance > 400.
                    || mob.combat_random_int(20) == Some(0))
                && self.attempt_dig(
                    world,
                    mob,
                    ai,
                    now,
                    burrow::Mode::Evade,
                    Some(prey.position),
                )
            {
                return;
            }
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
                bite(
                    world,
                    mob,
                    target,
                    ai,
                    base as f32 * 1.5,
                    [direction[0], direction[2]],
                );
                self.after_bite = Some(burrow::Mode::Hunt);
            }
            if mob.combat_random_int(2) == Some(0) {
                self.after_bite = Some(burrow::Mode::Evade);
            }
        }
        if close {
            ai.stop(mob);
            // The release winds up even if a new wall blocks the target;
            // actual damage/knockback require visibility at frame eight.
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

/// The release compares its actual last path node with the prey's integer block.
/// Native path diagnostics report Manhattan distance; reverse the existing
/// bounded endpoint's width offset and use the released squared distance.
fn route_to(ai: MobAi, mob: Entity<'_>, target: [f64; 3], width: f32) -> bool {
    let query = NavigationQuery {
        target: Vec3(target),
        max_nodes: u16::MAX,
        avoid_water: false,
    };
    let Some(route) = ai.navigation_route(mob, query) else {
        // No confirmed path, but an unavailable native terrain query cannot
        // by itself authorize tunnelling.
        return ai.navigation_reaches(mob, target, 3.) != Some(false);
    };
    let offset = f64::from((width + 1.) as i32) * 0.5;
    let endpoint = route.endpoint.0;
    let node = Pos::from_coords([endpoint[0] - offset, endpoint[1], endpoint[2] - offset]);
    burrow_terrain::squared(node, Pos::from_coords(target)) <= 3.
}

fn bite(
    world: World<'_>,
    source: Entity<'_>,
    target: Entity<'_>,
    ai: MobAi,
    damage: f32,
    direction: [f64; 2],
) {
    ai.attack(world, source, target.id(), damage);
    if let Ok(native) = mobs::require() {
        native.projectile_knockback(target, 0.65, direction, None);
    }
    // The original uses the target's real post-knockback delta, and applies
    // half of this actual strike to the living target's actual vehicle.
    let (Some(vehicle), Some(view), Ok(entities)) =
        (target.vehicle(), target.view(), entities::require())
    else {
        return;
    };
    entities.with_entity(world, vehicle, |actor| {
        actor.change(&EntityChange {
            mask: SET_MOTION,
            motion: view.motion,
            ..Default::default()
        });
        actor.hurt_by(source.id(), "minecraft:mob_attack", damage * 0.5);
    });
}

impl StatefulGoal for GroundEncounter {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if self.can_run(world, mob) {
            return true;
        }
        let (Some(now), Some(view), Ok(api)) = (world.game_time(), mob.view(), mobs::require())
        else {
            return false;
        };
        if hostile_target(mob).is_some()
            || mob.vehicle().is_some()
            || !api.passengers(mob).is_empty()
            || !view.on_ground
            || mob.combat_random_int(20) != Some(0)
        {
            return false;
        }
        self.dig = burrow::Dig::begin(world, mob, now, burrow::Mode::Idle, None);
        self.dig.is_some()
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_run(world, mob)
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(view), Some(now), Ok(ai)) = (mob.view(), world.game_time(), mob_ai::require())
        else {
            return;
        };
        if let Some(dig) = &mut self.dig {
            ai.stop(mob);
            if !dig.update(world, mob, view, now, prey_position(world, mob)) {
                self.dig = None;
            }
            return;
        }
        if mob.in_wall() == Some(true) {
            self.attempt_dig(
                world,
                mob,
                ai,
                now,
                burrow::Mode::Surface,
                prey_position(world, mob),
            );
            return;
        }
        if block_light(world, view.position).is_some_and(|light| light > 7) {
            self.run_dark(world, mob, ai, view, now);
            return;
        }
        if self.fear_active {
            self.fear_active = false;
            self.dark_site = None;
            self.last_fear_pos = None;
            self.next_fear_probe = now + 21;
            ai.strafe(mob, 0., 0.);
            if view.on_ground {
                self.avoid_until = now + 50;
                self.attempt_dig(world, mob, ai, now, burrow::Mode::Evade, None);
            }
            return;
        }
        if now >= self.avoid_until
            && let Some(target) = hostile_target(mob)
            && let Ok(entities) = entities::require()
        {
            entities.with_entity(world, target, |victim| {
                self.fight(world, mob, victim, ai, now)
            });
        }
    }
    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.fear_active = false;
        self.dark_site = None;
        self.last_fear_pos = None;
        self.strike = None;
        self.target = None;
        self.after_bite = None;
        self.dig = None;
        burrow::forget(world, mob);
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
            ai.strafe(mob, 0., 0.);
        }
    }
}

pub(crate) fn travel(world: World<'_>, mob: Entity<'_>) -> bool {
    burrow::travel(world, mob)
}
