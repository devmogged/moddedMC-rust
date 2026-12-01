//! Server-driven arrows. The host supplies swept collision and damage attribution;
//! recruits own aim, cooldown and the decision to damage a hit entity.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::{ContentEvent, World},
    entities::Entity,
    mobs::ProjectileStep,
};

use crate::{
    ENTITIES, MOBS, ai,
    model::{Class, NEED_SCALE, Recruit},
};

const MAX_AGE: u8 = 80;
const DRAG: f64 = 0.99;
const GRAVITY: f64 = 0.05;

#[derive(Clone, Copy)]
struct Shot {
    id: i32,
    shooter: i32,
    owner: [u8; 16],
    velocity: [f64; 3],
    damage: f32,
    age: u8,
}

type Flights = HashMap<&'static str, Vec<Shot>>;
static FLIGHTS: OnceLock<Mutex<Flights>> = OnceLock::new();

fn flights() -> &'static Mutex<Flights> {
    FLIGHTS.get_or_init(|| Mutex::new(HashMap::new()))
}

// RecruitRangedBowAttackGoal draws for 20 ticks, then waits
// floor(10 + distance / 44 * 10) before starting the next draw.
// CrossbowWeapon reload and aim each take 40 ticks (stage transitions
// and charged-stack handling are not represented by the stock carrier).
pub(crate) fn initial_draw(class: Class) -> u64 {
    if class == Class::Crossbowman { 80 } else { 20 }
}

pub(crate) fn interval(class: Class, distance: f64) -> u64 {
    if class == Class::Crossbowman {
        80
    } else {
        20 + (10.0 + distance / 44.0 * 10.0).floor() as u64
    }
}

pub(crate) struct Draw {
    target: i32,
    class: Class,
    ready_at: u64,
}

impl Draw {
    pub(crate) fn new(target: i32, class: Class, now: u64) -> Self {
        Self {
            target,
            class,
            ready_at: now.saturating_add(initial_draw(class)),
        }
    }

    pub(crate) fn ready(&mut self, target: i32, class: Class, now: u64, distance: f64) -> bool {
        if self.target != target || self.class != class {
            *self = Self::new(target, class, now);
        }
        if now < self.ready_at {
            return false;
        }
        self.ready_at = now.saturating_add(interval(class, distance));
        true
    }
}

// IRangedRecruit's distance-dependent launch corrections use squared
// distance, including different height terms for bows and crossbows.
fn launch_parameters(class: Class, distance: f64, height: f64, jitter: f64) -> (f64, f64) {
    let (divisor, force, height_steps): (f64, f64, &[(f64, f64)]) = if class == Class::Crossbowman {
        (
            85.,
            2.25,
            &[
                (2500., 0.3),
                (2000., 0.25),
                (1750., 0.2),
                (1500., 0.15),
                (1250., 0.125),
                (1000., 0.1),
                (750., 0.05),
                (500., 0.025),
            ],
        )
    } else {
        let boost = [
            (4000., 0.09),
            (3750., 0.075),
            (3500., 0.055),
            (3000., 0.030),
            (2500., 0.010),
        ]
        .into_iter()
        .find(|(threshold, _)| distance > *threshold)
        .map_or(0., |(_, boost)| boost);
        (
            47.,
            1.90 * (1. + boost),
            &[
                (2000., 1.15),
                (1750., 1.05),
                (1500., 0.6),
                (1250., 0.5),
                (1000., 0.4),
                (750., 0.3),
                (500., 0.2),
            ],
        )
    };
    let height_factor = height_steps
        .iter()
        .find(|(threshold, _)| distance >= *threshold)
        .map_or(0., |(_, factor)| *factor);
    (
        (distance / divisor - jitter + height * height_factor) / 100.,
        force,
    )
}

// A per-shot seed supplies the upstream's integer angle jitter and the
// vanilla projectile's independent triangular spread on each axis.
fn next_random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9E3779B97F4A7C15);
    let mut value = *seed;
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D049BB133111EB);
    value ^ (value >> 31)
}

fn unit_random(seed: &mut u64) -> f64 {
    (next_random(seed) >> 11) as f64 / (1u64 << 53) as f64
}

