//! Hullbreaker's pinned 2.0.2 physical encounter, light investigation and close combat.

mod body;
mod terrain;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
    tags,
};

pub(crate) const ID: &str = "alexscaves:hullbreaker";
const GLOWING: &str = "alexscaves:glowing_entities";
const MOVE_LOOK: u32 = goal_control::MOVE | goal_control::LOOK;
const ATTACK_SOUND: &str = "alexscaves:hullbreaker_attack";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::RandomDistributions,
        WorldExtension::Random,
        WorldExtension::GameTime,
        WorldExtension::ClipColliders,
        WorldExtension::MobWorldQueries,
        WorldExtension::DimensionMinimumY,
        WorldExtension::FluidId,
        WorldExtension::Dimension,
    ] {
        content.require_extension(extension)?;
    }
    let entities = entities::require()?;
    for capability in [
        EntitiesExtension::WaterContact,
        EntitiesExtension::CombatRandom,
        EntitiesExtension::IncomingHitRegion,
        EntitiesExtension::IncomingDamage,
    ] {
        entities.require_extension(capability)?;
    }
    let mobs = mobs::require()?;
    for capability in [
        MobsExtension::EffectProjectiles,
        MobsExtension::MultipartRegions,
        MobsExtension::DeathTicks,
    ] {
        mobs.require_extension(capability)?;
    }
    mobs::require_health()?;
    mobs::require_lifecycle()?;
    mobs::require_loot()?.require_pulsed_death_drops()?;
    mobs::require_behavior()?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    effects::require()?.require_effect_flags()?;
    tags::require()?;
    terrain::require(content)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(registry, ID)?;
    ai.on_hurt(registry, ID, crate::mob_catalog::before_hurt)?;
    let mobs = mobs::require().map_err(missing)?;
    mobs.on_death(registry, ID, start_death)?;
    mobs.on_death_tick(registry, ID, death_tick)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    ai.configure_navigator(registry, ID, abi::MobNavigator::Swimming)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(registry, ID, crate::mob_catalog::move_control)?;
    let stateful = mob_ai::require_stateful_goals().map_err(missing)?;
    stateful.add::<Attack>(
        registry,
        &Goal {
            kind: ID,
            key: 0x8c55_f004_475a_33d0,
            priority: 0,
            controls: MOVE_LOOK,
        },
    )?;
    stateful.add::<Inspect>(
        registry,
        &Goal {
            kind: ID,
            key: 0x8c55_f004_475a_33d1,
            priority: 1,
            controls: MOVE_LOOK,
        },
    )?;
    stateful.add::<crate::aquatic_goals::AnimalRandomSwim<10, 35, 15>>(
        registry,
        &Goal {
            kind: ID,
            key: 0x8c55_f004_475a_33d2,
            priority: 2,
            controls: goal_control::MOVE,
        },
    )?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(registry, ID, 3, NativeGoal::LookAround)?;
    goals.add(
        registry,
        ID,
        4,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 16.0,
        },
    )?;
    goals.add(
        registry,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    body::tick(world, mob);
}

pub(crate) fn before_hurt(mob: Entity<'_>, source: &str, amount: f32) -> bool {
    if mob.incoming_hit_region().is_some_and(|index| index != 0)
        && tags::require()
            .is_ok_and(|tags| tags.contains("damage_type", "minecraft:is_projectile", source))
    {
        let _ = mob.set_incoming_damage(amount * 0.35);
    }
    true
}

fn start_death(_: World<'_>, mob: Entity<'_>) {
    if let (Ok(native), Ok(loot)) = (mobs::require_health(), mobs::require_loot())
        && native.set_death_animation_ticks(mob, 46)
    {
        loot.defer_death_drops(
            mob,
            abi::death_drop_flags::GLOWING | abi::death_drop_flags::IMMEDIATE_EXPERIENCE,
            10,
            None,
        );
    }
}

