//! Server-driven arrows. The host supplies swept collision and damage attribution;
//! recruits own aim, cooldown and the decision to damage a hit entity.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos,
    arrow_recovery::{self, ArrowRecovery, RecoverableArrowStep},
    content::{ContentEvent, Difficulty, World},
    entities::Entity,
    mobs::ProjectileStep,
};

use crate::{
    EFFECTS, ENTITIES, MOBS, ai, ammo,
    model::{Class, Recruit},
};

const MAX_AGE: u8 = 80;
const DRAG: f64 = 0.99;
const WATER_DRAG: f64 = 0.6;
const GRAVITY: f64 = 0.05;

struct Shot {
    id: i32,
    shooter: i32,
    shooter_uuid: [u8; 16],
    owner: Option<[u8; 16]>,
    velocity: [f64; 3],
    base_damage: f64,
    pickup: Option<Vec<u8>>,
    effects: Vec<ammo::Effect>,
    native_effects: bool,
    burning: bool,
    age: u8,
}

type Flights = HashMap<&'static str, Vec<Shot>>;
static FLIGHTS: OnceLock<Mutex<Flights>> = OnceLock::new();

static RECOVERY: OnceLock<ArrowRecovery> = OnceLock::new();
static TYPED_ARROWS: OnceLock<arrow_recovery::TypedArrows> = OnceLock::new();
static ARROW_DAMAGE: OnceLock<moddedmc_api::arrow_recovery::ArrowDamage> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    if crate::config::require_arrows() {
        let _ = RECOVERY.set(arrow_recovery::require()?);
    }
    if let Ok(damage) = moddedmc_api::arrow_recovery::require_damage() {
        let _ = ARROW_DAMAGE.set(damage);
    }
    if let Ok(arrows) = arrow_recovery::require_typed() {
        let _ = TYPED_ARROWS.set(arrows);
    }
    Ok(())
}

fn flights() -> &'static Mutex<Flights> {
    FLIGHTS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) const STOP_RANGE: f64 = 5.;
// RecruitRangedBowAttackGoal.java:109-125 and RecruitRangedCrossbowAttackGoal.java:95-111.
pub(crate) const FAR_SQUARED: f64 = 3500.;
pub(crate) const ABANDON_SQUARED: f64 = 4500.;

pub(crate) fn bow_interval(distance: f64) -> u64 {
    // BowmanEntity.java:92; RecruitRangedBowAttackGoal.java:145-155;
    // NomadAttackAI.java:126-137: draw for 20 ticks plus distance-dependent delay.
    20 + (10. + distance / 44. * 10.).floor() as u64
}

fn height_factor(class: Class, distance: f64) -> f64 {
    // IRangedRecruit.java:12-67; ascending thresholds, evaluated from the highest.
    let factors: &[(f64, f64)] = if class == Class::Crossbowman {
        &[
            (2500., 0.3),
            (2000., 0.25),
            (1750., 0.2),
            (1500., 0.15),
            (1250., 0.125),
            (1000., 0.1),
            (750., 0.05),
            (500., 0.025),
        ]
    } else {
        &[
            (2000., 1.15),
            (1750., 1.05),
            (1500., 0.6),
            (1250., 0.5),
            (1000., 0.4),
            (750., 0.3),
            (500., 0.2),
        ]
    };
    factors
        .iter()
        .find(|(threshold, _)| distance >= *threshold)
        .map_or(0., |(_, factor)| *factor)
}

fn launch_speed(class: Class, distance: f64) -> f64 {
    // BowmanEntity.java:180 and IRangedRecruit.java:74-93; CrossbowWeapon.java:90.
    if class == Class::Crossbowman {
        return 2.25;
    }
    let modifier = [
        (4000., 0.09),
        (3750., 0.075),
        (3500., 0.055),
        (3000., 0.030),
        (2500., 0.010),
    ]
    .into_iter()
    .find(|(threshold, _)| distance > *threshold)
    .map_or(0., |(_, factor)| factor);
    1.90 * (1. + modifier)
}

fn accuracy(morale: f32) -> f64 {
    // BowmanEntity.java:174-178 and CrossbowWeapon.java:93-101.
    f64::from((6. - 0.1_f32 * morale).max(0.))
}

