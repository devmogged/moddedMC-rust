//! Alex's Caves 2.0.2 TremorsaurusMeleeGoal and the ordinary wild hunt.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, EntityBody, EntityChange, EntityView, goal_control, native_target_predicate},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, MobAiExtension, StatefulGoal},
    mobs::{self, MobsExtension},
    tags,
};

use crate::mob_catalog::logical_entity_id;

const ID: &str = "alexscaves:tremorsaurus";
const STUNNED: &str = "alexscaves:stunned";
const MOVE: &str = "minecraft:movement_speed";
const RUN: &str = "alexscaves:tremorsaurus_running";
const BITE: &str = "alexscaves:tremorsaurus_bite";
const ROAR: &str = "alexscaves:tremorsaurus_roar";
const THROW: &str = "alexscaves:tremorsaurus_throw";
const RESISTS_ROAR: &str = "alexscaves:resists_tremorsaurus_roar";
const PLAYER: &str = "minecraft:player";
const LARGE_PREY: &str = "alexscaves:grottoceratops";
const FLYING_PREY: &str = "alexscaves:subterranodon";
const SCAVENGER: &str = "alexscaves:relicheirus";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::WorldRandom,
    ] {
        entities.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    for extension in [
        MobAiExtension::Combat,
        MobAiExtension::NavigationQueries,
        MobAiExtension::VanillaGoals,
    ] {
        ai.require_extension(extension)?;
    }
    ai.require_native_panic_state()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    let mobs = mobs::require()?;
    mobs.require_native_pet_state()?;
    mobs.require_extension(MobsExtension::EffectProjectiles)?;
    mobs::require_attribute_modifiers()?;
    effects::require()?.require_entity_sound()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    let target = |key, priority| Goal {
        kind: ID,
        key,
        priority,
        controls: goal_control::TARGET | goal_control::REDUCED_TICK,
    };
    goals.add::<Acquire<0>>(registry, &target(0x397e_f7c3_1bc9_d9aa, 1))?;
    goals.add::<Acquire<1>>(registry, &target(0x9d3b_c7c3_2cd8_cf10, 2))?;
    goals.add::<Acquire<2>>(registry, &target(0x26e1_7739_fd77_02bb, 3))?;
    goals.add::<Acquire<3>>(registry, &target(0x5c8e_64aa_a634_ac08, 4))?;
    goals.add::<Acquire<4>>(registry, &target(0xdc63_39fd_08cf_a6ad, 5))?;
    goals.add::<Hunt>(
        registry,
        &Goal {
            kind: ID,
            key: 0xd40d_6c83_1848_1e9e,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

fn wild(mob: Entity<'_>) -> bool {
    mobs::require().is_ok_and(|api| api.pet_owner(mob).is_none())
}

fn stunned(mob: Entity<'_>) -> bool {
    effects::require().is_ok_and(|fx| fx.effect_instance(mob, STUNNED).is_some())
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn eligible(mob: Entity<'_>, victim: Entity<'_>) -> bool {
    victim.id() != mob.id()
        && victim.flags() & ENTITY_ALIVE != 0
        && logical_entity_id(victim) != ID
        && mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, victim.id()) & native_target_predicate::CAN_ATTACK != 0
        })
}

const fn settings(kind: u8) -> (&'static str, i32, f64) {
    match kind {
        1 => (PLAYER, 50, 8.0),
        2 => (LARGE_PREY, 100, 32.0),
        3 => (FLYING_PREY, 50, 32.0),
        4 => (SCAVENGER, 250, 32.0),
        _ => ("", 0, 32.0),
    }
}

// The dedicated player acquisition must retain players in its census. Only
// the species-specific prey acquisitions can exclude them before evaluation.
const fn hunt_query_exclusions(kind: u8) -> u32 {
    if kind == 1 {
        abi::ENTITY_NON_LIVING
    } else {
        abi::ENTITY_NON_LIVING | abi::ENTITY_IS_PLAYER
    }
}

#[derive(Default)]
struct Acquire<const KIND: u8> {
    target: i32,
    last_hurt: Option<i32>,
}

impl<const KIND: u8> StatefulGoal for Acquire<KIND> {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(entities), Some(view), Some(body)) = (
            mob_ai::require(),
            entities::require(),
            mob.view(),
            mob.body(),
        ) else {
            return false;
        };
        if !wild(mob) || stunned(mob) {
            return false;
        }
        let (id, chance, range) = settings(KIND);
        if KIND == 0 {
            let Some((attacker, timestamp)) = ai.last_hurt_by(mob) else {
                return false;
            };
            if self.last_hurt == Some(timestamp) {
                return false;
            }
            self.last_hurt = Some(timestamp);
            if entities.with_entity(world, attacker, |victim| {
                eligible(mob, victim)
                    && victim.view().is_some_and(|target| {
                        dist2(view.position, target.position) <= range * range
                    })
            }) == Some(true)
            {
                self.target = attacker;
                return true;
            }
            return false;
        }
        if (KIND == 1
            && mobs::require()
                .ok()
                .and_then(|m| m.age(mob))
                .is_some_and(|age| age < 0))
            || world.random_int(chance) != Some(0)
        {
            return false;
        }

        let mut closest = range * range;
        self.target = 0;
        let min = body.min.map(|v| v - range);
        let max = body.max.map(|v| v + range);
        for candidate in entities.entities_matching(
            world,
            min,
            max,
            mob.id(),
            hunt_query_exclusions(KIND),
        ) {
            entities.with_entity(world, candidate, |victim| {
                let Some(target) = victim.view() else { return };
                let distance = dist2(view.position, target.position);
                if (distance < closest
                    || (distance == closest && (self.target == 0 || candidate < self.target)))
                    && logical_entity_id(victim) == id
                    && eligible(mob, victim)
                    && ai.can_see(mob, victim)
                    && (KIND != 1 || ai.navigation_reaches(mob, target.position, 1.0) == Some(true))
                {
                    self.target = candidate;
                    closest = distance;
                }
            });
        }
        self.target != 0
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.set_target(world, mob, Some(self.target));
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(entities), Some(view)) =
            (mob_ai::require(), entities::require(), mob.view())
        else {
            return false;
        };
        wild(mob)
            && !stunned(mob)
            && ai.target(mob) == Some(self.target)
            && entities.with_entity(world, self.target, |victim| {
                let range = settings(KIND).2;
                eligible(mob, victim)
                    && victim
                        .view()
                        .is_some_and(|v| dist2(view.position, v.position) <= range * range)
            }) == Some(true)
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require()
            && ai.target(mob) == Some(self.target)
        {
            ai.set_target(world, mob, None);
        }
        self.target = 0;
    }
}

