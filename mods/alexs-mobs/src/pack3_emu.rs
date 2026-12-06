//! Emu scratch combat and projectile impact evasion from release 1.22.9.
use crate::MobNbt;
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{self, Entity},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, ProjectileImpact},
    projectile_world,
};

pub const KIND: &str = "alexsmobs:emu";
pub const MELEE: u64 = 3004;
const SCRATCH: &str = "alexsmobs:emu_scratch";
const DODGE: &str = "alexsmobs:emu_dodge";
const REVENGE: &str = "alexsmobs:emu_revenge";
const EGG_TIMER: &str = "alexsmobs:emu_egg_timer";
pub(super) const ANIMAL_EGG: &str = "alexsmobs:animal_egg";

fn state(mob: Entity<'_>, key: &str) -> MobNbt {
    mob.data(key)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

fn save(mob: Entity<'_>, key: &str, state: &MobNbt) -> bool {
    fastnbt::to_bytes(state).is_ok_and(|bytes| mob.set_data(key, &bytes))
}

fn time(state: &MobNbt, key: &str) -> Option<i64> {
    match state.get(key) {
        Some(Value::Long(t)) => Some(*t),
        _ => None,
    }
}

fn active(now: i64, start: Option<i64>, duration: i64) -> Option<i64> {
    now.checked_sub(start?)
        .filter(|t| (0..duration).contains(t))
}

fn dodge_cancel(elapsed: i64) -> bool {
    (0..7).contains(&elapsed)
}

fn scratch_bit(elapsed: i64) -> i8 {
    match elapsed {
        8 => 1,
        15 => 2,
        _ => 0,
    }
}

fn next_egg_time(roll: u64) -> i64 {
    6000 + (roll % 6000) as i64
}

fn egg_tick(remaining: i64, adult: bool) -> i64 {
    if adult {
        remaining.saturating_sub(1)
    } else {
        remaining
    }
}

fn lay_egg(world: World<'_>, mob: Entity<'_>, adult: bool) {
    let mut egg = state(mob, EGG_TIMER);
    let remaining = egg_tick(
        time(&egg, "Remaining").unwrap_or_else(|| next_egg_time(super::random(6000))),
        adult,
    );
    let remaining = if adult && remaining <= 0 {
        let (Some(view), Ok(stacks)) = (mob.view(), moddedmc_api::stacks::require()) else {
            return;
        };
        let stack = MobNbt::from([
            ("id".into(), Value::String("alexsmobs:emu_egg".into())),
            ("count".into(), Value::Int(1)),
        ]);
        if fastnbt::to_bytes(&stack)
            .ok()
            .and_then(|bytes| stacks.spawn(world, view.position, [0.; 3], &bytes))
            .is_none()
        {
            return;
        }
        super::desert::mob_sound(world, mob, "minecraft:entity.chicken.egg", 1.);
        next_egg_time(super::random(6000))
    } else {
        remaining
    };
    egg.insert("Remaining".into(), Value::Long(remaining));
    save(mob, EGG_TIMER, &egg);
}

fn dodge_vector(velocity: [f64; 3], left: bool) -> [f64; 3] {
    let length = velocity.into_iter().map(|v| v * v).sum::<f64>().sqrt();
    if length <= f64::EPSILON || !length.is_finite() {
        return [0.; 3];
    }
    let sign = if left { -1. } else { 1. };
    [
        sign * velocity[2] / length,
        velocity[1] / length,
        -sign * velocity[0] / length,
    ]
}

fn projectile_impact(hit: ProjectileImpact<'_>) -> bool {
    if let Some(Value::String(item)) = state(hit.projectile, ANIMAL_EGG).get("Item")
        && let Some(kind) = egg_species(item)
    {
        hatch_animal_egg(hit, kind);
        return true;
    }
    let (Some(mob), Ok(mobs), Some(now), Some(projectile)) = (
        hit.target,
        mobs::require(),
        hit.world.game_time(),
        hit.projectile.view(),
    ) else {
        return false;
    };
    if mobs.kind(mob) != Some(KIND) {
        return false;
    }
    if let Ok(projectiles) = projectile_world::require() {
        projectiles.clear_piercing(hit.projectile);
    }
    let Some(view) = mob.view() else {
        return false;
    };
    let dodge = state(mob, DODGE);
    if let Some(elapsed) = active(now, time(&dodge, "Start"), 10) {
        return dodge_cancel(elapsed);
    }
    // Java look.yRot(+PI/2) points right. Choose the side farther from the projectile.
    let yaw = f64::from(view.yaw).to_radians();
    let side = (projectile.position[0] - view.position[0]) * yaw.cos()
        + (projectile.position[2] - view.position[2]) * yaw.sin();
    let left = if side == 0. {
        super::random(2) == 0
    } else {
        side < 0.
    };
    let vector = dodge_vector(projectile.motion, left);
    if !save(
        mob,
        DODGE,
        &MobNbt::from([
            ("Start".into(), Value::Long(now)),
            ("Left".into(), Value::Byte(i8::from(left))),
        ]),
    ) {
        return false;
    }
    if let Some(owner) = hit.projectile.projectile_owner()
        && let Ok(entities) = entities::require()
    {
        entities.with_entity(hit.world, owner, |shooter| {
            if shooter.registry_id() == "minecraft:player" {
                mobs.fire_criterion_trigger(shooter, DODGE, "{}");
            }
        });
    }
    mob.set_data(SCRATCH, &[]);
    let step = [vector[0] * 0.25, 0.1, vector[2] * 0.25];
    if mobs.movement_collided(mob) == Some(false) {
        mob.move_by(step);
    }
    mob.change(&entities::EntityChange {
        mask: entities::SET_MOTION,
        motion: [
            view.motion[0] + vector[0] * 0.5,
            view.motion[1] + 0.32,
            view.motion[2] + vector[2] * 0.5,
        ],
        ..Default::default()
    });
    true
}

// EntityEmuEgg.java:55–69: one in eight hatches; one in 32
// successful hatches produces four babies.
fn emu_hatch_count(hatch: u64, multiple: u64) -> usize {
    if hatch != 0 {
        0
    } else if multiple == 0 {
        4
    } else {
        1
    }
}

fn egg_species(item: &str) -> Option<&'static str> {
    match item {
        "alexsmobs:emu_egg" => Some(KIND),
        "alexsmobs:cockroach_ootheca" => Some("alexsmobs:cockroach"),
        _ => None,
    }
}