fn aim(
    class: Class,
    from: [f64; 3],
    to: [f64; 3],
    height: f64,
    morale: u16,
    mut seed: u64,
) -> Option<[f64; 3]> {
    let mut d = std::array::from_fn::<_, 3, _>(|i| to[i] - from[i]);
    let horizontal = d[0].hypot(d[2]);
    let distance = horizontal * horizontal + height * height;
    let jitter = (next_random(&mut seed) % 8) as f64 - 4.;
    let (angle, force) = launch_parameters(class, distance, height, jitter);
    d[1] += horizontal * angle;
    let len = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    let accuracy = (6. - f64::from(morale) / f64::from(NEED_SCALE) * 0.1).max(0.);
    (len.is_finite() && len > 0.).then(|| {
        d.map(|x| {
            let spread = (unit_random(&mut seed) - unit_random(&mut seed)) * 0.017_227_5 * accuracy;
            (x / len + spread) * force
        })
    })
}

pub(crate) fn fire(
    world: World<'_>,
    shooter: Entity<'_>,
    target: i32,
    state: &Recruit,
    damage: f32,
) {
    let (Some(mobs), Some(entities), Some(dimension), Some(owner), Some(view)) = (
        MOBS.get(),
        ENTITIES.get(),
        world.dimension_id(),
        state.owner,
        shooter.view(),
    ) else {
        return;
    };
    let mut from = view.position;
    from[1] += shooter.eye_height().unwrap_or(1.62) - 0.1;
    let Some((to, height)) = entities
        .with_entity(world, target, |enemy| {
            let mut to = enemy.view()?.position;
            let feet_height = to[1] - view.position[1];
            let eye = enemy.eye_height().unwrap_or(1.62);
            to[1] += eye;
            // Bowman computes squared range from feet to feet. CrossbowWeapon
            // receives the target's eye position from its attack goal.
            let height = if state.class == Class::Crossbowman {
                feet_height + eye
            } else {
                feet_height
            };
            Some((to, height))
        })
        .flatten()
    else {
        return;
    };
    let seed = moddedmc_api::tick_count()
        ^ (shooter.id() as u32 as u64).rotate_left(32)
        ^ u64::from(target as u32);
    let Some(velocity) = aim(state.class, from, to, height, state.morale, seed) else {
        return;
    };
    let Some(id) =
        mobs.spawn_controlled_projectile(world, "minecraft:arrow", shooter.id(), from, velocity)
    else {
        return;
    };
    flights()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(dimension)
        .or_default()
        .push(Shot {
            id,
            shooter: shooter.id(),
            owner,
            velocity,
            damage,
            age: 0,
        });
    // A miss still wears the weapon; only a successfully spawned shot counts.
    let mut next = state.clone();
    if crate::units::wear_mainhand(&mut next) {
        let _ = mobs.set_state(shooter, &next.encode());
    }
}