#[derive(Clone, Copy, Default)]
enum Animation {
    #[default]
    Idle,
    Roar(u8),
    Bite(u8),
    Shake(u8),
}

#[derive(Default)]
struct Hunt {
    animation: Animation,
    next_roar: i32,
    scatter_until: i32,
    last_scare: Option<i32>,
    held: Option<i32>,
}

fn width(box_: EntityBody) -> f64 {
    box_.max[0] - box_.min[0]
}

fn choose_shake(baby: bool, flying: bool, small: bool, bite_roll: bool) -> bool {
    !baby && (flying || (small && !bite_roll))
}

fn set_motion(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: abi::SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str, volume: f32, pitch: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(world, mob.id(), id, SOUND_HOSTILE, volume, pitch);
    }
}

fn jaw(view: EntityView, eyes: f64, animation_tick: u8, actor_tick: i32) -> [f64; 3] {
    let angle = if (6..35).contains(&animation_tick) {
        0.8 * (f64::from(actor_tick) * 0.6).cos()
    } else {
        0.0
    };
    let rise = if animation_tick <= 5 {
        1.5 * f64::from(animation_tick) / 5.0
    } else {
        0.0
    };
    let (sin, cos) = angle.sin_cos();
    let p = (-f64::from(view.pitch)).to_radians();
    let y = (-f64::from(view.yaw)).to_radians();
    let x = 3.0 * sin;
    let z = 3.0 * cos;
    let dy = (-0.75 + rise) * p.cos() + z * p.sin();
    let dz = z * p.cos() - (-0.75 + rise) * p.sin();
    [
        view.position[0] + x * y.cos() + dz * y.sin(),
        view.position[1] + eyes + dy,
        view.position[2] + dz * y.cos() - x * y.sin(),
    ]
}