fn death_tick(world: World<'_>, mob: Entity<'_>, tick: u8) {
    body::settle_corpse(world, mob);
    if (14..=42).contains(&tick)
        && tick.is_multiple_of(7)
        && let (Ok(loot), Some((at, velocity))) =
            (mobs::require_loot(), body::death_mouth(world, mob))
    {
        loot.release_deferred_item(mob, at, velocity);
    }
}

fn wet(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|contact| contact.0)
}

fn light(world: World<'_>, target: Entity<'_>) -> bool {
    wet(target)
        && (crate::submarine::rider_lights(world, target)
            || effects::require()
                .is_ok_and(|api| api.has_effect(target, "minecraft:glowing") == Some(true))
            || tags::require().is_ok_and(|api| {
                api.contains(
                    "entity_type",
                    GLOWING,
                    crate::mob_catalog::logical_entity_id(target),
                )
            }))
}

fn vulnerable(target: Entity<'_>) -> bool {
    target.as_player().is_none()
        || mobs::require().is_ok_and(|api| matches!(api.game_mode(target), Some(0 | 2)))
}

fn square(first: [f64; 3], second: [f64; 3]) -> f64 {
    first
        .into_iter()
        .zip(second)
        .map(|(a, b)| (a - b).powi(2))
        .sum()
}

fn eyes(target: Entity<'_>, mut position: [f64; 3]) -> Option<[f64; 3]> {
    position[1] += target.eye_height()?;
    Some(position)
}

fn attack_target(ai: MobAi, mob: Entity<'_>) -> Option<i32> {
    let target = ai.target(mob)?;
    let flags = mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, target);
    let mask = abi::native_target_predicate::VALID | abi::native_target_predicate::CAN_ATTACK;
    (flags & mask == mask).then_some(target)
}

#[derive(Clone, Copy)]
enum Move {
    Bite,
    Bash,
}

impl Move {
    fn duration(self) -> u8 {
        match self {
            Self::Bite => 20,
            Self::Bash => 25,
        }
    }

    fn connects(self, tick: u8) -> bool {
        match self {
            Self::Bite => (11..=14).contains(&tick),
            Self::Bash => (11..=12).contains(&tick),
        }
    }

    fn scale(self) -> f32 {
        match self {
            Self::Bite => 1.0,
            Self::Bash => 1.5,
        }
    }
}