fn advance_velocity(mut v: [f64; 3]) -> [f64; 3] {
    v = v.map(|x| x * DRAG);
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
                if shot.age >= MAX_AGE || !segment_loaded(world, pos, shot.velocity) {
                    let _ = arrow.discard();
                    return false;
                }
                // Friends and neutrals stop the arrow but cannot take damage.
                let hit = mobs.step_controlled_projectile_hit(arrow, shot.velocity, |e| {
                    e.id() != shot.shooter
                });
                if matches!(hit, Some((ProjectileStep::Miss(_), _))) {
                    shot.velocity = advance_velocity(shot.velocity);
                    shot.age += 1;
                    return true;
                }
                if let Some((ProjectileStep::Entity(_), Some((target, multiplier)))) = hit {
                    let _ = entities.with_entity(world, shot.shooter, |shooter| {
                        let Some(mut state) = ai::state(shooter) else {
                            return;
                        };
                        if state.owner != Some(shot.owner) || !ai::can_attack(&state, world, target)
                        {
                            return;
                        }
                        let impact = entities
                            .with_entity(world, target, |enemy| {
                                let kind = enemy.type_id();
                                let hurt = mobs.hurt_from(
                                    enemy,
                                    arrow,
                                    shooter,
                                    "minecraft:arrow",
                                    shot.damage * multiplier,
                                );
                                hurt.map(|success| {
                                    (success
                                        && enemy.flags() & moddedmc_api::entities::ENTITY_ALIVE
                                            == 0)
                                        .then_some(kind)
                                })
                            })
                            .flatten();
                        if let Some(killed) = impact {
                            let mut heals = u8::from(state.reward_hit(true));
                            if let Some(kind) = killed {
                                heals += u8::from(state.reward_kill(kind));
                            }
                            if mobs.set_state(shooter, &state.encode()) && heals > 0 {
                                let _ = mobs.heal(shooter, f32::from(heals) * 10.0);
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
mod tests {
    use super::*;

    #[test]
    fn source_launch_speed_and_elevation_differ_by_weapon() {
        let bow = aim(
            Class::Bowman,
            [0.; 3],
            [12., 0., 0.],
            0.,
            100 * NEED_SCALE,
            1,
        )
        .unwrap();
        let crossbow = aim(
            Class::Crossbowman,
            [0.; 3],
            [12., 0., 0.],
            0.,
            100 * NEED_SCALE,
            1,
        )
        .unwrap();
        assert!((bow[0].hypot(bow[1]) - 1.90).abs() < 1e-9);
        assert!((crossbow[0].hypot(crossbow[1]) - 2.25).abs() < 1e-9);
        assert!(bow[1] > crossbow[1]);
        assert!(aim(Class::Bowman, [0.; 3], [0.; 3], 0., 100 * NEED_SCALE, 1).is_none());
        assert_eq!(interval(Class::Crossbowman, 44.), 80);
        assert_eq!(interval(Class::Bowman, 44.), 40);
        assert_eq!(interval(Class::Nomad, 22.), 35);
    }

    #[test]
    fn launch_corrections_and_morale_spread_follow_source_thresholds() {
        let (level, speed) = launch_parameters(Class::Bowman, 2500., 0., 0.);
        assert_eq!(speed, 1.90);
        let (up, boosted) = launch_parameters(Class::Bowman, 2501., 10., 0.);
        assert!((boosted - 1.919).abs() < 1e-9);
        assert!(up > level + 0.11);
        let (down, crossbow_speed) = launch_parameters(Class::Crossbowman, 2500., -10., 0.);
        assert_eq!(crossbow_speed, 2.25);
        assert!((down - (2500. / 85. - 3.) / 100.).abs() < 1e-9);
        let high = aim(
            Class::Bowman,
            [0.; 3],
            [12., 0., 0.],
            0.,
            60 * NEED_SCALE,
            9,
        )
        .unwrap();
        let full = aim(
            Class::Bowman,
            [0.; 3],
            [12., 0., 0.],
            0.,
            100 * NEED_SCALE,
            9,
        )
        .unwrap();
        let low = aim(Class::Bowman, [0.; 3], [12., 0., 0.], 0., 0, 9).unwrap();
        assert_eq!(high, full);
        assert_ne!(low, full);
        assert!(
            low.iter()
                .zip(full)
                .all(|(a, b)| (a - b).abs() <= 1.90 * 0.017_227_5 * 6.)
        );
    }

    #[test]
    fn draw_requires_windup_and_restarts_on_target_or_weapon_change() {
        let mut draw = Draw::new(1, Class::Bowman, 100);
        assert!(!draw.ready(1, Class::Bowman, 119, 22.));
        assert!(draw.ready(1, Class::Bowman, 120, 22.));
        assert!(!draw.ready(1, Class::Bowman, 154, 22.));
        assert!(draw.ready(1, Class::Bowman, 155, 22.));
        assert!(!draw.ready(2, Class::Bowman, 156, 22.));
        assert!(!draw.ready(2, Class::Bowman, 175, 22.));
        assert!(draw.ready(2, Class::Bowman, 176, 22.));
        assert!(!draw.ready(2, Class::Crossbowman, 180, 22.));
        assert!(!draw.ready(2, Class::Crossbowman, 259, 22.));
        assert!(draw.ready(2, Class::Crossbowman, 260, 22.));
    }

    #[test]
    fn arrow_velocity_decays_and_falls() {
        let v = advance_velocity([2., 0., 0.]);
        assert_eq!(v, [1.98, -0.05, 0.]);
        assert!(advance_velocity(v)[1] < v[1]);
    }
}