// Small per-shot generator: independent samples for the source's integer elevation
// jitter and vanilla triangular direction noise, without a new crate dependency.
fn sample(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

// BowmanEntity.java:188 plays the arrow release at a randomized pitch.
fn bow_shot_pitch(random: f32) -> f32 {
    1.0 / (random * 0.4 + 0.8)
}

pub(crate) fn play_crossbow_load(world: World<'_>, shooter: Entity<'_>) {
    let (Some(effects), Some(view)) = (EFFECTS.get(), shooter.view()) else {
        return;
    };
    let mut seed =
        moddedmc_api::tick_count().wrapping_mul(0x9e3779b97f4a7c15) ^ shooter.id() as u64;
    let _ = effects.play_sound(
        world,
        view.position,
        "minecraft:item.crossbow.loading_end",
        moddedmc_api::effects::SOUND_NEUTRAL,
        1.0,
        bow_shot_pitch(sample(&mut seed) as f32),
    );
}

// AbstractRecruitEntity.java:875-887,1660-1665: no celebration at the level cap.
fn level_up_pitch(previous: u16, current: u16, random: f32) -> Option<f32> {
    (current > previous).then_some(0.8 + 0.4 * random)
}

pub(crate) fn play_level_up_sound(
    world: World<'_>,
    recruit: Entity<'_>,
    previous: u16,
    current: u16,
) {
    let (Some(effects), Some(view)) = (EFFECTS.get(), recruit.view()) else {
        return;
    };
    let mut position = view.position;
    position[1] += 1.0;
    let mut seed =
        moddedmc_api::tick_count().wrapping_mul(0x9e3779b97f4a7c15) ^ recruit.id() as u64;
    // The stock carrier always looks like a villager (upstream default).
    for sound in [
        "minecraft:entity.player.levelup",
        "minecraft:entity.villager.celebrate",
    ] {
        let Some(pitch) = level_up_pitch(previous, current, sample(&mut seed) as f32) else {
            return;
        };
        let _ = effects.play_sound(
            world,
            position,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.0,
            pitch,
        );
    }
}

// BowmanEntity.java:163-166,199-201; NomadEntity.java:113-115;
// CrossbowWeapon.java:58-60. Full draw supplies power 1 to getMobArrow.
// Vanilla mob-arrow base and impact rounding follow Pumpkin's abstract arrow.
fn base_damage(class: Class, difficulty: Difficulty, ammo_power: u32, seed: &mut u64) -> f64 {
    let difficulty = match difficulty {
        Difficulty::Peaceful => 0.,
        Difficulty::Easy => 1.,
        Difficulty::Normal => 2.,
        Difficulty::Hard => 3.,
    };
    let vanilla = 2. + difficulty * 0.11 + 0.57425 * (sample(seed) - sample(seed));
    vanilla
        + match class {
            Class::Crossbowman => 0.,
            Class::Nomad => f64::from(ammo_power) * 0.5 + 0.5 + 1.3,
            _ => f64::from(ammo_power) * 0.5 + 0.5 + 1.,
        }
}

fn impact_damage(base: f64, velocity: [f64; 3]) -> f32 {
    let speed = velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
    (speed * base).clamp(0., f64::from(i32::MAX)).ceil() as f32
}

fn aim(
    class: Class,
    from: [f64; 3],
    to: [f64; 3],
    distance: f64,
    height: f64,
    morale: f32,
    seed: &mut u64,
) -> Option<[f64; 3]> {
    let mut d = std::array::from_fn::<_, 3, _>(|i| to[i] - from[i]);
    let horizontal = d[0].hypot(d[2]);
    // BowmanEntity.java:171-183; CrossbowWeapon.java:82-100;
    // IRangedRecruit.java:69-72 samples nextInt(-4, 4), upper bound exclusive.
    let divisor = if class == Class::Crossbowman {
        85.
    } else {
        47.
    };
    let jitter = (sample(seed) * 8.).floor() - 4.;
    d[1] +=
        horizontal * (distance / divisor - jitter + height * height_factor(class, distance)) / 100.;
    let len = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    let force = launch_speed(class, distance);
    let spread = 0.0172275 * accuracy(morale);
    (len.is_finite() && len > 0.)
        .then(|| d.map(|x| (x / len + spread * (sample(seed) - sample(seed))) * force))
}

pub(crate) fn fire(world: World<'_>, shooter: Entity<'_>, target: i32, state: &Recruit) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let Some((to, feet)) = entities
        .with_entity(world, target, |enemy| {
            let mut to = enemy.view()?.position;
            let feet = to;
            to[1] += enemy.eye_height().unwrap_or(1.62);
            Some((to, feet))
        })
        .flatten()
    else {
        return;
    };
    // CrossbowWeapon receives the target eye coordinates; Bowman measures feet.
    let reference = if state.class == Class::Crossbowman {
        to
    } else {
        feet
    };
    fire_at(world, shooter, state, to, reference, false);
}

