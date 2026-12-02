//! Capuchin scratch and tossed-item combat. Native swept collision owns hit detection.
use moddedmc_api::{
    Pos,
    content::World,
    effects::{self, ParticleOption},
    entities::{self, Entity},
    mob_ai::{self, goal_phase, native_target_predicate as predicate},
    mobs::{self, ProjectileStep},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const MELEE: u64 = 3006;
const KIND: &str = "alexsmobs:capuchin_monkey";
const ATTACK: &str = "alexsmobs:capuchin_attack";
const DECISION: &str = "alexsmobs:capuchin_ranged";

#[derive(Clone, Copy)]
struct Attack {
    start: i64,
    target: [u8; 16],
    ranged: bool,
    spent: bool,
}

impl Attack {
    fn load(mob: Entity<'_>) -> Option<Self> {
        let data = mob.data(ATTACK)?;
        let [0..=1, 0..=1, ..] = data.as_slice() else {
            return None;
        };
        if data.len() != 26 {
            return None;
        }
        Some(Self {
            ranged: data[0] != 0,
            spent: data[1] != 0,
            start: i64::from_le_bytes(data[2..10].try_into().ok()?),
            target: data[10..26].try_into().ok()?,
        })
    }
    fn save(self, mob: Entity<'_>) -> bool {
        let mut data = [0; 26];
        data[0] = self.ranged.into();
        data[1] = self.spent.into();
        data[2..10].copy_from_slice(&self.start.to_le_bytes());
        data[10..].copy_from_slice(&self.target);
        mob.set_data(ATTACK, &data)
    }
}

fn window(ranged: bool) -> (i64, i64) {
    if ranged { (5, 12) } else { (10, 20) }
}

fn ranged_stats(dart: bool) -> (f64, f32, f64) {
    if dart {
        (1.15, 8., 450.)
    } else {
        (0.75, 4., 225.)
    }
}

fn aim(mut delta: [f64; 3], speed: f64, spread: [f64; 3]) -> Option<[f64; 3]> {
    delta[1] += delta[0].hypot(delta[2]) * 0.2;
    let len = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
    (len.is_finite() && len > 0.)
        .then(|| std::array::from_fn(|i| (delta[i] / len + spread[i] * 0.0172275 * 8.) * speed))
}

fn allowed(world: World<'_>, shooter: Entity<'_>, target: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    if shooter.id() == target.id() || target.flags() & entities::ENTITY_ALIVE == 0 {
        return false;
    }
    if let Some(owner) = super::pack3::owner(shooter) {
        if mobs.uuid(target) == Some(owner)
            || mobs.pet_owner(target) == Some(owner)
            || super::pack3::owner(target) == Some(owner)
        {
            return false;
        }
        if mobs.by_uuid(world, &owner).is_some_and(|id| {
            entities
                .with_entity(world, id, |player| mobs.allied(player, target))
                .unwrap_or(false)
        }) {
            return false;
        }
    } else if mobs.kind(target) == Some(KIND) {
        return false;
    }
    !mobs.allied(shooter, target)
}

struct Shot {
    id: i32,
    uuid: [u8; 16],
    shooter: i32,
    shooter_uuid: [u8; 16],
    velocity: [f64; 3],
    dart: bool,
    age: u8,
    hits: Vec<[u8; 16]>,
}
static FLIGHTS: LazyLock<Mutex<HashMap<&'static str, Vec<Shot>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn fire(world: World<'_>, mob: Entity<'_>, target: i32, dart: bool) {
    let (Ok(mobs), Ok(entities), Some(view), Some(dimension)) = (
        mobs::require(),
        entities::require(),
        mob.view(),
        world.dimension_id(),
    ) else {
        return;
    };
    let Some(shooter_uuid) = mobs.uuid(mob) else {
        return;
    };
    let mut from = view.position;
    from[1] += mob.eye_height().unwrap_or(0.6) - 0.1;
    let Some(delta) = entities
        .with_entity(world, target, |enemy| {
            let view2 = enemy.view()?;
            let mut d = std::array::from_fn(|i| view2.position[i] - view.position[i]);
            d[0] += view2.motion[0];
            d[2] += view2.motion[2];
            d[1] += enemy.eye_height()? - 1.1;
            Some(d)
        })
        .flatten()
    else {
        return;
    };
    let spread = std::array::from_fn(|_| {
        let uniform = || super::random(1 << 24) as f64 / (1 << 24) as f64;
        uniform() - uniform()
    });
    let Some(velocity) = aim(delta, ranged_stats(dart).0, spread) else {
        return;
    };
    // shortcut: native arrow/snowball carriers stand in for the tossed-item visuals.
    let Some(id) = mobs.spawn_controlled_projectile(
        world,
        if dart {
            "minecraft:arrow"
        } else {
            "minecraft:snowball"
        },
        mob.id(),
        from,
        velocity,
    ) else {
        return;
    };
    let Some(uuid) = entities
        .with_entity(world, id, |actor| mobs.uuid(actor))
        .flatten()
    else {
        return;
    };
    FLIGHTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(dimension)
        .or_default()
        .push(Shot {
            id,
            uuid,
            shooter: mob.id(),
            shooter_uuid,
            velocity,
            dart,
            age: 0,
            hits: Vec::new(),
        });
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            view.position,
            "minecraft:entity.witch.throw",
            effects::SOUND_NEUTRAL,
            1.,
            0.8 + super::random(1 << 24) as f32 / (1 << 24) as f32 * 0.4,
        );
        effects.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            view.position,
            Some(mob.id()),
        );
    }
}

