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
pub const PANIC: u64 = 3015;
pub const RETALIATE: u64 = 3016;
pub const WANDER: u64 = 3017;
const SCRATCH: &str = "alexsmobs:emu_scratch";
const DODGE: &str = "alexsmobs:emu_dodge";
const REVENGE: &str = "alexsmobs:emu_revenge";
const EGG_TIMER: &str = "alexsmobs:emu_egg_timer";
const IDLE: &str = "alexsmobs:emu_idle";
const PANIC_DESTINATION: &str = "alexsmobs:emu_panic_destination";
const WANDER_DESTINATION: &str = "alexsmobs:emu_wander_destination";
const RETALIATION_SEEN: &str = "alexsmobs:emu_retaliation_seen";
const RETALIATION_ACTIVE: &str = "alexsmobs:emu_retaliation_active";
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

fn idle_pose(now: i64, idle: &MobNbt) -> Option<&'static str> {
    let puzzled = idle.get("Puzzled") == Some(&Value::Byte(1));
    active(now, time(idle, "Start"), if puzzled { 30 } else { 25 })
        .map(|_| if puzzled { "puzzled" } else { "peck_ground" })
}

fn speed_factor(idle: bool, lava: bool) -> f64 {
    (if idle { f64::from(0.15_f32) } else { 1. }) * if lava { f64::from(0.2_f32) } else { 1. }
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
    mob.set_data(IDLE, &[]);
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
    let ai = mob_ai::require().map_err(missing)?;
    ai.require_native_panic_state().map_err(missing)?;
    mobs::require_attribute_modifiers().map_err(missing)?;
    for (key, priority, controls) in [
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (PANIC, 2, goal_control::MOVE),
        (WANDER, 5, goal_control::MOVE),
        (RETALIATE, 1, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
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
        goals.remove(mob, native::WANDER, None);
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
    if let Some(now) = world.game_time() {
        let revenge = state(mob, REVENGE);
        if time(&revenge, "Until").is_none_or(|until| now >= until)
            && revenge.get("Direct") != Some(&Value::Byte(1))
            && ai.last_hurt_by(mob).is_some()
        {
            ai.remember_attacker(mob, None);
        }
        let mut idle = state(mob, IDLE);
        if idle_pose(now, &idle).is_none()
            && ai.last_hurt_by(mob).is_none()
            && ai.target(mob).is_none()
            && active(now, time(&state(mob, DODGE), "Start"), 10).is_none()
            && active(now, time(&state(mob, SCRATCH), "Start"), 20).is_none()
            && let Some(view) = mob.view()
            && view.motion.into_iter().map(|v| v * v).sum::<f64>() < 0.03
            && super::random(190) == 0
        {
            let puzzled = super::random(3) == 0;
            if puzzled || view.on_ground {
                idle = MobNbt::from([
                    ("Start".into(), Value::Long(now)),
                    ("Puzzled".into(), Value::Byte(i8::from(puzzled))),
                ]);
                save(mob, IDLE, &idle);
            }
        }
        if let Ok(modifiers) = mobs::require_attribute_modifiers() {
            let factor = speed_factor(
                idle_pose(now, &idle).is_some(),
                mob.water_contact().is_some_and(|(_, _, lava)| lava),
            );
            if factor == 1. {
                modifiers.remove(mob, "minecraft:movement_speed", IDLE);
            } else {
                modifiers.set(
                    mob,
                    "minecraft:movement_speed",
                    IDLE,
                    factor - 1.,
                    mobs::AttributeOperation::AddMultipliedTotal,
                    false,
                );
            }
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
    let cooldown = |animal: Entity<'_>, duration, attacked: Option<bool>| {
        let mut revenge = state(animal, REVENGE);
        revenge.insert("Until".into(), Value::Long(now.saturating_add(duration)));
        if let Some(attacked) = attacked {
            revenge.insert("Direct".into(), Value::Byte(i8::from(attacked)));
        }
        save(animal, REVENGE, &revenge);
    };
    for id in entities.entities_in(
        world,
        [body.min[0] - 15., body.min[1] - 7.5, body.min[2] - 15.],
        [body.max[0] + 15., body.max[1] + 7.5, body.max[2] + 15.],
        mob.id(),
    ) {
        entities.with_entity(world, id, |other| {
            if mobs.kind(other) == Some(KIND) {
                let baby_roll =
                    lifecycle.age(other).is_some_and(|age| age < 0) && super::random(2) == 0;
                let duration = if direct && baby_roll {
                    10 + super::random(30) as i64
                } else {
                    flee
                };
                cooldown(other, duration, baby_roll.then_some(direct));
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
        Some(direct),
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
        idle_pose(now, &state(mob, IDLE)).unwrap_or("")
    }
}

fn herd(world: World<'_>, mob: Entity<'_>, mut visit: impl FnMut(Entity<'_>)) {
    let (Ok(entities), Ok(mobs), Some(view)) = (entities::require(), mobs::require(), mob.view())
    else {
        return;
    };
    let [x, y, z] = view.position;
    for id in entities.entities_in(
        world,
        [x - 14.5, y - 14.5, z - 14.5],
        [x + 15.5, y + 15.5, z + 15.5],
        mob.id(),
    ) {
        entities.with_entity(world, id, |other| {
            if mobs.kind(other) == Some(KIND) && other.flags() & entities::ENTITY_ALIVE != 0 {
                visit(other);
            }
        });
    }
}

pub fn movement_goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
        return false;
    };
    let destination = if key == PANIC {
        PANIC_DESTINATION
    } else {
        WANDER_DESTINATION
    };
    match phase {
        goal_phase::CAN_START => {
            let target = if key == PANIC {
                let Some((attacker, _)) = ai.last_hurt_by(mob) else {
                    return false;
                };
                let Some(threat) = entities
                    .with_entity(world, attacker, |other| {
                        (other.flags() & entities::ENTITY_ALIVE != 0)
                            .then(|| other.view().map(|v| v.position))
                            .flatten()
                    })
                    .flatten()
                else {
                    return false;
                };
                let water = if super::burning(mob) {
                    mob.view().and_then(|v| {
                        let [x, y, z] = v.position.map(|v| v.floor() as i32);
                        super::closest_water(moddedmc_api::Pos { x, y, z }, |at| {
                            world.fluid_id(at).is_some_and(|id| {
                                matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water")
                            })
                        })
                        .map(|p| [f64::from(p.x), f64::from(p.y), f64::from(p.z)])
                    })
                } else {
                    None
                };
                water.or_else(|| {
                    herd(world, mob, |other| {
                        ai.remember_attacker(other, Some(attacker));
                    });
                    ai.sample_land_pos(mob, 16, 7, Some(threat))
                })
            } else {
                if ai.idle_ticks(mob).is_none_or(|t| t >= 100) || super::random(110) != 0 {
                    return false;
                }
                ai.sample_land_pos(mob, 10, 7, None)
            };
            super::save_gazelle_destination(mob, destination, target)
        }
        goal_phase::START => {
            if let Some(target) = super::take_gazelle_destination(mob, destination) {
                ai.walk_to(mob, target, if key == PANIC { 1.5 } else { 1. });
            }
            false
        }
        goal_phase::CONTINUE => ai.navigating(mob),
        goal_phase::STOP => {
            if key == WANDER {
                ai.stop(mob);
            }
            false
        }
        _ => false,
    }
}

pub fn retaliation_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(mobs), Ok(entities), Some(now)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        world.game_time(),
    ) else {
        return false;
    };
    let adult = |e| mobs.age(e).is_some_and(|age| age >= 0);
    let valid = |id| {
        entities
            .with_entity(world, id, |other| {
                other.flags() & entities::ENTITY_ALIVE != 0
                    && other.is_attackable() == Some(true)
                    && !mobs.allied(mob, other)
            })
            .unwrap_or(false)
    };
    let direct = state(mob, REVENGE).get("Direct") == Some(&Value::Byte(1));
    match phase {
        goal_phase::CAN_START => ai.last_hurt_by(mob).is_some_and(|(id, hit)| {
            mob.opaque_data(RETALIATION_SEEN).as_deref() != Some(&hit.to_le_bytes()) && valid(id)
        }),
        goal_phase::START => {
            if let Some((id, hit)) = ai.last_hurt_by(mob).filter(|(id, _)| valid(*id)) {
                mob.set_opaque_data(RETALIATION_SEEN, &hit.to_le_bytes());
                if adult(mob) && direct {
                    if ai.set_target(world, mob, Some(id)) {
                        mob.set_opaque_data(RETALIATION_ACTIVE, &id.to_le_bytes());
                    }
                } else if !direct {
                    herd(world, mob, |other| {
                        if mobs.age(other).is_some_and(|age| age >= 0)
                            && ai.target(other).is_none()
                            && time(&state(other, REVENGE), "Until")
                                .is_none_or(|until| now >= until)
                        {
                            ai.set_target(world, other, Some(id));
                        }
                    });
                }
            }
            false
        }
        goal_phase::CONTINUE => {
            adult(mob)
                && mob
                    .opaque_data(RETALIATION_ACTIVE)
                    .and_then(|b| <[u8; 4]>::try_from(b).ok())
                    .map(i32::from_le_bytes)
                    .is_some_and(|id| ai.target(mob) == Some(id) && valid(id))
        }
        goal_phase::STOP => {
            if let Some(id) = mob
                .opaque_data(RETALIATION_ACTIVE)
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map(i32::from_le_bytes)
                && ai.target(mob) == Some(id)
            {
                ai.set_target(world, mob, None);
            }
            mob.set_opaque_data(RETALIATION_ACTIVE, &[]);
            false
        }
        _ => false,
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
    } else if idle_pose(now, &state(mob, IDLE)).is_none()
        && distance <= reach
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
    #[test]
    fn idle_animation_and_lava_speed_match_release() {
        let mut idle = MobNbt::from([("Start".into(), Value::Long(10))]);
        assert_eq!(idle_pose(34, &idle), Some("peck_ground"));
        assert_eq!(idle_pose(35, &idle), None);
        idle.insert("Puzzled".into(), Value::Byte(1));
        assert_eq!(idle_pose(39, &idle), Some("puzzled"));
        assert_eq!(idle_pose(40, &idle), None);
        assert!((speed_factor(true, true) - 0.03).abs() < 1e-8);
    }
}