pub(crate) fn strategic_fire(
    world: World<'_>,
    shooter: Entity<'_>,
    pos: [i32; 3],
    state: &Recruit,
) {
    let to = pos.map(f64::from);
    fire_at(world, shooter, state, to, to, true);
}

// RecruitStrategicFire.java:69–123 and BowmanEntity.java:228–235.
fn strategic_aim(origin: [f64; 3], to: [f64; 3], morale: f32, seed: &mut u64) -> Option<[f64; 3]> {
    let mut delta = std::array::from_fn::<_, 3, _>(|i| to[i] - origin[i]);
    let horizontal = delta[0].hypot(delta[2]);
    let squared = horizontal * horizontal;
    let (angle, force) = [
        (0., 500., -7., -0.75),
        (500., 1000., -5., -0.65),
        (1000., 2000., -2.5, -0.35),
        (2000., 3000., -2.5, -0.1),
        (3000., 4000., -2.5, 0.),
        (4000., 5000., -2.5, 0.4),
        (5000., 6000., 0., 0.4),
        (6000., 7000., 0.1, 0.5),
        (7000., 8000., 0.2, 0.6),
        (8000., 9000., 0.3, 0.7),
        (9000., f64::INFINITY, 0.4, 0.8),
    ]
    .into_iter()
    .find(|(min, max, _, _)| squared > *min && squared < *max)
    .map_or((0., 0.), |(_, _, angle, force)| (angle, force));
    delta[1] += horizontal + angle;
    let len = delta.iter().map(|n| n * n).sum::<f64>().sqrt();
    let spread = 0.0172275 * (3. + accuracy(morale));
    (len.is_finite() && len > 0.)
        .then(|| delta.map(|x| (x / len + spread * (sample(seed) - sample(seed))) * (1.95 + force)))
}