#[derive(Default)]
struct Attack {
    swing: Option<(Move, u8)>,
    break_cooldown: u8,
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require()
            .ok()
            .and_then(|ai| attack_target(ai, mob))
            .is_some()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let ready_to_break = self.break_cooldown == 0;
        self.break_cooldown = self.break_cooldown.saturating_sub(1);
        let (Ok(ai), Ok(entities), Some(view), Some(width)) = (
            mob_ai::require(),
            entities::require(),
            mob.view(),
            crate::deep_one_combat::width(mob),
        ) else {
            return;
        };
        let Some(id) = attack_target(ai, mob) else {
            return;
        };
        let _ = entities.with_entity(world, id, |target| {
            let (Some(enemy), Some(enemy_width)) =
                (target.view(), crate::deep_one_combat::width(target))
            else {
                return;
            };
            let widths = width + enemy_width;
            let distance = square(view.position, enemy.position).sqrt();
            let visible = ai.can_see(mob, target);
            if self.swing.is_none() && distance < widths + 7.0 {
                let Some(choice) = world.random_int(2) else {
                    return;
                };
                self.swing = Some((
                    if choice == 0 && visible {
                        Move::Bite
                    } else {
                        Move::Bash
                    },
                    0,
                ));
                if wet(mob)
                    && let Ok(effects) = effects::require()
                {
                    effects.play_entity_sound(
                        world,
                        mob.id(),
                        ATTACK_SOUND,
                        abi::SOUND_NEUTRAL,
                        3.0,
                        1.0,
                    );
                }
            }
            if distance > widths + 2.0 {
                if let Some(at) = eyes(target, enemy.position) {
                    ai.look_at(mob, at);
                }
                ai.walk_to(mob, enemy.position, 1.6);
            }
            let Some((swing, tick)) = self.swing else {
                return;
            };
            let tick = tick + 1;
            self.swing = (tick < swing.duration()).then_some((swing, tick));
            if matches!(swing, Move::Bash) && (11..=20).contains(&tick) {
                if ready_to_break {
                    if target.as_player().is_some() && terrain::bash(world, mob, view) {
                        // The same active tick also advances the normal cooldown.
                        self.break_cooldown = 2;
                    }
                } else {
                    self.break_cooldown = self.break_cooldown.saturating_sub(1);
                }
            }
            if !swing.connects(tick) || distance >= widths + 5.0 || !visible {
                return;
            }
            let Some(damage) = mob.attribute_value("minecraft:attack_damage") else {
                return;
            };
            let damage = damage as f32 * swing.scale();
            ai.attack(world, mob, id, damage);
            if let Ok(actors) = mobs::require() {
                actors.projectile_knockback(
                    target,
                    0.8 + 0.5 * f64::from(swing.scale()),
                    [
                        enemy.position[0] - view.position[0],
                        enemy.position[2] - view.position[2],
                    ],
                    None,
                );
            }
            if let (Some(mount), Some(target)) = (target.vehicle(), target.view()) {
                entities.with_entity(world, mount, |vehicle| {
                    vehicle.change(&abi::EntityChange {
                        mask: abi::SET_MOTION,
                        motion: target.motion,
                        ..Default::default()
                    });
                    vehicle.hurt_by(mob.id(), "minecraft:mob_attack", damage * 0.5);
                });
            }
        });
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.swing = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[derive(Default)]
struct Inspect {
    prey: Option<i32>,
    anchor: Option<[f64; 3]>,
    interest: i32,
    staring: bool,
    clockwise: bool,
    elapsed: i32,
    length: i32,
    puzzle: u8,
}

impl Inspect {
    fn watched(world: World<'_>, mob: [f64; 3], prey: Entity<'_>, at: [f64; 3]) -> bool {
        prey.as_player().is_none()
            || (square(mob, at) <= 128.0
                && world.clip_colliders(mob, at).is_some_and(|hit| !hit.hit))
    }