#[derive(Clone, Copy)]
pub(crate) enum Roar {
    Tremorsaurus,
    LargeKaiju,
}

pub(crate) fn scare(world: World<'_>, mob: Entity<'_>, ai: MobAi, reset: bool, roar: Roar) {
    let (Ok(entities), Ok(goals), Ok(mobs), Ok(tags), Some(body), Some(view)) = (
        entities::require(),
        mob_ai::require_goal_control(),
        mobs::require(),
        tags::require(),
        mob.body(),
        mob.view(),
    ) else {
        return;
    };
    let (expand, flee_radius, tamed_kaiju) = match roar {
        Roar::Tremorsaurus => ([30.0, 10.0, 30.0], 15, false),
        Roar::LargeKaiju => ([64.0, 20.0, 64.0], 30, mobs.pet_owner(mob).is_some()),
    };
    let min = std::array::from_fn(|i| body.min[i] - expand[i]);
    let max = std::array::from_fn(|i| body.max[i] + expand[i]);
    let candidates = entities.entities_matching(world, min, max, mob.id(), abi::ENTITY_NON_LIVING);
    for id in candidates {
        entities.with_entity(world, id, |victim| {
            let Some(target) = victim.view() else { return };
            if target.kind & abi::ENTITY_LIVING == 0
                || victim.flags() & ENTITY_ALIVE == 0
                || mobs.allied(mob, victim)
                || tags.contains("entity_type", RESISTS_ROAR, logical_entity_id(victim))
            {
                return;
            }
            let skips_flee = match roar {
                Roar::Tremorsaurus => mobs.pet_owner(victim).is_some(),
                Roar::LargeKaiju => mobs.ordered_to_sit(victim),
            };
            if target.kind & abi::ENTITY_PLAYER == 0
                && !skips_flee
                && match roar {
                    Roar::Tremorsaurus => ai.remember_attacker(victim, None),
                    Roar::LargeKaiju => ai.clear_retaliation(victim),
                }
            {
                if matches!(roar, Roar::LargeKaiju) && mobs.kind(victim).is_none() {
                    // Ordinary native mobs have no managed logical target.
                    ai.set_target(world, victim, None);
                } else {
                    goals.set_target(world, victim, None);
                }
                if target.on_ground {
                    let jitter = || match roar {
                        Roar::Tremorsaurus => (world.random_double().unwrap_or(0.5) - 0.5) * 0.1,
                        Roar::LargeKaiju => {
                            f64::from(mob.combat_random_float().unwrap_or(0.5) - 0.5)
                                * f64::from(0.1_f32)
                        }
                    };
                    let drag = match roar {
                        Roar::Tremorsaurus => 0.7,
                        Roar::LargeKaiju => f64::from(0.7_f32),
                    };
                    set_motion(
                        victim,
                        [
                            target.motion[0] * drag + jitter(),
                            target.motion[1],
                            target.motion[2] * drag + jitter(),
                        ],
                    );
                }
                if reset {
                    ai.stop(victim);
                }
                if !ai.navigating(victim)
                    && let Some(away) =
                        ai.sample_land_pos(victim, flee_radius, 7, Some(view.position))
                {
                    ai.walk_to(victim, away, 2.0);
                }
            }
            if tamed_kaiju {
                victim.add_effect("minecraft:weakness", 200, 0, true, true);
            }
        });
    }
}

impl Hunt {
    fn drop_prey(&mut self, world: World<'_>, mob: Entity<'_>) {
        if self.held.take().is_some() {
            sound(world, mob, THROW, 1.0, 1.0);
        }
    }
}