fn fire_at(
    world: World<'_>,
    shooter: Entity<'_>,
    state: &Recruit,
    to: [f64; 3],
    reference: [f64; 3],
    strategic: bool,
) {
    let (Some(mobs), Some(entities), Some(dimension), Some(view)) = (
        MOBS.get(),
        ENTITIES.get(),
        world.dimension_id(),
        shooter.view(),
    ) else {
        return;
    };
    let Some(shooter_uuid) = mobs.uuid(shooter) else {
        return;
    };
    if state.owner.is_none()
        && state.patrol.is_none()
        && state.retained_faction.is_none()
        && !state.village_guard
    {
        return;
    }
    let origin = view.position;
    let mut from = origin;
    from[1] += shooter.eye_height().unwrap_or(1.62) - 0.1;
    let distance = origin
        .iter()
        .zip(reference)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    let mut seed =
        moddedmc_api::tick_count().wrapping_mul(0x9e3779b97f4a7c15) ^ shooter.id() as u64;
    let Some(difficulty) = world.difficulty() else {
        return;
    };
    let mut next = state.clone();
    let infinity = state.equipment[0]
        .as_deref()
        .is_some_and(|stack| enchantment_level(stack, "minecraft:infinity") > 0);
    let Some(consumed) = ammo::debit(&mut next, crate::config::require_arrows(), infinity) else {
        return;
    };
    let Some((worn, broken)) = crate::units::wear_main_hand(&mut next) else {
        return;
    };
    let base_damage = base_damage(state.class, difficulty, ammunition_power(state), &mut seed);
    let velocity = if strategic {
        strategic_aim(origin, to, state.morale_value(), &mut seed)
    } else {
        aim(
            state.class,
            from,
            to,
            distance,
            reference[1] - origin[1],
            state.morale_value(),
            &mut seed,
        )
    };
    let Some(velocity) = velocity else {
        return;
    };
    let (kind, selected) = ammo::selected(state);
    let carrier = if kind == ammo::ArrowKind::Spectral && RECOVERY.get().is_some() {
        "minecraft:spectral_arrow"
    } else {
        "minecraft:arrow"
    };
    let native = TYPED_ARROWS.get().and_then(|arrows| {
        arrows.spawn(
            world,
            shooter,
            from,
            velocity,
            selected.unwrap_or_default(),
            state.equipment[0].as_deref()?,
        )
    });
    let Some(id) = native
        .or_else(|| mobs.spawn_controlled_projectile(world, carrier, shooter.id(), from, velocity))
    else {
        return;
    };
    if (consumed || worn) && !mobs.set_state(shooter, &next.encode()) {
        let _ = entities.with_entity(world, id, |arrow| arrow.discard());
        return;
    }
    if broken {
        crate::units::play_break_and_reequip_sound(world, shooter, &next, 0);
    }
    if matches!(
        state.class,
        Class::Bowman | Class::Nomad | Class::Crossbowman
    ) && let Some(effects) = EFFECTS.get()
    {
        let _ = effects.play_sound(
            world,
            origin,
            "minecraft:entity.arrow.shoot",
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.0,
            bow_shot_pitch(sample(&mut seed) as f32),
        );
    }
    let burning = ammo::flame(state);
    if burning {
        let _ = entities.with_entity(world, id, |arrow| mobs.set_on_fire(arrow, 2000));
    }
    flights()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(dimension)
        .or_default()
        .push(Shot {
            id,
            shooter: shooter.id(),
            shooter_uuid,
            owner: state.owner,
            velocity,
            base_damage,
            pickup: pickup_stack(consumed, selected),
            effects: if native.is_some() {
                Vec::new()
            } else {
                ammo::effects(state)
            },
            native_effects: native.is_some(),
            burning,
            age: 0,
        });
}

fn pickup_stack(consumed: bool, selected: Option<&[u8]>) -> Option<Vec<u8>> {
    if !consumed {
        return None;
    }
    match selected {
        Some(stack) => crate::model::with_stack_count(stack, 1),
        None => Some(Vec::new()),
    }
}

fn ammunition_power(state: &Recruit) -> u32 {
    ammo::selected(state)
        .1
        .map_or(0, |stack| enchantment_level(stack, "minecraft:power"))
}

pub(crate) fn enchantment_level(stack: &[u8], id: &str) -> u32 {
    use fastnbt::Value;
    let Ok(Value::Compound(root)) = fastnbt::from_bytes::<Value>(stack) else {
        return 0;
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return 0;
    };
    let Some(Value::Compound(enchantments)) = components.get("minecraft:enchantments") else {
        return 0;
    };
    let levels = match enchantments.get("levels") {
        Some(Value::Compound(levels)) => levels,
        Some(_) => return 0,
        None => enchantments,
    };
    match levels.get(id) {
        Some(Value::Byte(value)) => u32::try_from(*value).unwrap_or(0),
        Some(Value::Short(value)) => u32::try_from(*value).unwrap_or(0),
        Some(Value::Int(value)) => u32::try_from(*value).unwrap_or(0),
        _ => 0,
    }
}

// BowmanEntity.java:152–155 creates a native arrow. Match native arrow
// inertia: water slows movement before the sweep, air drag applies afterward.
fn movement_velocity(v: [f64; 3], in_water: bool) -> [f64; 3] {
    if in_water {
        v.map(|x| x * WATER_DRAG)
    } else {
        v
    }
}

fn advance_velocity(mut v: [f64; 3], in_water: bool) -> [f64; 3] {
    if !in_water {
        v = v.map(|x| x * DRAG);
    }
    v[1] -= GRAVITY;
    v
}

