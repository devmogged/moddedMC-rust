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
    model::{Class, Recruit},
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

fn aim(class: Class, from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    let mut d = std::array::from_fn::<_, 3, _>(|i| to[i] - from[i]);
    let horizontal = d[0].hypot(d[2]);
    let distance = d.iter().map(|x| x * x).sum::<f64>();
    // Source BowmanEntity and CrossbowWeapon use 47 and 85 for the
    // squared-distance elevation term, respectively.
    let (divisor, force) = if class == Class::Crossbowman {
        (85., 2.25)
    } else {
        (47., 1.90)
    };
    d[1] += horizontal * distance / divisor / 100.;
    let len = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    (len.is_finite() && len > 0.).then(|| d.map(|x| x * force / len))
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
    let Some(to) = entities
        .with_entity(world, target, |enemy| {
            let mut to = enemy.view()?.position;
            // Aim within the hitbox instead of above it.
            to[1] += enemy.eye_height().unwrap_or(1.62) * 0.85;
            Some(to)
        })
        .flatten()
    else {
        return;
    };
    let Some(velocity) = aim(state.class, from, to) else {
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
        let bow = aim(Class::Bowman, [0.; 3], [12., 0., 0.]).unwrap();
        let crossbow = aim(Class::Crossbowman, [0.; 3], [12., 0., 0.]).unwrap();
        assert!((bow[0].hypot(bow[1]) - 1.90).abs() < 1e-9);
        assert!((crossbow[0].hypot(crossbow[1]) - 2.25).abs() < 1e-9);
        assert!(bow[1] > crossbow[1] && crossbow[1] > 0.);
        assert!(aim(Class::Bowman, [0.; 3], [0.; 3]).is_none());
        assert_eq!(interval(Class::Crossbowman, 44.), 80);
        assert_eq!(interval(Class::Bowman, 44.), 40);
        assert_eq!(interval(Class::Nomad, 22.), 35);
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