impl StatefulGoal for Hunt {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        wild(mob) && !stunned(mob) && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_some())
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        wild(mob)
            && !stunned(mob)
            && (self.can_start(world, mob) || !matches!(self.animation, Animation::Idle))
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(modifiers) = mobs::require_attribute_modifiers() {
            modifiers.set(
                mob,
                MOVE,
                RUN,
                0.15,
                mobs::AttributeOperation::AddValue,
                false,
            );
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.drop_prey(world, mob);
        self.animation = Animation::Idle;
        if let Ok(modifiers) = mobs::require_attribute_modifiers() {
            modifiers.remove(mob, MOVE, RUN);
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(entities), Some(view), Some(body), Some(now)) = (
            mob_ai::require(),
            entities::require(),
            mob.view(),
            mob.body(),
            mob.age(),
        ) else {
            return;
        };
        if !wild(mob) || stunned(mob) {
            return;
        }
        let baby = mobs::require()
            .ok()
            .and_then(|m| m.age(mob))
            .is_some_and(|age| age < 0);
        let target = ai.target(mob);
        if let Some(id) = target
            && matches!(self.animation, Animation::Idle | Animation::Bite(_))
        {
            entities.with_entity(world, id, |victim| {
                if !eligible(mob, victim) {
                    return;
                }
                let (Some(t), Some(b)) = (victim.view(), victim.body()) else {
                    return;
                };
                ai.look_at(
                    mob,
                    [
                        t.position[0],
                        t.position[1] + victim.eye_height().unwrap_or(1.0),
                        t.position[2],
                    ],
                );
                ai.walk_to(mob, t.position, 1.0);
                if matches!(self.animation, Animation::Idle) {
                    if now >= self.next_roar {
                        self.next_roar =
                            now.saturating_add(200 + world.random_int(200).unwrap_or_default());
                        self.animation = Animation::Roar(0);
                    } else if dist2(view.position, t.position)
                        < (width(body) + width(b) + 1.0).powi(2)
                    {
                        let class = logical_entity_id(victim);
                        let known = matches!(class, PLAYER | LARGE_PREY | FLYING_PREY | SCAVENGER);
                        let small = width(b).max(b.max[1] - b.min[1]) < 2.0;
                        let bite_roll = world.random_int(2) != Some(0);
                        self.animation = if known
                            && choose_shake(baby, class == FLYING_PREY, small, bite_roll)
                        {
                            Animation::Shake(0)
                        } else {
                            Animation::Bite(0)
                        };
                    }
                }
            });
        }

        self.animation = match self.animation {
            Animation::Idle => Animation::Idle,
            Animation::Roar(t) => {
                ai.stop(mob);
                if t == 5 {
                    sound(
                        world,
                        mob,
                        ROAR,
                        if baby { 1.0 } else { 4.0 },
                        if baby { 1.5 } else { 1.0 },
                    );
                }
                if !baby && (5..=40).contains(&t) {
                    self.scatter_until = now.saturating_add(30);
                }
                if t >= 54 {
                    Animation::Idle
                } else {
                    Animation::Roar(t + 1)
                }
            }
            Animation::Bite(t) => {
                if (11..=12).contains(&t)
                    && let Some(target) = target
                {
                    entities.with_entity(world, target, |victim| {
                        let (Some(p), Some(b)) = (victim.view(), victim.body()) else {
                            return;
                        };
                        if !eligible(mob, victim)
                            || !ai.can_see(mob, victim)
                            || dist2(view.position, p.position)
                                >= (width(body) + width(b) + 2.0).powi(2)
                        {
                            return;
                        }
                        sound(world, mob, BITE, 1.0, 1.0);
                        if let Some(damage) = mob.attribute_value("minecraft:attack_damage") {
                            ai.attack(world, mob, target, damage as f32);
                        }
                        if let Ok(mobs) = mobs::require() {
                            mobs.projectile_knockback(
                                victim,
                                0.5,
                                [
                                    p.position[0] - view.position[0],
                                    p.position[2] - view.position[2],
                                ],
                                None,
                            );
                        }
                    });
                }
                if t >= 14 {
                    Animation::Idle
                } else {
                    Animation::Bite(t + 1)
                }
            }
            Animation::Shake(t) => {
                ai.stop(mob);
                let mut held = false;
                if t <= 35
                    && let Some(target) = target
                {
                    entities.with_entity(world, target, |victim| {
                        let (Some(p), Some(eyes)) = (victim.view(), mob.eye_height()) else {
                            return;
                        };
                        if !eligible(mob, victim)
                            || dist2(view.position, p.position) >= 5.5_f64.powi(2)
                        {
                            return;
                        }
                        let jaw = jaw(view, eyes, t, now);
                        held = true;
                        self.held = Some(target);
                        set_motion(victim, std::array::from_fn(|i| jaw[i] - p.position[i]));
                        if t.is_multiple_of(10) {
                            ai.attack(
                                world,
                                mob,
                                target,
                                (5 + world.random_int(2).unwrap_or_default()) as f32,
                            );
                        }
                    });
                }
                if !held {
                    if t == 36
                        && let Some(released) = self.held
                    {
                        entities.with_entity(world, released, |victim| {
                            if let Some(p) = victim.view() {
                                set_motion(victim, p.motion.map(|n| n * f64::from(0.6_f32)));
                            }
                        });
                    }
                    self.drop_prey(world, mob);
                }
                if t >= 39 {
                    Animation::Idle
                } else {
                    Animation::Shake(t + 1)
                }
            }
        };

        if now < self.scatter_until {
            let reset = if self
                .last_scare
                .is_none_or(|last| now.saturating_sub(last) > 3)
            {
                self.last_scare = Some(now);
                true
            } else {
                false
            };
            scare(world, mob, ai, reset, Roar::Tremorsaurus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_player_and_prey_scan_policies_are_not_one_shared_radius() {
        assert_eq!(settings(1), (PLAYER, 50, 8.0));
        assert_eq!(settings(2), (LARGE_PREY, 100, 32.0));
        assert_eq!(settings(3), (FLYING_PREY, 50, 32.0));
        assert_eq!(settings(4), (SCAVENGER, 250, 32.0));
    }

    #[test]
    fn player_acquisition_retains_players_but_species_prey_scans_do_not() {
        let player_flags = abi::ENTITY_ALIVE | abi::ENTITY_IS_PLAYER;
        let living_mob_flags = abi::ENTITY_ALIVE;
        let non_living_flags = abi::ENTITY_ALIVE | abi::ENTITY_NON_LIVING;
        assert_eq!(hunt_query_exclusions(1) & player_flags, 0);
        assert_eq!(hunt_query_exclusions(1) & living_mob_flags, 0);
        assert_ne!(hunt_query_exclusions(1) & non_living_flags, 0);
        for kind in [2, 3, 4] {
            assert_ne!(hunt_query_exclusions(kind) & player_flags, 0);
            assert_eq!(hunt_query_exclusions(kind) & living_mob_flags, 0);
            assert_ne!(hunt_query_exclusions(kind) & non_living_flags, 0);
        }
    }

    #[test]
    fn jaw_windup_lifts_then_turns_relative_to_actor_orientation() {
        let origin = EntityView {
            position: [2.0, 10.0, 4.0],
            ..Default::default()
        };
        assert_eq!(jaw(origin, 3.0, 0, 0), [2.0, 12.25, 7.0]);
        assert_eq!(jaw(origin, 3.0, 5, 0), [2.0, 13.75, 7.0]);
        let turned = EntityView {
            yaw: 90.0,
            ..origin
        };
        let p = jaw(turned, 3.0, 35, 0);
        assert!((p[0] + 1.0).abs() < 1e-8 && (p[2] - 4.0).abs() < 1e-8);
    }

    #[test]
    fn adults_shake_flying_prey_but_babies_only_bite() {
        assert!(choose_shake(false, true, false, true));
        assert!(choose_shake(false, false, true, false));
        assert!(!choose_shake(false, false, false, false));
        assert!(!choose_shake(false, false, true, true));
        assert!(!choose_shake(true, true, true, false));
    }
}