// EntityCockroachEgg.java:60–67: zero, one or two newborn cockroaches.
fn cockroach_hatch_count(roll: u64) -> usize {
    (roll % 3) as usize
}

fn hatch_animal_egg(hit: ProjectileImpact<'_>, kind: &str) {
    // Cockroach eggs broadcast before and after hatching in the release.
    if kind != KIND {
        let _ = hit.projectile.broadcast_event(3);
    }
    let _ = hit.projectile.broadcast_event(3);
    if hit.projectile.discard() {
        hatch_eggs_at(hit.world, kind, hit.position);
    }
}

pub(super) fn hatch_eggs_at(world: World<'_>, kind: &str, position: [f64; 3]) {
    let count = if kind == KIND {
        emu_hatch_count(super::random(8), super::random(32))
    } else {
        cockroach_hatch_count(super::random(3))
    };
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return;
    };
    for _ in 0..count {
        if let Some(id) = mobs.spawn(world, kind, position) {
            entities.with_entity(world, id, |baby| {
                mobs.set_age(baby, -24000);
                if kind == KIND {
                    super::pack3::set_emu_egg_variant(baby);
                }
            });
        }
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    projectile_world::require()
        .and_then(|projectiles| projectiles.require_clear_piercing())
        .map_err(missing)?;
    let mobs = mobs::require().map_err(missing)?;
    mobs.register_criterion_trigger(reg, DODGE)?;
    mobs.on_projectile_impact(reg, projectile_impact)?;
    mob_ai::require().map_err(missing)?.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: MELEE,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(lifecycle), Ok(goals)) = (
        mob_ai::require(),
        mobs::require_lifecycle(),
        mob_ai::require_goal_control(),
    ) else {
        return;
    };
    if mob.age() == Some(1) {
        use mob_ai::native_goal_kind as native;
        goals.remove(mob, native::MELEE_ATTACK, None);
        goals.remove(mob, native::REVENGE, None);
        goals.remove(mob, native::ACTIVE_TARGET, None);
        goals.add(mob, native::REVENGE, 1, 1., "");
        if super::config::emu_target_skeletons() {
            for kind in [
                "minecraft:skeleton",
                "minecraft:stray",
                "minecraft:wither_skeleton",
                "minecraft:bogged",
            ] {
                goals.add(mob, native::ACTIVE_TARGET, 2, 1., kind);
            }
            goals.add(mob, native::ACTIVE_TARGET, 3, 1., "minecraft:pillager");
        }
    }
    if lifecycle.age(mob).is_some_and(|age| age < 0) && ai.target(mob).is_some() {
        ai.set_target(world, mob, None);
    }
    if let Some(age) = lifecycle.age(mob)
        && mobs::require().is_ok_and(|mobs| mobs.health(mob).is_some_and(|(hp, _)| hp > 0.))
    {
        lay_egg(world, mob, age >= 0);
    }
}