fn segment_loaded(world: World<'_>, from: [f64; 3], velocity: [f64; 3]) -> bool {
    let steps = (velocity.iter().map(|v| v * v).sum::<f64>().sqrt() * 4.).ceil() as usize;
    (0..=steps.max(1)).all(|i| {
        let p = std::array::from_fn::<_, 3, _>(|axis| {
            (from[axis] + velocity[axis] * i as f64 / steps.max(1) as f64).floor() as i32
        });
        world
            .collision_shape(Pos {
                x: p[0],
                y: p[1],
                z: p[2],
            })
            .is_some()
    })
}

pub(crate) fn tick(world: World<'_>, _time: u64, _events: &[ContentEvent]) {
    let (Some(mobs), Some(entities), Some(dimension)) =
        (MOBS.get(), ENTITIES.get(), world.dimension_id())
    else {
        return;
    };
    let mut active = flights()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(dimension)
        .unwrap_or_default();
    active.retain_mut(|shot| {
        entities
            .with_entity(world, shot.id, |arrow| {
                let Some(pos) = arrow.view().map(|view| view.position) else {
                    return false;
                };
                // Controlled arrows skip the native projectile tick, so sample
                // the fluid at the current position instead of cached contact.
                let in_water = matches!(
                    world
                        .fluid_id(Pos {
                            x: pos[0].floor() as i32,
                            y: pos[1].floor() as i32,
                            z: pos[2].floor() as i32,
                        })
                        .as_deref(),
                    Some("minecraft:water" | "minecraft:flowing_water")
                );
                shot.velocity = movement_velocity(shot.velocity, in_water);
                if shot.age >= MAX_AGE || !segment_loaded(world, pos, shot.velocity) {
                    let _ = arrow.discard();
                    return false;
                }
                // Friends and neutrals stop the arrow but cannot take damage.
                let filter = |e: Entity<'_>| e.id() != shot.shooter;
                let hit = if let (Some(ammunition), Some(projectiles)) =
                    (shot.pickup.as_deref(), RECOVERY.get())
                {
                    projectiles.step_recoverable_arrow(arrow, shot.velocity, ammunition, filter)
                } else {
                    mobs.step_controlled_projectile_hit(arrow, shot.velocity, filter)
                        .and_then(|(step, target)| match step {
                            ProjectileStep::Miss(_) => Some(RecoverableArrowStep::Miss),
                            ProjectileStep::Block(_) => Some(RecoverableArrowStep::Block),
                            ProjectileStep::Entity(_) => {
                                target.map(|(id, damage_multiplier)| RecoverableArrowStep::Entity {
                                    id,
                                    damage_multiplier,
                                })
                            }
                        })
                };
                if hit == Some(RecoverableArrowStep::Embedded) {
                    return false;
                }
                if hit == Some(RecoverableArrowStep::Miss) {
                    shot.velocity = advance_velocity(shot.velocity, in_water);
                    shot.age += 1;
                    return true;
                }
                if let Some(RecoverableArrowStep::Entity {
                    id: target,
                    damage_multiplier: multiplier,
                }) = hit
                {
                    let _ = entities.with_entity(world, shot.shooter, |shooter| {
                        let Some(mut state) = ai::state(shooter) else {
                            return;
                        };
                        if mobs.uuid(shooter) != Some(shot.shooter_uuid)
                            || state.owner != shot.owner
                            || !ai::can_attack(&state, world, shooter, target)
                        {
                            return;
                        }
                        let victim = entities
                            .with_entity(world, target, |enemy| {
                                let base = if shot.native_effects {
                                    ARROW_DAMAGE
                                        .get()
                                        .and_then(|damage| {
                                            damage.modify(arrow, enemy, shot.base_damage)
                                        })
                                        .unwrap_or(shot.base_damage)
                                } else {
                                    shot.base_damage
                                };
                                let accepted = mobs.hurt_from(
                                    enemy,
                                    arrow,
                                    shooter,
                                    "minecraft:arrow",
                                    impact_damage(base, shot.velocity) * multiplier,
                                ) == Some(true);
                                if accepted
                                    && enemy.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                                {
                                    if shot.native_effects {
                                        if let Some(arrows) = TYPED_ARROWS.get() {
                                            let _ = arrows.apply_effects(arrow, enemy);
                                        }
                                    } else {
                                        ammo::apply(enemy, &shot.effects);
                                    }
                                    if shot.burning {
                                        let _ = mobs.set_on_fire(enemy, 100);
                                    }
                                }
                                (accepted
                                    && enemy.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0)
                                    .then(|| enemy.type_id())
                            })
                            .flatten();
                        if let Some(victim) = victim {
                            let previous_level = state.level;
                            let level_reward = state.reward_kill(victim, Some(world));
                            if mobs.set_state(shooter, &state.encode()) {
                                crate::ai::apply_morale_effects(shooter, &state);
                                if level_reward {
                                    crate::ai::sync_level_attributes(shooter, &state);
                                    let _ = mobs.heal(shooter, 10.);
                                    play_level_up_sound(
                                        world,
                                        shooter,
                                        previous_level,
                                        state.level,
                                    );
                                }
                            }
                        }
                    });
                }
                let _ = arrow.discard();
                false
            })
            .unwrap_or(false)
    });
    if !active.is_empty() {
        flights()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(dimension)
            .or_default()
            .extend(active);
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn strategic_fire_uses_high_arc_and_rejects_zero_displacement() {
        let mut seed = 42;
        let velocity = strategic_aim([0.; 3], [50., 0., 0.], 100., &mut seed).unwrap();
        assert!(velocity[0] > 1. && velocity[1] > 1.);
        assert!(strategic_aim([0.; 3], [0.; 3], 100., &mut seed).is_none());
    }

    #[test]
    fn level_up_sound_requires_an_actual_level_advance() {
        assert!(level_up_pitch(20, 20, 0.5).is_none());
        assert!(level_up_pitch(20, 10, 0.5).is_none());
        for (random, expected) in [(0.0, 0.8), (0.5, 1.0), (1.0, 1.2)] {
            assert!((level_up_pitch(19, 20, random).unwrap() - expected).abs() < 0.0001);
        }
    }

    #[test]
    fn bow_shot_pitch_matches_source_randomization() {
        assert!((bow_shot_pitch(0.0) - 1.25).abs() < 0.0001);
        assert!((bow_shot_pitch(0.5) - 1.0).abs() < 0.0001);
        assert!((bow_shot_pitch(1.0) - 1.0 / 1.2).abs() < 0.0001);
    }

    #[test]
    fn source_launch_speed_and_elevation_differ_by_weapon() {
        let bow = aim(
            Class::Bowman,
            [0.; 3],
            [12., 0., 0.],
            144.,
            0.,
            100.,
            &mut 0,
        )
        .unwrap();
        let crossbow = aim(
            Class::Crossbowman,
            [0.; 3],
            [12., 0., 0.],
            144.,
            0.,
            100.,
            &mut 0,
        )
        .unwrap();
        assert!((bow[0].hypot(bow[1]) - 1.90).abs() < 1e-9);
        assert!((crossbow[0].hypot(crossbow[1]) - 2.25).abs() < 1e-9);
        // Seed zero samples jitter +3: at 12 blocks the crossbow angle is
        // slightly negative, while the bow angle is slightly positive.
        assert!((bow[1] / bow[0] - (144. / 47. - 3.) / 100.).abs() < 1e-9);
        assert!((crossbow[1] / crossbow[0] - (144. / 85. - 3.) / 100.).abs() < 1e-9);
        assert!(aim(Class::Bowman, [0.; 3], [0.; 3], 0., 0., 100., &mut 0).is_none());
        assert_eq!(bow_interval(44.), 40);
        assert_eq!(bow_interval(22.), 35);
        assert_eq!(accuracy(0.), 6.);
        assert_eq!(accuracy(60.), 0.);
        assert_eq!(height_factor(Class::Bowman, 2000.), 1.15);
        assert_eq!(height_factor(Class::Crossbowman, 2500.), 0.3);
        assert_eq!(launch_speed(Class::Bowman, 2500.), 1.9);
        assert!((launch_speed(Class::Nomad, 4001.) - 2.071).abs() < 1e-9);
    }

    #[test]
    fn ranged_accuracy_preserves_fractional_morale_after_reload() {
        let mut recruit = Recruit::new(Class::Bowman, [0.; 3]);
        recruit.morale = 60;
        recruit.adjust_morale(-1);
        let recruit = Recruit::decode(&recruit.encode()).unwrap();
        assert!((accuracy(recruit.morale_value()) - 0.025).abs() < 1e-6);
    }

    #[test]
    fn source_damage_uses_ammunition_power_class_and_impact_speed() {
        let crossbow = base_damage(Class::Crossbowman, Difficulty::Normal, 0, &mut 0);
        let bow = base_damage(Class::Bowman, Difficulty::Normal, 0, &mut 0);
        let nomad = base_damage(Class::Nomad, Difficulty::Normal, 0, &mut 0);
        assert!((bow - crossbow - 1.5).abs() < 1e-9);
        assert!((nomad - crossbow - 1.8).abs() < 1e-9);
        assert!(
            (base_damage(Class::Bowman, Difficulty::Normal, 3, &mut 0) - bow - 1.5).abs() < 1e-9
        );
        assert!(
            (base_damage(Class::Bowman, Difficulty::Hard, 0, &mut 0) - bow - 0.11).abs() < 1e-9
        );
        assert_eq!(impact_damage(3.5, [1.9, 0., 0.]), 7.);
        assert_eq!(impact_damage(3.5, [1., 0., 0.]), 4.);
    }

    #[test]
    fn pickup_only_contains_ammunition_that_was_debited() {
        let single = crate::model::stack("minecraft:spectral_arrow").unwrap();
        let payload = crate::model::with_stack_count(&single, 12).unwrap();
        let pickup = pickup_stack(true, Some(&payload)).unwrap();
        assert_eq!(crate::model::stack_count(&pickup), Some(1));
        assert_eq!(
            crate::model::item_id(&pickup),
            crate::model::item_id(&single)
        );
        assert_eq!(pickup_stack(true, None), Some(Vec::new()));
        assert_eq!(pickup_stack(false, Some(&payload)), None);
        assert_eq!(pickup_stack(false, None), None);
    }

    #[test]
    fn ammunition_power_uses_selected_arrow_before_debit() {
        use fastnbt::Value;
        use std::collections::HashMap;

        let enchanted_stack = |id: &str| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("count", Value::Int(1)),
                (
                    "components",
                    Value::Compound(HashMap::from([(
                        "minecraft:enchantments".into(),
                        Value::Compound(HashMap::from([("minecraft:power".into(), Value::Int(3))])),
                    )])),
                ),
            ]))
            .unwrap()
        };
        for class in [Class::Bowman, Class::Nomad, Class::Crossbowman] {
            let mut recruit = Recruit::new(class, [0.; 3]);
            recruit.equipment[0] = Some(enchanted_stack("minecraft:bow"));
            assert_eq!(ammunition_power(&recruit), 0);
            recruit.equipment[1] = Some(enchanted_stack("minecraft:tipped_arrow"));
            let power = ammunition_power(&recruit);
            assert_eq!(power, if class == Class::Crossbowman { 0 } else { 3 });
            let plain = base_damage(class, Difficulty::Normal, 0, &mut 0);
            let enchanted = base_damage(class, Difficulty::Normal, power, &mut 0);
            let expected = if class == Class::Crossbowman { 0. } else { 1.5 };
            assert!((enchanted - plain - expected).abs() < 1e-9);
            if class != Class::Crossbowman {
                assert_eq!(ammo::debit(&mut recruit, true, false), Some(true));
                assert_eq!(ammunition_power(&recruit), 0);
            }
        }
    }

    #[test]
    fn arrow_velocity_decays_and_falls() {
        let v = advance_velocity(movement_velocity([2., 0., 0.], false), false);
        assert_eq!(v, [1.98, -0.05, 0.]);
        assert!(advance_velocity(v, false)[1] < v[1]);
    }

    #[test]
    fn submerged_arrow_slows_before_sweeping_and_resumes_air_drag_on_exit() {
        let movement = movement_velocity([2., 0., 0.], true);
        assert!((movement[0] - 1.2).abs() < 1e-9);
        let next = advance_velocity(movement, true);
        assert!((next[0] - 1.2).abs() < 1e-9);
        assert!((next[1] + 0.05).abs() < 1e-9);
        assert_eq!(movement_velocity(next, false), next);
        assert!((advance_velocity(next, false)[0] - 1.188).abs() < 1e-9);
    }
}