fn impact(world: World<'_>, at: [f64; 3], dart: bool) {
    if let Ok(effects) = effects::require() {
        effects.particles_with_options(
            world,
            "minecraft:item",
            at,
            [0.04; 3],
            0.08,
            8,
            ParticleOption::Item(if dart {
                "alexsmobs:ancient_dart"
            } else {
                "minecraft:cobblestone"
            }),
            None,
        );
    }
}

pub(super) fn segment_loaded(world: World<'_>, from: [f64; 3], velocity: [f64; 3]) -> bool {
    let steps = ((velocity.iter().map(|v| v * v).sum::<f64>().sqrt() * 4.).ceil() as usize).max(1);
    (0..=steps).all(|i| {
        let [x, y, z] = std::array::from_fn(|axis| {
            (from[axis] + velocity[axis] * i as f64 / steps as f64).floor() as i32
        });
        world.collision_shape(Pos { x, y, z }).is_some()
    })
}

pub fn tick_flights(world: World<'_>) {
    let (Ok(mobs), Ok(entities), Some(dimension)) =
        (mobs::require(), entities::require(), world.dimension_id())
    else {
        return;
    };
    let mut shots = FLIGHTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(dimension)
        .unwrap_or_default();
    shots.retain_mut(|shot| {
        entities
            .with_entity(world, shot.id, |actor| {
                if mobs.uuid(actor) != Some(shot.uuid) {
                    return false;
                }
                let Some(view) = actor.view() else {
                    return false;
                };
                if shot.age >= 80 || !segment_loaded(world, view.position, shot.velocity) {
                    actor.discard();
                    return false;
                }
                let hit = mobs.step_controlled_projectile_hit(actor, shot.velocity, |candidate| {
                    candidate.id() != shot.shooter
                        && mobs
                            .uuid(candidate)
                            .is_some_and(|uuid| !shot.hits.contains(&uuid))
                });
                let keep = match hit {
                    Some((ProjectileStep::Miss(_), _)) => true,
                    Some((ProjectileStep::Entity(at), Some((id, multiplier)))) => {
                        entities.with_entity(world, id, |target| {
                            if let Some(uuid) = mobs.uuid(target) {
                                shot.hits.push(uuid);
                            }
                            entities.with_entity(world, shot.shooter, |shooter| {
                                if mobs.uuid(shooter) == Some(shot.shooter_uuid)
                                    && allowed(world, shooter, target)
                                {
                                    mobs.hurt_from(
                                        target,
                                        actor,
                                        shooter,
                                        "minecraft:thrown",
                                        ranged_stats(shot.dart).1 * multiplier,
                                    );
                                }
                            });
                        });
                        if !shot.dart {
                            impact(world, at, false);
                        }
                        shot.dart
                    }
                    Some((ProjectileStep::Block(at), _)) => {
                        impact(world, at, shot.dart);
                        false
                    }
                    _ => false,
                };
                if keep {
                    shot.age += 1;
                    shot.velocity = shot.velocity.map(|v| v * 0.99);
                    shot.velocity[1] -= 0.03;
                } else {
                    actor.discard();
                }
                keep
            })
            .unwrap_or(false)
    });
    if !shots.is_empty() {
        FLIGHTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .extend(shots);
    }
}