pub fn hurt(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(entities), Ok(lifecycle), Some(now), Some(body)) = (
        mobs::require(),
        entities::require(),
        mobs::require_lifecycle(),
        world.game_time(),
        mob.body(),
    ) else {
        return;
    };
    let flee = 100 + super::random(5) as i64;
    let direct = mobs.last_hurt_by_mob(mob).is_some();
    let cooldown = |animal: Entity<'_>, duration| {
        save(
            animal,
            REVENGE,
            &MobNbt::from([("Until".into(), Value::Long(now.saturating_add(duration)))]),
        );
    };
    for id in entities.entities_in(
        world,
        [body.min[0] - 15., body.min[1] - 7.5, body.min[2] - 15.],
        [body.max[0] + 15., body.max[1] + 7.5, body.max[2] + 15.],
        mob.id(),
    ) {
        entities.with_entity(world, id, |other| {
            if mobs.kind(other) == Some(KIND) {
                let duration = if direct
                    && lifecycle.age(other).is_some_and(|age| age < 0)
                    && super::random(2) == 0
                {
                    10 + super::random(30) as i64
                } else {
                    flee
                };
                cooldown(other, duration);
            }
        });
    }
    cooldown(
        mob,
        if direct {
            10 + super::random(30) as i64
        } else {
            flee
        },
    );
}