    fn start_phase(&mut self, interest: i32, staring: bool, anchor: Option<[f64; 3]>) {
        self.interest = interest;
        self.staring = staring;
        self.anchor = anchor;
        self.elapsed = 0;
        self.length = if interest == 0 { 60 } else { 120 };
    }
}

impl StatefulGoal for Inspect {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(entities), Some(now), Some(body), Some(view)) = (
            mob_ai::require(),
            entities::require(),
            world.game_time(),
            mob.body(),
            mob.view(),
        ) else {
            return false;
        };
        if attack_target(ai, mob).is_some() {
            return false;
        }
        if world.random_int(60) != Some(0) && now % 10 != 0 {
            return false;
        }
        self.prey = entities
            .entities_matching(
                world,
                body.min.map(|axis| axis - 80.0),
                body.max.map(|axis| axis + 80.0),
                mob.id(),
                ENTITY_NON_LIVING,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |candidate| {
                        (candidate.flags() & ENTITY_ALIVE != 0
                            && light(world, candidate)
                            && ai.can_see(mob, candidate))
                        .then(|| {
                            (
                                id,
                                square(
                                    view.position,
                                    candidate.view().map_or(view.position, |v| v.position),
                                ),
                            )
                        })
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        self.prey.is_some()
    }

    fn start(&mut self, world: World<'_>, _: Entity<'_>) {
        self.clockwise = world.random_int(2) == Some(0);
        self.start_phase(0, true, None);
        self.puzzle = 0;
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(id), Ok(ai), Ok(entities)) = (self.prey, mob_ai::require(), entities::require())
        else {
            return false;
        };
        attack_target(ai, mob).is_none()
            && entities
                .with_entity(world, id, |prey| prey.flags() & ENTITY_ALIVE != 0)
                .unwrap_or(false)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Ok(ai), Ok(entities), Some(view)) = (
            self.prey,
            mob_ai::require(),
            entities::require(),
            mob.view(),
        ) else {
            return;
        };
        let _ = entities.with_entity(world, id, |prey| {
            let Some(prey_view) = prey.view() else { return };
            let glowing = light(world, prey);
            if self.interest >= 5 && glowing {
                if vulnerable(prey) {
                    ai.set_target(world, mob, Some(id));
                }
                self.prey = None;
                return;
            }
            if !glowing && world.random_int(20) == Some(0) {
                self.prey = None;
                return;
            }
            if self.puzzle > 0 {
                self.puzzle -= 1;
                if self.puzzle == 9 {
                    self.elapsed = self.length;
                }
            }
            self.elapsed += 1;
            let watched = Self::watched(world, view.position, prey, prey_view.position);
            if self.elapsed > self.length {
                let staring = world.random_int(2) == Some(0) && !self.staring;
                self.start_phase(self.interest + 1, staring, eyes(prey, prey_view.position));
            }
            let Some(eye) = eyes(prey, prey_view.position) else {
                return;
            };
            if self.staring {
                ai.look_at(mob, eye);
                if watched && square(view.position, prey_view.position) < 18.0_f64.powi(2) {
                    if self.puzzle == 0 {
                        self.puzzle = 60;
                    }
                    ai.stop(mob);
                } else {
                    let angle = f64::from(prey_view.yaw).to_radians();
                    let pitch = f64::from(prey_view.pitch).to_radians();
                    ai.walk_to(
                        mob,
                        [
                            eye[0] + 12.0 * angle.sin() * pitch.cos(),
                            eye[1] + 12.0 * pitch.sin(),
                            eye[2] - 12.0 * angle.cos() * pitch.cos(),
                        ],
                        1.0,
                    );
                }
            } else {
                let at = *self.anchor.get_or_insert(eye);
                let signed = if self.clockwise {
                    -self.elapsed
                } else {
                    self.elapsed
                };
                let angle = 3.0 * std::f64::consts::PI * f64::from(signed) / f64::from(self.length);
                ai.walk_to(
                    mob,
                    [
                        at[0] + 12.0 * angle.sin(),
                        at[1] - 1.0,
                        at[2] + 12.0 * angle.cos(),
                    ],
                    f64::from(1.4_f32),
                );
                mob.change(&abi::EntityChange {
                    mask: abi::SET_HEAD_YAW,
                    head_yaw: view.body_yaw + if self.clockwise { 30.0 } else { -30.0 },
                    ..Default::default()
                });
            }
        });
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.prey = None;
        self.anchor = None;
        // A newly promoted target immediately belongs to Attack.
        if let Ok(ai) = mob_ai::require()
            && attack_target(ai, mob).is_none()
        {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hullbreaker_uses_original_damage_windows_and_advanced_phase() {
        assert_eq!(
            (0..Move::Bite.duration())
                .filter(|&t| Move::Bite.connects(t))
                .collect::<Vec<_>>(),
            [11, 12, 13, 14]
        );
        assert_eq!(
            (0..Move::Bash.duration())
                .filter(|&t| Move::Bash.connects(t))
                .collect::<Vec<_>>(),
            [11, 12]
        );
        let mut inspect = Inspect::default();
        inspect.start_phase(0, true, None);
        assert_eq!(inspect.length, 60);
        inspect.start_phase(1, false, Some([2.0, 4.0, 3.0]));
        assert_eq!(inspect.length, 120);
        assert_eq!(inspect.elapsed, 0);
    }
}