pub fn pose(world: World<'_>, mob: Entity<'_>) -> &'static str {
    let Some(attack) = Attack::load(mob) else {
        return "";
    };
    let Some(now) = world.game_time() else {
        return "";
    };
    if (0..window(attack.ranged).1).contains(&now.saturating_sub(attack.start)) {
        if attack.ranged { "throw" } else { "scratch" }
    } else {
        ""
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(mobs), Ok(entities), Ok(goals), Some(now), Some(view)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        mob_ai::require_goal_control(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(ATTACK, &[]);
        ai.stop(mob);
        return false;
    }
    if super::pack3_capuchin::sitting(mob) {
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some((uuid, position)) = entities
        .with_entity(world, target, |enemy| {
            if !allowed(world, mob, enemy) {
                return None;
            }
            Some((mobs.uuid(enemy)?, enemy.view()?.position))
        })
        .flatten()
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    let dart = super::pack3_capuchin::has_dart(mob);
    let mounted = mob.vehicle().is_some();
    let ranged = dart || mounted || mob.data(DECISION).is_some_and(|bytes| bytes == [1]);
    let predicates = goals.target_predicates(mob, target);
    let visible = predicates & predicate::LINE_OF_SIGHT != 0;
    let distance: f64 = view
        .position
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    if !mounted {
        ai.look_at(mob, position);
    }
    if let Some(mut attack) = Attack::load(mob).filter(|a| {
        a.target == uuid && (0..window(a.ranged).1).contains(&now.saturating_sub(a.start))
    }) {
        if !attack.spent && now.saturating_sub(attack.start) == window(attack.ranged).0 {
            attack.spent = true;
            if attack.save(mob) {
                if attack.ranged {
                    fire(world, mob, target, dart);
                } else {
                    // EntityCapuchinMonkey.tick strikes its retained living target
                    // at frame ten without another range or sight check.
                    mob.change(&entities::EntityChange {
                        mask: entities::SET_MOTION,
                        motion: super::pack3::gorilla_lunge(view.motion, view.yaw),
                        ..Default::default()
                    });
                    entities.with_entity(world, target, |enemy| {
                        if mobs.uuid(enemy) != Some(uuid) {
                            return;
                        }
                        if let Some(v) = enemy.view() {
                            enemy.change(&entities::EntityChange {
                                mask: entities::SET_MOTION,
                                motion: super::pack3::gorilla_knockback(
                                    v.motion,
                                    view.position,
                                    v.position,
                                    enemy
                                        .attribute_value("minecraft:knockback_resistance")
                                        .unwrap_or(0.),
                                    v.on_ground,
                                ),
                                ..Default::default()
                            });
                        }
                    });
                    let damage = mobs::require_lifecycle()
                        .ok()
                        .and_then(|lifecycle| {
                            lifecycle.attribute_base(mob, "minecraft:attack_damage")
                        })
                        .unwrap_or(2.) as f32;
                    ai.attack(world, mob, target, damage);
                }
                // shortcut: hostile classification is not yet exposed; alternate on unarmed attacks.
                mob.set_data(DECISION, &[u8::from(!attack.ranged)]);
            }
        }
    } else if visible
        && (if ranged {
            distance <= ranged_stats(dart).2
        } else {
            predicates & predicate::IN_MELEE_RANGE != 0
        })
    {
        Attack {
            start: now,
            target: uuid,
            ranged,
            spent: false,
        }
        .save(mob);
    }
    if !mounted {
        if if ranged {
            distance <= ranged_stats(dart).2 && visible
        } else {
            predicates & predicate::IN_MELEE_RANGE != 0
        } {
            ai.stop(mob);
        } else {
            ai.walk_to(mob, position, 1.);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_attack_frames_damage_and_launch_speed() {
        assert_eq!(window(true), (5, 12));
        assert_eq!(window(false), (10, 20));
        for (dart, speed, damage, range) in [(true, 1.15, 8., 450.), (false, 0.75, 4., 225.)] {
            assert_eq!(ranged_stats(dart), (speed, damage, range));
            let v = aim([10., 0., 0.], speed, [0.; 3]).unwrap();
            assert!((v[0].hypot(v[1]) - speed).abs() < 1e-9);
            assert!((v[1] / v[0] - 0.2).abs() < 1e-9);
        }
        assert!(aim([0.; 3], 1., [0.; 3]).is_none());
        let straight = aim([10., 0., 0.], 1.15, [0.; 3]).unwrap();
        let spread = aim([10., 0., 0.], 1.15, [0., 0., 1.]).unwrap();
        assert_eq!(straight[0], spread[0]);
        assert!((spread[2] - 1.15 * 0.0172275 * 8.).abs() < 1e-9);
    }
}