pub fn pose(world: World<'_>, mob: Entity<'_>) -> &'static str {
    let Some(now) = world.game_time() else {
        return "";
    };
    let dodge = state(mob, DODGE);
    if active(now, time(&dodge, "Start"), 10).is_some() {
        return if dodge.get("Left") == Some(&Value::Byte(1)) {
            "dodge_left"
        } else {
            "dodge_right"
        };
    }
    if active(now, time(&state(mob, SCRATCH), "Start"), 20).is_some() {
        "scratch"
    } else {
        ""
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (
        Ok(ai),
        Ok(goals),
        Ok(mobs),
        Ok(lifecycle),
        Ok(entities),
        Some(now),
        Some(view),
        Some(body),
    ) = (
        mob_ai::require(),
        mob_ai::require_goal_control(),
        mobs::require(),
        mobs::require_lifecycle(),
        entities::require(),
        world.game_time(),
        mob.view(),
        mob.body(),
    )
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(SCRATCH, &[]);
        ai.stop(mob);
        return false;
    }
    if lifecycle.age(mob).is_none_or(|age| age < 0)
        || time(&state(mob, REVENGE), "Until").is_some_and(|until| now < until)
    {
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some((uuid, position, width)) = entities
        .with_entity(world, target, |other| {
            if mobs.health(other).is_none_or(|(hp, _)| hp <= 0.) {
                return None;
            }
            let body = other.body()?;
            Some((
                mobs.uuid(other)?,
                other.view()?.position,
                body.max[0] - body.min[0],
            ))
        })
        .flatten()
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    if active(now, time(&state(mob, DODGE), "Start"), 10).is_some() {
        ai.stop(mob);
        return true;
    }
    let distance = view
        .position
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>();
    let reach = (2. * (body.max[0] - body.min[0])).powi(2) + width + 2.5;
    ai.look_at(mob, position);
    let mut attack = state(mob, SCRATCH);
    let target_uuid = Value::ByteArray(fastnbt::ByteArray::new(
        uuid.into_iter().map(|b| b as i8).collect(),
    ));
    if let Some(elapsed) = active(now, time(&attack, "Start"), 20)
        .filter(|_| attack.get("Target") == Some(&target_uuid))
    {
        let bit = scratch_bit(elapsed);
        let hits = match attack.get("Hits") {
            Some(Value::Byte(bits)) => *bits,
            _ => 0,
        };
        if bit != 0 && hits & bit == 0 && distance < 16. {
            attack.insert("Hits".into(), Value::Byte(hits | bit));
            if save(mob, SCRATCH, &attack) {
                let yaw = f64::from(view.yaw).to_radians();
                mob.change(&entities::EntityChange {
                    mask: entities::SET_MOTION,
                    motion: [
                        view.motion[0] - yaw.sin() * 0.02,
                        view.motion[1],
                        view.motion[2] + yaw.cos() * 0.02,
                    ],
                    ..Default::default()
                });
                entities.with_entity(world, target, |other| {
                    if mobs.uuid(other) != Some(uuid) {
                        return;
                    }
                    if let Some(v) = other.view() {
                        let x = v.position[0] - view.position[0];
                        let z = v.position[2] - view.position[2];
                        if x.hypot(z) > f64::EPSILON {
                            let yaw = x.atan2(-z).to_degrees() as f32;
                            let resistance = other
                                .attribute_value("minecraft:knockback_resistance")
                                .unwrap_or(0.);
                            other.change(&entities::EntityChange {
                                mask: entities::SET_MOTION,
                                motion: super::pack3::kangaroo_knockback(
                                    v.motion,
                                    yaw,
                                    0.4,
                                    resistance,
                                    v.on_ground,
                                ),
                                ..Default::default()
                            });
                        }
                    }
                });
                ai.attack(
                    world,
                    mob,
                    target,
                    lifecycle
                        .attribute_base(mob, "minecraft:attack_damage")
                        .unwrap_or(3.) as f32,
                );
            }
        }
    } else if distance <= reach
        && goals.target_predicates(mob, target) & mob_ai::native_target_predicate::LINE_OF_SIGHT
            != 0
    {
        save(
            mob,
            SCRATCH,
            &MobNbt::from([
                ("Start".into(), Value::Long(now)),
                ("Target".into(), target_uuid),
            ]),
        );
    }
    if distance > reach {
        ai.walk_to(mob, position, 1.3);
    } else {
        ai.stop(mob);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dodge_advancement_uses_the_registered_trigger_and_release_parent() {
        let advancement: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/advancement/alexsmobs/emu_dodge.json"
        ))
        .unwrap();
        assert_eq!(advancement["criteria"]["ex"]["trigger"], DODGE);
        assert_eq!(advancement["parent"], "alexsmobs:alexsmobs/emu");
        assert_eq!(advancement["requirements"], serde_json::json!([["ex"]]));
    }

    #[test]
    fn emu_egg_hatch_distribution() {
        // EntityEmuEgg.java:55–69
        let counts: Vec<_> = (0..8)
            .flat_map(|a| (0..32).map(move |b| emu_hatch_count(a, b)))
            .collect();
        assert_eq!(counts.iter().filter(|&&n| n == 0).count(), 224);
        assert_eq!(counts.iter().filter(|&&n| n == 1).count(), 31);
        assert_eq!(counts.iter().filter(|&&n| n == 4).count(), 1);
    }
    #[test]
    fn cockroach_ootheca_hatches_zero_to_two_cockroaches() {
        // EntityCockroachEgg.java:60–67 and ItemAnimalEgg.java:33–36.
        assert_eq!(
            egg_species("alexsmobs:cockroach_ootheca"),
            Some("alexsmobs:cockroach")
        );
        assert_eq!(egg_species("alexsmobs:emu_egg"), Some(KIND));
        assert_eq!(egg_species("minecraft:egg"), None);
        assert_eq!(
            (0..3).map(cockroach_hatch_count).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }
    #[test]
    fn release_dodge_and_scratch_windows() {
        assert_eq!((0..10).filter(|t| dodge_cancel(*t)).count(), 7);
        assert_eq!(
            (0..20).filter(|t| scratch_bit(*t) != 0).collect::<Vec<_>>(),
            vec![8, 15]
        );
        assert_eq!(dodge_vector([0., 0., 2.], true), [-1., 0., 0.]);
        assert_eq!(dodge_vector([0., 0., 2.], false), [1., 0., 0.]);
        assert_eq!(dodge_vector([0.; 3], true), [0.; 3]);
    }
    #[test]
    fn egg_timer_pauses_for_babies_and_uses_release_interval() {
        assert_eq!(next_egg_time(0), 6000);
        assert_eq!(next_egg_time(5999), 11999);
        assert_eq!(egg_tick(1, false), 1);
        assert_eq!(egg_tick(1, true), 0);
    }
}
