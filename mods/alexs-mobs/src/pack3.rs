//! Source attributes and standalone items for the third species pack.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use std::collections::HashMap;

const TAME_STATE: &str = "alexsmobs:pack3_taming";
const MEAL_STATE: &str = "alexsmobs:pack3_meal";
const FOOD_TARGET: &str = "alexsmobs:pack3_food_target";
const VARIANT_STATE: &str = "alexsmobs:pack3_variant";
const ELEPHANT: &str = "alexsmobs:elephant";
const GORILLA: &str = "alexsmobs:gorilla";
const KANGAROO: &str = "alexsmobs:kangaroo";
const EMU: &str = "alexsmobs:emu";
const CAPUCHIN: &str = "alexsmobs:capuchin_monkey";
pub const EAT: u64 = 17;
pub const PICK_UP_FOOD: u64 = 18;
pub const GORILLA_MELEE: u64 = 3001;
pub const ELEPHANT_MELEE: u64 = 3002;
pub const KANGAROO_MELEE: u64 = 3003;
pub const RIDE_PARENT: u64 = 3009;
pub const KANGAROO_FOLLOW: u64 = 3010;
const KANGAROO_COMMAND: &str = "alexsmobs:kangaroo_command";
const KANGAROO_IDLE_SIT: &str = "alexsmobs:kangaroo_idle_sit";
const KANGAROO_EAT_COOLDOWN: &str = "alexsmobs:kangaroo_eat_cooldown";
const KANGAROO_GRASS: &str = "alexsmobs:kangaroo_grass";
const KANGAROO_STAND: &str = "alexsmobs:kangaroo_stand";
const PARENT_TARGET: &str = "alexsmobs:pack3_parent";
const KANGAROO_ATTACK: &str = "alexsmobs:kangaroo_attack";
const KANGAROO_WATER: &str = "alexsmobs:kangaroo_water";
pub(super) const ELEPHANT_ATTACK: &str = "alexsmobs:elephant_attack";
pub(super) const ELEPHANT_CHARGE: &str = "alexsmobs:elephant_charge";

// EntityKangaroo's kick lasts 15 ticks; both punches last 13.
fn kangaroo_attack_window(attack: i32) -> (i64, i64, f64, f32) {
    match attack {
        1 => (6, 13, 0.85, 90.),
        2 => (6, 13, 0.85, -90.),
        _ => (8, 15, 1.3, 0.),
    }
}

pub(super) fn kangaroo_knockback(
    motion: [f64; 3],
    yaw: f32,
    strength: f64,
    resistance: f64,
    grounded: bool,
) -> [f64; 3] {
    let force = strength * (1. - resistance.clamp(0., 1.));
    if force <= 0. {
        return motion;
    }
    let yaw = f64::from(yaw).to_radians();
    [
        motion[0] * 0.5 - yaw.sin() * force,
        if grounded {
            (motion[1] * 0.5 + force).min(0.4)
        } else {
            motion[1]
        },
        motion[2] * 0.5 + yaw.cos() * force,
    ]
}

// The source samples fifteen columns and retains the last water surface found.
fn kangaroo_water_surface(
    mut pos: Pos,
    mut is_air: impl FnMut(Pos) -> Option<bool>,
    mut is_water: impl FnMut(Pos) -> bool,
) -> Option<Pos> {
    while pos.y > 1 && is_air(pos)? {
        pos.y -= 1;
    }
    is_water(pos).then_some(pos)
}

fn kangaroo_water_speed(distance_squared: f64) -> f64 {
    (distance_squared * 0.5).clamp(1., 2.3)
}

fn kangaroo_drowning_contact(distance: f64, width: f64, in_water: bool) -> bool {
    in_water && distance < (width + 1.).powi(2)
}

fn kangaroo_water_lure(
    world: World<'_>,
    mob: Entity<'_>,
    origin: [f64; 3],
    in_water: bool,
) -> Option<([f64; 3], f64)> {
    let content = content::require().ok()?;
    let is_water = |pos| {
        matches!(
            world.fluid_id(pos).as_deref(),
            Some("minecraft:water" | "minecraft:flowing_water")
        )
    };
    let mut state = read_state(mob, KANGAROO_WATER).unwrap_or_default();
    let timeout = match state.get("Ticks") {
        Some(Value::Int(ticks)) => *ticks,
        _ => 0,
    };
    let pos = match state.get("Position") {
        Some(Value::IntArray(coords)) if coords.len() == 3 => Some(Pos {
            x: coords[0],
            y: coords[1],
            z: coords[2],
        }),
        _ => None,
    };
    if let Some(pos) = pos.filter(|pos| is_water(*pos)) {
        let ticks = timeout.saturating_add(i32::from(in_water));
        if ticks != timeout {
            state.insert("Ticks".into(), Value::Int(ticks));
            write_state(mob, KANGAROO_WATER, &state);
        }
        let target = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
        return (ticks < 1400).then_some((
            target,
            kangaroo_water_speed(distance_squared(origin, target)),
        ));
    }
    let [x, y, z] = origin.map(|v| v.floor() as i32);
    let mut selected = None;
    for _ in 0..15 {
        let pos = Pos {
            x: x + super::random(15) as i32 - 7,
            y: y + 3,
            z: z + super::random(15) as i32 - 7,
        };
        if let Some(surface) = kangaroo_water_surface(
            pos,
            |at| {
                let mut states = [content::UNLOADED_STATE];
                if !world.read(&[at], &mut states) || states[0] == content::UNLOADED_STATE {
                    return None;
                }
                content.describe_state(states[0]).map(|name| {
                    matches!(
                        name.as_str(),
                        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                    )
                })
            },
            is_water,
        ) {
            selected = Some(surface);
        }
    }
    if let Some(pos) = selected {
        state.insert(
            "Position".into(),
            Value::IntArray(fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
        );
        write_state(mob, KANGAROO_WATER, &state);
    }
    None
}

fn kangaroo_melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (
        Ok(ai),
        Ok(entities),
        Ok(mobs),
        Ok(lifecycle),
        Ok(goals),
        Some(now),
        Some(view),
        Some(body),
    ) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mobs::require_lifecycle(),
        mob_ai::require_goal_control(),
        world.game_time(),
        mob.view(),
        mob.body(),
    )
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(KANGAROO_ATTACK, &[]);
        mob.set_data(KANGAROO_WATER, &[]);
        ai.stop(mob);
        return false;
    }
    if lifecycle.age(mob).is_none_or(|age| age < 0) || ordered_sit(mob) {
        ai.set_target(world, mob, None);
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some((uuid, position, width)) = entities
        .with_entity(world, target, |other| {
            if mobs.health(other).is_none_or(|(health, _)| health <= 0.) {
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
    if owner(mob) == Some(uuid) {
        ai.set_target(world, mob, None);
        return false;
    }
    if phase != goal_phase::TICK {
        return true;
    }
    ai.look_at(mob, position);
    let own_width = body.max[0] - body.min[0];
    let distance = distance_squared(view.position, position);
    let mut water_lure = None;
    if mobs
        .last_hurt_by_mob(mob)
        .is_some_and(|(attacker, _)| attacker == target)
    {
        entities.with_entity(world, target, |other| {
            if mobs.uuid(other) == Some(uuid)
                && kangaroo_drowning_contact(
                    distance,
                    own_width,
                    other.water_contact().is_some_and(|(wet, _, _)| wet),
                )
                && let Some(other_view) = other.view()
            {
                let mut motion = other_view.motion;
                motion[1] -= 0.09;
                other.change(&entities::EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
                if let Some(air) = other.air_supply() {
                    other.set_air_supply(air.saturating_sub(30));
                }
            }
        });
        water_lure = kangaroo_water_lure(
            world,
            mob,
            view.position,
            mob.water_contact().is_some_and(|(wet, _, _)| wet),
        );
    }
    let visible =
        goals.target_predicates(mob, target) & mob_ai::native_target_predicate::LINE_OF_SIGHT != 0;
    let state = read_state(mob, KANGAROO_ATTACK).unwrap_or_default();
    let attack = match state.get("Attack") {
        Some(Value::Int(kind)) => *kind,
        _ => 0,
    };
    let (strike, duration, strength, angle) = kangaroo_attack_window(attack);
    let elapsed = match state.get("Start") {
        Some(Value::Long(start)) if read_uuid(&state, "Target") == Some(uuid) => {
            now.checked_sub(*start)
        }
        _ => None,
    };
    if let Some(elapsed) = elapsed.filter(|tick| (0..duration).contains(tick)) {
        if elapsed == strike
            && visible
            && distance < (width + own_width + 1.).powi(2)
            && state.get("Hit") != Some(&Value::Byte(1))
        {
            let mut state = state;
            state.insert("Hit".into(), Value::Byte(1));
            if write_state(mob, KANGAROO_ATTACK, &state) {
                entities.with_entity(world, target, |other| {
                    if mobs.uuid(other) != Some(uuid) {
                        return;
                    }
                    if let Some(other_view) = other.view() {
                        let resistance = other
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.);
                        other.change(&entities::EntityChange {
                            mask: entities::SET_MOTION,
                            motion: kangaroo_knockback(
                                other_view.motion,
                                view.yaw + angle,
                                strength,
                                resistance,
                                other_view.on_ground,
                            ),
                            ..Default::default()
                        });
                    }
                });
                let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(4.) as f32;
                ai.attack(world, mob, target, damage);
            }
        }
    } else if visible && distance <= (2. * own_width).powi(2) + width + 5. {
        // Half kick, one quarter for each punch when no weapon is equipped.
        let attack = match super::random(4) {
            0 | 1 => 0,
            2 => 1,
            _ => 2,
        };
        write_state(
            mob,
            KANGAROO_ATTACK,
            &HashMap::from([
                ("Start".into(), Value::Long(now)),
                ("Attack".into(), Value::Int(attack)),
                ("Target".into(), uuid_value(uuid)),
            ]),
        );
    }
    if let Some((water, speed)) = water_lure {
        ai.walk_to(mob, water, speed);
    } else if distance > (width + own_width + 1.).powi(2) {
        ai.walk_to(mob, position, 1.2);
    } else {
        ai.stop(mob);
    }
    true
}

fn launch_motion(
    current: [f64; 3],
    origin: [f64; 3],
    target: [f64; 3],
    force: f64,
    lift: f64,
) -> [f64; 3] {
    let x = target[0] - origin[0];
    let z = target[2] - origin[2];
    let length = x.hypot(z);
    if length <= f64::EPSILON {
        return [current[0], current[1] + lift, current[2]];
    }
    [
        current[0] * 0.5 + x / length * force,
        current[1] + lift,
        current[2] * 0.5 + z / length * force,
    ]
}

pub(super) fn launch_target(world: World<'_>, mob: Entity<'_>, target: i32, force: f64, lift: f64) {
    let (Ok(entities), Some(origin)) = (entities::require(), mob.view()) else {
        return;
    };
    entities.with_entity(world, target, |other| {
        if let Some(view) = other.view() {
            other.change(&entities::EntityChange {
                mask: entities::SET_MOTION,
                motion: launch_motion(view.motion, origin.position, view.position, force, lift),
                ..Default::default()
            });
        }
    });
}

pub(super) fn charge_hit(distance: f64) -> bool {
    distance < 2.1
}

// EntityElephant becomes mobile at frame 10 and begins charging at frame 20.
pub(super) fn elephant_charge_speed(elapsed: i64) -> f64 {
    if elapsed < 10 {
        0.
    } else if elapsed < 20 {
        1.
    } else {
        f64::from(0.65_f32) / f64::from(0.35_f32)
    }
}

fn elephant_charge(
    world: World<'_>,
    mob: Entity<'_>,
    target: i32,
    position: [f64; 3],
    distance: f64,
    now: i64,
    attacking: bool,
) -> bool {
    let (Ok(ai), Ok(mobs), Ok(lifecycle)) = (
        mob_ai::require(),
        mobs::require(),
        mobs::require_lifecycle(),
    ) else {
        return false;
    };
    let mut state = read_state(mob, ELEPHANT_CHARGE).unwrap_or_default();
    let timestamp = |key: &str| match state.get(key) {
        Some(Value::Long(t)) => *t,
        _ => i64::MIN,
    };
    let start = timestamp("Prepare");
    let cooldown = timestamp("Cooldown");
    if !mobs.passengers(mob).is_empty() || variant(mob, "Tusked") == 0 {
        return false;
    }
    if start != i64::MIN {
        let elapsed = now.saturating_sub(start);
        if elapsed < 0 {
            state.remove("Prepare");
            write_state(mob, ELEPHANT_CHARGE, &state);
            return false;
        }
        ai.look_at(mob, position);
        let speed = elephant_charge_speed(elapsed);
        if speed == 0. {
            ai.stop(mob);
        } else if elapsed >= 20 && charge_hit(distance) {
            state.remove("Prepare");
            state.insert("Cooldown".into(), Value::Long(now.saturating_add(400)));
            if write_state(mob, ELEPHANT_CHARGE, &state) {
                launch_target(world, mob, target, 1., 0.7);
                let damage = lifecycle
                    .attribute_base(mob, "minecraft:attack_damage")
                    .unwrap_or(15.) as f32;
                ai.attack(world, mob, target, 2.4 * damage);
            }
            ai.stop(mob);
        } else {
            ai.walk_to(mob, position, speed);
        }
        return true;
    }
    let reach = mob
        .body()
        .map_or(2.05, |body| (body.max[0] - body.min[0]) * 0.5 + 0.5);
    if !attacking
        && now >= cooldown
        && distance > reach
        && mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, target) & mob_ai::native_target_predicate::LINE_OF_SIGHT
                != 0
        })
    {
        state.insert("Prepare".into(), Value::Long(now));
        if write_state(mob, ELEPHANT_CHARGE, &state) {
            ai.stop(mob);
            return true;
        }
    }
    false
}

fn elephant_attack_window(fling: bool) -> (i64, i64) {
    if fling { (15, 25) } else { (17, 20) }
}

fn elephant_melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(entities), Ok(mobs), Some(now), Some(view)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(ELEPHANT_ATTACK, &[]);
        if mobs.passengers(mob).is_empty()
            && let Some(mut charge) = read_state(mob, ELEPHANT_CHARGE)
        {
            charge.remove("Prepare");
            write_state(mob, ELEPHANT_CHARGE, &charge);
        }
        ai.stop(mob);
        return false;
    }
    if !mobs.passengers(mob).is_empty() {
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some(position) = entities
        .with_entity(world, target, |other| {
            if mobs.health(other).is_none_or(|(h, _)| h <= 0.)
                || owner(mob).is_some_and(|uuid| mobs.uuid(other) == Some(uuid))
            {
                return None;
            }
            Some(other.view()?.position)
        })
        .flatten()
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    let distance = view
        .position
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt();
    ai.look_at(mob, position);
    let mut state = read_state(mob, ELEPHANT_ATTACK).unwrap_or_default();
    let fling = state.get("Fling") == Some(&Value::Byte(1));
    let (strike, duration) = elephant_attack_window(fling);
    let elapsed = match state.get("Start") {
        Some(Value::Long(start)) => now.checked_sub(*start),
        _ => None,
    };
    if elephant_charge(
        world,
        mob,
        target,
        position,
        distance,
        now,
        elapsed.is_some_and(|t| (0..duration).contains(&t)),
    ) {
        return true;
    }
    if let Some(elapsed) = elapsed.filter(|t| (0..duration).contains(t)) {
        if elapsed == strike && state.get("Hit") != Some(&Value::Byte(1)) {
            state.insert("Hit".into(), Value::Byte(1));
            if write_state(mob, ELEPHANT_ATTACK, &state) && distance < 4.5 {
                launch_target(
                    world,
                    mob,
                    target,
                    if fling { 1. } else { 0.3 },
                    if fling { 0.3 } else { 0. },
                );
                let damage = mobs::require_lifecycle()
                    .ok()
                    .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                    .unwrap_or(10.) as f32;
                ai.attack(world, mob, target, damage);
            }
        }
    } else if distance < 4.5
        && mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, target) & mob_ai::native_target_predicate::LINE_OF_SIGHT
                != 0
        })
    {
        ai.stop(mob);
        write_state(
            mob,
            ELEPHANT_ATTACK,
            &HashMap::from([
                ("Start".into(), Value::Long(now)),
                ("Fling".into(), Value::Byte((super::random(2) == 0) as i8)),
            ]),
        );
    } else {
        ai.walk_to(mob, position, 1.);
    }
    true
}
const GORILLA_ATTACK: &str = "alexsmobs:gorilla_attack";
const GORILLA_SIT: &str = "alexsmobs:gorilla_sit";

fn gorilla_sitting(mob: Entity<'_>) -> bool {
    read_state(mob, GORILLA_SIT).is_some_and(|s| s.get("Sitting") == Some(&Value::Byte(1)))
}

fn gorilla_idle_sit_ends(now: i64, until: i64, has_target: bool, eating: bool) -> bool {
    now >= until || (has_target && !eating)
}

fn gorilla_idle_sit_tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(now), Ok(ai)) = (world.game_time(), mob_ai::require()) else {
        return;
    };
    let eating = has_meal(mob);
    let target = ai.target(mob).is_some();
    if let Some(state) = read_state(mob, GORILLA_SIT)
        && state.get("Sitting") == Some(&Value::Byte(1))
    {
        if let Some(Value::Long(until)) = state.get("Until") {
            if gorilla_idle_sit_ends(now, *until, target, eating) {
                clear_gorilla_sit(mob);
            } else {
                ai.stop(mob);
            }
        }
        return;
    }
    if !target
        && !eating
        && !gorilla_attacking(mob, now)
        && !super::pack3_looker::pose(world, mob)
        && super::random(1500) == 0
        && write_state(
            mob,
            GORILLA_SIT,
            &HashMap::from([
                ("Sitting".into(), Value::Byte(1)),
                (
                    "Until".into(),
                    Value::Long(now.saturating_add(301 + super::random(250) as i64)),
                ),
            ]),
        )
    {
        ai.stop(mob);
    }
}

pub(super) fn clear_gorilla_sit(mob: Entity<'_>) {
    if gorilla_sitting(mob) {
        mob.set_data(GORILLA_SIT, &[]);
    }
}

pub(super) fn gorilla_attacking(mob: Entity<'_>, now: i64) -> bool {
    read_state(mob, GORILLA_ATTACK).is_some_and(|s| matches!(s.get("Start"), Some(Value::Long(start)) if (0..20).contains(&now.saturating_sub(*start))))
}

fn kangaroo_command(bytes: &[u8]) -> u8 {
    match bytes {
        [command @ 0..=2] => *command,
        _ => 0,
    }
}

fn kangaroo_mode(mob: Entity<'_>) -> u8 {
    kangaroo_command(&mob.opaque_data(KANGAROO_COMMAND).unwrap_or_default())
}

fn next_kangaroo_command(command: u8) -> u8 {
    (command + 1) % 3
}

fn kangaroo_idle_remaining(mob: Entity<'_>) -> u16 {
    mob.opaque_data(KANGAROO_IDLE_SIT)
        .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
        .map(u16::from_le_bytes)
        .unwrap_or(0)
}

fn next_kangaroo_idle(
    remaining: u16,
    command: u8,
    busy: bool,
    targeted: bool,
    roll: u64,
    duration: u64,
) -> u16 {
    if command != 0 || targeted {
        0
    } else if remaining > 1 {
        remaining - 1
    } else if !busy && roll == 0 {
        501 + duration as u16
    } else {
        0
    }
}

fn kangaroo_sitting(mob: Entity<'_>) -> bool {
    kangaroo_mode(mob) == 2
        || (kangaroo_idle_remaining(mob) != 0
            && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none()))
}

fn kangaroo_timer(mob: Entity<'_>, key: &str) -> u8 {
    mob.opaque_data(key)
        .and_then(|b| b.first().copied())
        .unwrap_or(0)
}

fn kangaroo_grass_tick(world: World<'_>, mob: Entity<'_>, busy: bool, hurt: bool) {
    let frame = kangaroo_timer(mob, KANGAROO_GRASS);
    let (Some(view), Ok(content), Ok(mobs)) = (mob.view(), content::require(), mobs::require())
    else {
        return;
    };
    let below = Pos {
        x: view.position[0].floor() as i32,
        y: view.position[1].floor() as i32 - 1,
        z: view.position[2].floor() as i32,
    };
    let grass = || {
        let mut state = [0];
        world.read(&[below], &mut state)
            && content
                .describe_state(state[0])
                .is_some_and(|s| s.split('[').next() == Some("minecraft:grass_block"))
    };
    if frame == 0 {
        if !busy
            && view.motion.iter().map(|v| v * v).sum::<f64>() <= 0.03
            && (super::random(180) == 0 || hurt && super::random(40) == 0)
            && grass()
        {
            mob.set_opaque_data(KANGAROO_GRASS, &[1]);
        }
    } else {
        if frame == 20
            && hurt
            && grass()
            && let Some(dirt) = content.state("minecraft:dirt")
            && world.write(&[moddedmc_api::abi::BlockUpdate {
                position: below,
                state: dirt,
                flags: moddedmc_api::abi::UPDATE_CLIENTS,
            }]) == 1
        {
            mobs.heal(mob, 6.);
        }
        mob.set_opaque_data(KANGAROO_GRASS, &[if frame >= 30 { 0 } else { frame + 1 }]);
    }
}

fn kangaroo_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(mobs), Some(now)) = (mob_ai::require(), mobs::require(), world.game_time())
    else {
        return;
    };
    let old = kangaroo_idle_remaining(mob);
    let remaining = if old != 0 && mob.age() == Some(1) {
        76
    } else {
        old
    };
    let attacking = read_state(mob, KANGAROO_ATTACK).is_some_and(|s| {
        matches!(s.get("Start"), Some(Value::Long(start)) if (0..15).contains(&now.saturating_sub(*start)))
    });
    let stand = kangaroo_timer(mob, KANGAROO_STAND);
    let grazing = kangaroo_timer(mob, KANGAROO_GRASS) != 0;
    let next = next_kangaroo_idle(
        remaining,
        kangaroo_mode(mob),
        attacking || grazing || stand > 1,
        ai.target(mob).is_some(),
        super::random(1500),
        super::random(350),
    );
    if next != old {
        mob.set_opaque_data(KANGAROO_IDLE_SIT, &next.to_le_bytes());
    }
    if next != 0 {
        ai.stop(mob);
    }
    let standing = if stand > 1 {
        stand - 1
    } else if !attacking && !grazing && !kangaroo_sitting(mob) && super::random(1500) == 0 {
        76 + super::random(50) as u8
    } else {
        0
    };
    if standing != stand {
        mob.set_opaque_data(KANGAROO_STAND, &[standing]);
    }
    let hurt = mobs.health(mob).is_some_and(|(hp, max)| hp < max);
    kangaroo_grass_tick(
        world,
        mob,
        attacking || kangaroo_sitting(mob) || standing != 0,
        hurt,
    );
    if kangaroo_timer(mob, KANGAROO_GRASS) != 0 {
        ai.stop(mob);
    }
    let cooldown = mob
        .opaque_data(KANGAROO_EAT_COOLDOWN)
        .and_then(|b| b.first().copied())
        .unwrap_or(0);
    if cooldown > 1 {
        mob.set_opaque_data(KANGAROO_EAT_COOLDOWN, &[cooldown - 1]);
    } else if owner(mob).is_some() && hurt {
        mob.set_opaque_data(KANGAROO_EAT_COOLDOWN, &[20 + super::random(40) as u8]);
        if let Some(nutrition) = super::pack3_pouch::eat_food(mob) {
            mobs.heal(mob, nutrition as f32 * 2.);
            kangaroo_eat_sound(world, mob, "minecraft:entity.generic.eat");
        }
    } else if cooldown == 1 {
        mob.set_opaque_data(KANGAROO_EAT_COOLDOWN, &[]);
    }
}

pub(super) fn kangaroo_food(bytes: &[u8]) -> Option<i32> {
    let id = stack_id(bytes)?;
    let name = id.strip_prefix("minecraft:").unwrap_or("");
    // shortcut: modern food components no longer expose Java 1.20's isMeat flag.
    // Use the released vanilla meat IDs and conventional meat/fish tags for modded foods.
    if matches!(
        name,
        "beef"
            | "cooked_beef"
            | "porkchop"
            | "cooked_porkchop"
            | "chicken"
            | "cooked_chicken"
            | "mutton"
            | "cooked_mutton"
            | "rabbit"
            | "cooked_rabbit"
            | "rotten_flesh"
    ) || matches!(
        id.as_str(),
        "alexsmobs:kangaroo_meat"
            | "alexsmobs:cooked_kangaroo_meat"
            | "alexsmobs:kangaroo_burger"
            | "alexsmobs:moose_ribs"
            | "alexsmobs:cooked_moose_ribs"
    ) || tags::require().is_ok_and(|tags| tags.contains("item", "c:foods/meat", &id))
    {
        return None;
    }
    Some(stacks::require_inspection().ok()?.food(bytes)?.nutrition)
}

fn kangaroo_eat_sound(world: World<'_>, mob: Entity<'_>, sound: &str) {
    if let (Ok(fx), Some(view)) = (moddedmc_api::effects::require(), mob.view()) {
        let baby = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.age(mob))
            .is_some_and(|age| age < 0);
        let pitch = if baby { 1.5 } else { 1.0 }
            + (super::random(1000) as f32 - super::random(1000) as f32) * 0.0002;
        fx.emit_game_event(world, "minecraft:eat", view.position, Some(mob.id()));
        fx.play_sound(
            world,
            view.position,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.,
            pitch,
        );
    }
}

pub(super) fn ordered_sit(mob: Entity<'_>) -> bool {
    match mobs::require().ok().and_then(|m| m.kind(mob)) {
        Some(GORILLA) => gorilla_sitting(mob),
        Some(CAPUCHIN) => super::pack3_capuchin::sitting(mob),
        Some(KANGAROO) => kangaroo_sitting(mob),
        _ => false,
    }
}

pub(super) fn lifecycle_travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    match mobs::require().ok()?.kind(mob)? {
        GORILLA if gorilla_sitting(mob) => Some([0.; 3]),
        CAPUCHIN if super::pack3_capuchin::sitting(mob) => Some([0.; 3]),
        KANGAROO if kangaroo_sitting(mob) || kangaroo_timer(mob, KANGAROO_GRASS) != 0 => {
            Some([0.; 3])
        }
        _ => None,
    }
}

fn gorilla_hit_tick(elapsed: i64) -> bool {
    elapsed == 10
}

fn attack_lunge(motion: [f64; 3], yaw: f32, strength: f64) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    [
        motion[0] - yaw.sin() * strength,
        motion[1],
        motion[2] + yaw.cos() * strength,
    ]
}

fn gorilla_lunge(motion: [f64; 3], yaw: f32) -> [f64; 3] {
    attack_lunge(motion, yaw, 0.02)
}

pub(super) fn capuchin_lunge(motion: [f64; 3], yaw: f32) -> [f64; 3] {
    attack_lunge(motion, yaw, 0.3)
}

pub(super) fn gorilla_knockback(
    motion: [f64; 3],
    origin: [f64; 3],
    target: [f64; 3],
    resistance: f64,
    grounded: bool,
) -> [f64; 3] {
    let x = target[0] - origin[0];
    let z = target[2] - origin[2];
    if x.hypot(z) <= f64::EPSILON {
        return motion;
    }
    // The release supplies target minus attacker to vanilla knockback, which subtracts it.
    let yaw = x.atan2(-z).to_degrees() as f32;
    kangaroo_knockback(motion, yaw, 1., resistance, grounded)
}

fn gorilla_melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(entities), Ok(mobs), Some(now), Some(view)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        mob.set_data(GORILLA_ATTACK, &[]);
        return false;
    }
    if gorilla_sitting(mob) {
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some((uuid, position)) = entities
        .with_entity(world, target, |other| {
            if mobs.health(other).is_none_or(|(health, _)| health <= 0.) {
                return None;
            }
            Some((mobs.uuid(other)?, other.view()?.position))
        })
        .flatten()
    else {
        return false;
    };
    if owner(mob).is_some_and(|id| id == uuid) {
        return false;
    }
    let distance = view
        .position
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>();
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::TICK => {
            ai.look_at(mob, position);
            let state = read_state(mob, GORILLA_ATTACK).unwrap_or_default();
            let started = match state.get("Start") {
                Some(Value::Long(t)) if read_uuid(&state, "Target") == Some(uuid) => Some(*t),
                _ => None,
            };
            if let Some(start) = started.filter(|t| (0..20).contains(&now.saturating_sub(*t))) {
                if gorilla_hit_tick(now.saturating_sub(start))
                    && state.get("Hit") != Some(&Value::Byte(1))
                {
                    let mut hit = state;
                    hit.insert("Hit".into(), Value::Byte(1));
                    if !write_state(mob, GORILLA_ATTACK, &hit) {
                        return false;
                    }
                    mob.change(&entities::EntityChange {
                        mask: entities::SET_MOTION,
                        motion: gorilla_lunge(view.motion, view.yaw),
                        ..Default::default()
                    });
                    entities.with_entity(world, target, |other| {
                        if mobs.uuid(other) != Some(uuid) {
                            return;
                        }
                        if let Some(v) = other.view() {
                            let resistance = other
                                .attribute_value("minecraft:knockback_resistance")
                                .unwrap_or(0.);
                            other.change(&entities::EntityChange {
                                mask: entities::SET_MOTION,
                                motion: gorilla_knockback(
                                    v.motion,
                                    view.position,
                                    v.position,
                                    resistance,
                                    v.on_ground,
                                ),
                                ..Default::default()
                            });
                        }
                    });
                    let damage = mobs::require_lifecycle()
                        .ok()
                        .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                        .unwrap_or(7.) as f32;
                    ai.attack(world, mob, target, damage);
                }
            } else if distance <= 2.5_f64.powi(2)
                && !super::pack3_looker::pose(world, mob)
                && mob_ai::require_goal_control().is_ok_and(|goals| {
                    goals.target_predicates(mob, target)
                        & mob_ai::native_target_predicate::LINE_OF_SIGHT
                        != 0
                })
            {
                ai.stop(mob);
                write_state(
                    mob,
                    GORILLA_ATTACK,
                    &HashMap::from([
                        ("Start".into(), Value::Long(now)),
                        ("Target".into(), uuid_value(uuid)),
                    ]),
                );
            } else {
                ai.walk_to(mob, position, 1.2);
            }
            true
        }
        _ => true,
    }
}

#[derive(Default)]
struct Taming {
    owner: Option<[u8; 16]>,
    feedings: u8,
}

impl Taming {
    fn load(mob: Entity<'_>) -> Self {
        let Some(data) = mob
            .data(TAME_STATE)
            .and_then(|data| fastnbt::from_bytes::<HashMap<String, Value>>(&data).ok())
        else {
            return Self::default();
        };
        let owner = match data.get("Owner") {
            Some(Value::ByteArray(uuid)) => uuid
                .iter()
                .map(|&b| b as u8)
                .collect::<Vec<_>>()
                .try_into()
                .ok(),
            _ => None,
        };
        let feedings = match data.get("Feedings") {
            Some(Value::Int(count)) => u8::try_from(*count).unwrap_or_default(),
            _ => 0,
        };
        Self { owner, feedings }
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        let mut data = HashMap::from([("Feedings", Value::Int(i32::from(self.feedings)))]);
        if let Some(uuid) = self.owner {
            data.insert(
                "Owner",
                Value::ByteArray(fastnbt::ByteArray::new(uuid.map(|b| b as i8).to_vec())),
            );
        }
        if !fastnbt::to_bytes(&data).is_ok_and(|bytes| mob.set_data(TAME_STATE, &bytes)) {
            return false;
        }
        if let (Some(owner), Ok(mobs)) = (self.owner, mobs::require()) {
            mobs.update_native_pet(mob, owner, ordered_sit(mob));
        }
        true
    }
}

fn kangaroo_tame(feedings: u8, coin: bool) -> bool {
    feedings > 15 || (feedings > 10 && coin)
}

pub fn owner(mob: Entity<'_>) -> Option<[u8; 16]> {
    Taming::load(mob).owner
}

// EntityGorilla.hurt adjusts the incoming amount before armor and other
// mitigation. The Java check is against the causing entity, not the direct
// projectile; a player's arrows therefore keep their original damage.
pub fn gorilla_hurt(world: World<'_>, mob: Entity<'_>, amount: f32) {
    mob.set_data(GORILLA_SIT, &[]);
    if owner(mob).is_none() {
        return;
    }
    let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    let Some((causing, _)) = ai.damage_source() else {
        return;
    };
    if causing < 0 {
        return;
    }
    let reduce = entities
        .with_entity(world, causing, |source| {
            !matches!(
                source.registry_id(),
                "minecraft:player"
                    | "minecraft:arrow"
                    | "minecraft:spectral_arrow"
                    | "minecraft:trident"
            )
        })
        .unwrap_or(false);
    if reduce {
        mob.set_incoming_damage((amount + 1.0) / 2.0);
    }
}

fn food_tag(kind: &str) -> Option<&'static str> {
    match kind {
        ELEPHANT => Some("alexsmobs:elephant_foodstuffs"),
        GORILLA => Some("alexsmobs:gorilla_foodstuffs"),
        _ => None,
    }
}

fn tame_tag(kind: &str) -> Option<&'static str> {
    match kind {
        ELEPHANT => Some("alexsmobs:elephant_tameables"),
        GORILLA => Some("alexsmobs:gorilla_tameables"),
        CAPUCHIN => Some("alexsmobs:capuchin_monkey_tameables"),
        _ => None,
    }
}

fn dropped_food(kind: &str, item: &str, contains: impl Fn(&str, &str) -> bool) -> bool {
    if kind == CAPUCHIN {
        [
            "alexsmobs:capuchin_monkey_foodstuffs",
            "alexsmobs:capuchin_monkey_breedables",
            "alexsmobs:capuchin_monkey_tameables",
        ]
        .iter()
        .any(|tag| contains(tag, item))
    } else {
        food_tag(kind).is_some_and(|tag| contains(tag, item))
    }
}

fn stack_id(bytes: &[u8]) -> Option<String> {
    let mut stack: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    match stack.remove("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub(super) fn read_state(mob: Entity<'_>, key: &str) -> Option<super::MobNbt> {
    fastnbt::from_bytes(&mob.data(key)?).ok()
}

pub(super) fn write_state(mob: Entity<'_>, key: &str, state: &super::MobNbt) -> bool {
    fastnbt::to_bytes(state).is_ok_and(|bytes| mob.set_data(key, &bytes))
}

fn variant(mob: Entity<'_>, key: &str) -> i32 {
    match read_state(mob, VARIANT_STATE).and_then(|data| data.get(key).cloned()) {
        Some(Value::Int(value)) => value,
        Some(Value::Byte(value)) => i32::from(value),
        _ => 0,
    }
}

pub(super) fn tusked(mob: Entity<'_>) -> bool {
    variant(mob, "Tusked") != 0
}

pub(super) fn caravan_blocked(mob: Entity<'_>) -> bool {
    meal(mob).is_some() || mob.controlling_passenger().is_some()
}

pub(super) fn silverback(mob: Entity<'_>) -> bool {
    variant(mob, "Silverback") != 0
}

fn set_variant(mob: Entity<'_>, key: &str, value: Value) {
    let mut state = read_state(mob, VARIANT_STATE).unwrap_or_default();
    state.insert(key.into(), value);
    write_state(mob, VARIANT_STATE, &state);
}

fn set_tusked(mob: Entity<'_>, tusked: bool) {
    set_variant(mob, "Tusked", Value::Byte(i8::from(tusked)));
    if let Ok(health) = mobs::require_health() {
        health.set_attribute(mob, "minecraft:max_health", if tusked { 110. } else { 85. });
        health.set_attribute(
            mob,
            "minecraft:attack_damage",
            if tusked { 15. } else { 10. },
        );
        if tusked {
            health.set(mob, 110.0);
        }
    }
}

fn nearby_tusked(world: World<'_>, parent: Entity<'_>) -> bool {
    if variant(parent, "Tusked") != 0 {
        return true;
    }
    let (Ok(entities), Ok(mobs), Some(view)) =
        (entities::require(), mobs::require(), parent.view())
    else {
        return false;
    };
    let [x, y, z] = view.position;
    entities
        .entities_in(
            world,
            [x - 15.0, y - 7.5, z - 15.0],
            [x + 15.0, y + 7.5, z + 15.0],
            parent.id(),
        )
        .into_iter()
        .any(|id| {
            entities
                .with_entity(world, id, |other| {
                    mobs.kind(other) == Some(ELEPHANT) && variant(other, "Tusked") != 0
                })
                .unwrap_or(false)
        })
}

fn emu_variant(rare_roll: u64, ordinary_roll: u64) -> i32 {
    if rare_roll == 0 {
        2
    } else if ordinary_roll == 0 {
        1
    } else {
        0
    }
}

pub(super) fn set_emu_egg_variant(baby: Entity<'_>) {
    // EntityEmuEgg.java:62–67; rare variant takes precedence.
    set_variant(
        baby,
        "Variant",
        Value::Int(emu_variant(super::random(50), super::random(3))),
    );
}

fn bred(world: World<'_>, parent: Entity<'_>, _mate: Entity<'_>, baby: Entity<'_>) {
    let Ok(mobs) = mobs::require() else {
        return;
    };
    match mobs.kind(baby) {
        Some(ELEPHANT) => set_tusked(baby, !nearby_tusked(world, parent) || super::random(2) == 0),
        Some(EMU | CAPUCHIN) => {
            set_variant(baby, "Variant", Value::Int(variant(parent, "Variant")))
        }
        Some(GORILLA) => set_variant(baby, "Silverback", Value::Byte(0)),
        _ => {}
    }
}

fn spawned(_world: World<'_>, mob: Entity<'_>, _reason: u8, group: u64, claimed: bool) -> bool {
    let Ok(mobs) = mobs::require() else {
        return false;
    };
    match mobs.kind(mob) {
        Some(ELEPHANT) => set_tusked(mob, !claimed && super::random(2) == 0),
        Some(GORILLA) => {
            let silverback = !claimed && super::random(2) == 0;
            set_variant(mob, "Silverback", Value::Byte(i8::from(silverback)));
        }
        Some(EMU) => set_variant(
            mob,
            "Variant",
            Value::Int(emu_variant(super::random(200), super::random(3))),
        ),
        Some(CAPUCHIN) => {
            // A group has one shared variant. Hash its unique native group ID
            // with a process seed so the result does not depend on spawn order.
            static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
            let mut v = group ^ *SEED.get_or_init(|| super::random(u64::MAX));
            v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
            set_variant(mob, "Variant", Value::Int(((v ^ (v >> 31)) & 3) as i32));
        }
        _ => return false,
    }
    true
}

// Natural and bred entities already have explicit saved state. Spawn eggs,
// commands and older saves without that state receive a standalone roll once.
pub(super) fn lifecycle_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(lifecycle)) = (mobs::require(), mobs::require_lifecycle()) else {
        return;
    };
    let Some(kind) = mobs.kind(mob) else { return };
    if kind != KANGAROO && read_state(mob, VARIANT_STATE).is_none() {
        match kind {
            ELEPHANT => set_tusked(mob, super::random(2) == 0),
            GORILLA => set_variant(
                mob,
                "Silverback",
                Value::Byte((super::random(2) == 0) as i8),
            ),
            EMU => set_variant(
                mob,
                "Variant",
                Value::Int(emu_variant(super::random(200), super::random(3))),
            ),
            CAPUCHIN => set_variant(mob, "Variant", Value::Int(super::random(4) as i32)),
            _ => return,
        }
    }
    let baby = lifecycle.age(mob).is_some_and(|age| age < 0);
    if let Some(owner) = owner(mob) {
        mobs.update_native_pet(mob, owner, ordered_sit(mob));
    }
    if matches!(kind, ELEPHANT | GORILLA) {
        let large = !baby
            && if kind == ELEPHANT {
                tusked(mob)
            } else {
                silverback(mob)
            };
        let dimension_mode = u8::from(large);
        if mob.age() == Some(1)
            || mob.opaque_data("alexsmobs:pack3_geometry").as_deref() != Some(&[dimension_mode])
        {
            let dimensions = match (kind, large) {
                (ELEPHANT, true) => [3.7, 3.75, 3.75 * 0.85],
                (ELEPHANT, false) => [3.1, 3.5, 3.5 * 0.85],
                (GORILLA, true) => [1.35, 1.95, 1.95 * 0.85],
                _ => [1.15, 1.35, 1.35 * 0.85],
            };
            if mob.set_mob_dimensions(dimensions) {
                mob.set_opaque_data("alexsmobs:pack3_geometry", &[dimension_mode]);
            }
        }
    }
    if kind == ELEPHANT {
        super::pack3_elephant::tick(world, mob);
    }
    if matches!(kind, GORILLA | KANGAROO) {
        parent_ride_tick(world, mob, kind, baby);
    }
    if kind == EMU {
        super::pack3_emu::tick(world, mob);
    }
    if kind == KANGAROO {
        kangaroo_tick(world, mob);
    }
    if kind == CAPUCHIN {
        super::pack3_capuchin::ride_tick(world, mob);
        super::pack3_capuchin::idle_sit_tick(world, mob);
    }
    if kind == GORILLA {
        gorilla_idle_sit_tick(world, mob);
        super::pack3_looker::tick(world, mob);
    }
    if matches!(kind, GORILLA | ELEPHANT | KANGAROO | CAPUCHIN)
        && mob.age() == Some(1)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as native;
        for goal in [
            native::MELEE_ATTACK,
            native::LEAP_AT_TARGET,
            native::ACTIVE_TARGET,
        ] {
            goals.remove(mob, goal, None);
        }
        goals.remove(mob, native::REVENGE, None);
        if kind == KANGAROO {
            goals.remove(mob, native::ESCAPE_DANGER, None);
        }
        goals.add(
            mob,
            native::REVENGE,
            if kind == CAPUCHIN {
                4
            } else if kind == KANGAROO {
                3
            } else {
                1
            },
            1.,
            "",
        );
    }
    if kind == GORILLA && !baby {
        let silverback = variant(mob, "Silverback") != 0;
        let applied = variant(mob, "SilverbackAttributes") != 0;
        if silverback != applied
            && let Ok(health) = mobs::require_health()
        {
            health.set_attribute(
                mob,
                "minecraft:max_health",
                if silverback { 50. } else { 30. },
            );
            health.set_attribute(
                mob,
                "minecraft:attack_damage",
                if silverback { 10. } else { 8. },
            );
            mobs.heal(mob, if silverback { 50. } else { 30. });
            set_variant(mob, "SilverbackAttributes", Value::Byte(silverback as i8));
        }
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let name = match kind {
            ELEPHANT if variant(mob, "Tusked") != 0 => "tusked",
            GORILLA if variant(mob, "Silverback") != 0 && !baby => "silverback",
            EMU | CAPUCHIN => match variant(mob, "Variant") {
                1 => "1",
                2 => "2",
                3 => "3",
                _ => "0",
            },
            _ => "",
        };
        let pose = if kind == CAPUCHIN {
            let combat = super::pack3_capuchin_combat::pose(world, mob);
            if !combat.is_empty() { combat } else if super::pack3_capuchin::head_tilt(world, mob) { "head_tilt" } else if mob.vehicle().is_some() { "ride" } else if super::pack3_capuchin::sitting(mob) { "sit" } else { "" }
        } else if ordered_sit(mob) {
            "sit"
        } else if kind == KANGAROO && kangaroo_timer(mob, KANGAROO_GRASS) != 0 {
            "eat"
        } else if kind == KANGAROO && kangaroo_timer(mob, KANGAROO_STAND) != 0 {
            "stand"
        } else if kind == GORILLA && read_state(mob, GORILLA_ATTACK).is_some_and(|s| {
            matches!(s.get("Start"), Some(Value::Long(start)) if world.game_time().is_some_and(|now| (0..20).contains(&now.saturating_sub(*start))))
        }) {
            "attack"
        } else if kind == GORILLA && super::pack3_looker::pose(world, mob) {
            "pound_chest"
        } else if kind == ELEPHANT && read_state(mob, ELEPHANT_CHARGE).is_some_and(|s| matches!(s.get("Prepare"), Some(Value::Long(_)))) {
            "charge"
        } else if kind == ELEPHANT {
            read_state(mob, ELEPHANT_ATTACK).and_then(|s| {
                let fling = s.get("Fling") == Some(&Value::Byte(1));
                match s.get("Start") {
                    Some(Value::Long(start)) if world.game_time().is_some_and(|now| (0..elephant_attack_window(fling).1).contains(&now.saturating_sub(*start))) => Some(if fling { "fling" } else { "stomp" }),
                    _ => None,
                }
            }).unwrap_or("")
        } else if kind == EMU {
            super::pack3_emu::pose(world, mob)
        } else {
            ""
        };
        presentation.set(world, mob, pose, name);
    }
}

fn uuid_value(uuid: [u8; 16]) -> Value {
    Value::ByteArray(fastnbt::ByteArray::new(uuid.map(|b| b as i8).to_vec()))
}

fn read_uuid(state: &super::MobNbt, key: &str) -> Option<[u8; 16]> {
    let Value::ByteArray(bytes) = state.get(key)? else {
        return None;
    };
    let bytes: [i8; 16] = bytes[..].try_into().ok()?;
    Some(bytes.map(|b| b as u8))
}

fn meal(mob: Entity<'_>) -> Option<super::MobNbt> {
    read_state(mob, MEAL_STATE).filter(|state| state.contains_key("Food"))
}

pub(super) fn has_meal(mob: Entity<'_>) -> bool {
    meal(mob).is_some()
}

fn eat_delay(kind: &str) -> i64 {
    if kind == ELEPHANT { 17 } else { 101 }
}

fn begin_meal(
    mob: Entity<'_>,
    kind: &str,
    item: String,
    thrower: Option<[u8; 16]>,
    now: i64,
) -> bool {
    if meal(mob).is_some() {
        return false;
    }
    let mut state = HashMap::from([
        ("Food".into(), Value::String(item)),
        ("Ready".into(), Value::Long(now + eat_delay(kind))),
    ]);
    if let Some(uuid) = thrower {
        state.insert("Thrower".into(), uuid_value(uuid));
    }
    write_state(mob, MEAL_STATE, &state)
}

fn elephant_tameable(tusked: bool, baby: bool) -> bool {
    !tusked || baby
}

fn eat(world: World<'_>, mob: Entity<'_>, kind: &str, state: super::MobNbt) {
    let (Ok(mobs), Ok(tags), Some(Value::String(item))) =
        (mobs::require(), tags::require(), state.get("Food"))
    else {
        return;
    };
    if !write_state(mob, MEAL_STATE, &HashMap::new()) {
        return;
    }
    let mut taming = Taming::load(mob);
    let tusked = variant(mob, "Tusked") != 0;
    let eligible =
        kind == GORILLA || elephant_tameable(tusked, mobs.age(mob).is_some_and(|age| age < 0));
    if taming.owner.is_none()
        && eligible
        && tame_tag(kind).is_some_and(|tag| tags.contains("item", tag, item))
        && let Some(thrower) = read_uuid(&state, "Thrower")
    {
        let success = if kind == ELEPHANT {
            super::random(3) == 0
        } else {
            super::random(10) < 3
        };
        if success {
            taming.owner = Some(thrower);
            if taming.save(mob) {
                mobs.make_persistent(mob);
                if kind == ELEPHANT
                    && let Ok(entities) = entities::require()
                {
                    for passenger in mobs.passengers(mob) {
                        entities.with_entity(world, passenger, |rider| rider.stop_riding());
                    }
                    if let Some(id) = mobs.by_uuid(world, &thrower) {
                        entities.with_entity(world, id, |player| {
                            mobs.fire_criterion_trigger(
                                player,
                                super::pack3_pouch::TAME_ELEPHANT,
                                if tusked { r#"{"tusked":true}"# } else { "{}" },
                            );
                        });
                    }
                } else if kind == GORILLA {
                    super::advancements::award_owner(
                        world,
                        thrower,
                        "alexsmobs:alexsmobs/tame_gorilla",
                    );
                }
                mobs.tame_effect(world, mob, true);
            }
        } else {
            mobs.tame_effect(world, mob, false);
        }
    }
    mobs.heal(mob, if kind == ELEPHANT { 10. } else { 4. });
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn parent_distance(distance_squared: f64, starting: bool) -> bool {
    distance_squared >= 2. && (starting || distance_squared <= 256.)
}

fn parent_seat(kind: &str, height: f64, silverback: bool) -> f64 {
    if kind == KANGAROO {
        height * 0.35_f32 as f64
    } else {
        height
            * 0.65_f32 as f64
            * if silverback {
                1.3_f32 as f64 * 0.75
            } else {
                1.
            }
    }
}

fn ride_parent(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(lifecycle), Some(body), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mobs::require_lifecycle(),
        mob.body(),
        mob.view(),
    ) else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_data(PARENT_TARGET, &[]);
        ai.stop(mob);
        return false;
    }
    if lifecycle.age(mob).is_none_or(|age| age >= 0) || mob.vehicle().is_some() || ordered_sit(mob)
    {
        return false;
    }
    let valid_parent = |parent: Entity<'_>| {
        mobs.kind(parent) == Some(kind)
            && lifecycle.age(parent).is_some_and(|age| age >= 0)
            && parent.flags() & entities::ENTITY_ALIVE != 0
            && mobs.passengers(parent).is_empty()
    };
    if phase == goal_phase::CAN_START {
        let nearest = entities
            .entities_in(
                world,
                [body.min[0] - 8., body.min[1] - 4., body.min[2] - 8.],
                [body.max[0] + 8., body.max[1] + 4., body.max[2] + 8.],
                mob.id(),
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |parent| {
                        if !valid_parent(parent) {
                            return None;
                        }
                        Some((
                            id,
                            mobs.uuid(parent)?,
                            distance_squared(view.position, parent.view()?.position),
                        ))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        return nearest.is_some_and(|(id, uuid, distance)| {
            parent_distance(distance, true)
                && write_state(
                    mob,
                    PARENT_TARGET,
                    &HashMap::from([
                        ("Id".into(), Value::Int(id)),
                        ("Uuid".into(), uuid_value(uuid)),
                    ]),
                )
        });
    }
    let Some(state) = read_state(mob, PARENT_TARGET) else {
        return false;
    };
    let (Some(Value::Int(id)), Some(uuid)) = (state.get("Id"), read_uuid(&state, "Uuid")) else {
        return false;
    };
    entities
        .with_entity(world, *id, |parent| {
            if mobs.uuid(parent) != Some(uuid) || !valid_parent(parent) {
                return false;
            }
            let Some(parent_view) = parent.view() else {
                return false;
            };
            let distance = distance_squared(view.position, parent_view.position);
            if phase == goal_phase::CONTINUE {
                return parent_distance(distance, false);
            }
            if phase == goal_phase::START || phase == goal_phase::TICK {
                if distance < 4. {
                    if let Some(parent_body) = parent.body() {
                        let height = parent_body.max[1] - parent_body.min[1];
                        mobs.set_seat_offset(
                            parent,
                            0,
                            [
                                0.,
                                parent_seat(kind, height, variant(parent, "Silverback") != 0),
                                0.,
                            ],
                        );
                        if mob.start_riding(parent.id(), false) {
                            ai.stop(mob);
                            mob.set_data(PARENT_TARGET, &[]);
                            return false;
                        }
                    }
                } else if phase == goal_phase::START
                    || world.game_time().is_some_and(|now| now % 10 == 0)
                {
                    ai.walk_to(mob, parent_view.position, 1.25);
                }
            }
            true
        })
        .unwrap_or(false)
}

fn parent_ride_tick(world: World<'_>, mob: Entity<'_>, kind: &str, baby: bool) {
    let (Some(vehicle), Ok(mobs), Ok(entities)) =
        (mob.vehicle(), mobs::require(), entities::require())
    else {
        return;
    };
    entities.with_entity(world, vehicle, |parent| {
        if mobs.kind(parent) != Some(kind) {
            return;
        }
        if !baby {
            mob.stop_riding();
        } else if let Some(view) = parent.view() {
            mob.change(&entities::EntityChange {
                mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                yaw: view.body_yaw,
                body_yaw: view.body_yaw,
                head_yaw: view.body_yaw,
                ..Default::default()
            });
        }
    });
}

fn capuchin_eats(world: World<'_>, mob: Entity<'_>, item: &str, thrower: Option<[u8; 16]>) {
    let (Ok(mobs), Ok(tags), Ok(stacks)) = (mobs::require(), tags::require(), stacks::require())
    else {
        return;
    };
    mobs.heal(mob, 5.);
    super::pack3_capuchin::eat_sound(world, mob);
    if tags.contains("item", "alexsmobs:bananas", item)
        && super::random(4) == 0
        && let Some(view) = mob.view()
    {
        let peel = super::MobNbt::from([
            ("id".into(), Value::String(super::pack3_peel::ID.into())),
            ("count".into(), Value::Int(1)),
        ]);
        if let Ok(bytes) = fastnbt::to_bytes(&peel) {
            stacks.spawn(world, view.position, [0.; 3], &bytes);
        }
    }
    let mut taming = Taming::load(mob);
    if taming.owner.is_none()
        && tame_tag(CAPUCHIN).is_some_and(|tag| tags.contains("item", tag, item))
        && let Some(thrower) = thrower
    {
        if super::random(5) == 0 {
            taming.owner = Some(thrower);
            if taming.save(mob) {
                mobs.make_persistent(mob);
                super::advancements::award_owner(
                    world,
                    thrower,
                    "alexsmobs:alexsmobs/tame_capuchin",
                );
                mobs.tame_effect(world, mob, true);
            }
        } else {
            mobs.tame_effect(world, mob, false);
        }
    }
}

fn find_food(world: World<'_>, mob: Entity<'_>, kind: &str) -> Option<super::MobNbt> {
    let (entities, mobs, stacks, tags) = (
        entities::require().ok()?,
        mobs::require().ok()?,
        stacks::require().ok()?,
        tags::require().ok()?,
    );
    let origin = mob.view()?.position;
    let (id, uuid, _) = entities
        .entities_in(
            world,
            origin.map(|v| v - 8.5),
            origin.map(|v| v + 9.5),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| {
                    let item = stack_id(&stacks.entity_stack(entity)?)?;
                    if !dropped_food(kind, &item, |tag, item| tags.contains("item", tag, item)) {
                        return None;
                    }
                    Some((
                        id,
                        mobs.uuid(entity)?,
                        distance_squared(origin, entity.view()?.position),
                    ))
                })
                .flatten()
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))?;
    Some(HashMap::from([
        ("Id".into(), Value::Int(id)),
        ("Uuid".into(), uuid_value(uuid)),
    ]))
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == KANGAROO_FOLLOW {
        return super::pack3_capuchin::follow_owner(
            phase,
            world,
            mob,
            kangaroo_mode(mob) == 1,
            25.,
            1.2,
        );
    }
    if key == RIDE_PARENT {
        return ride_parent(phase, world, mob);
    }
    if key == KANGAROO_MELEE {
        return kangaroo_melee(phase, world, mob);
    }
    if key == GORILLA_MELEE {
        return gorilla_melee(phase, world, mob);
    }
    if key == ELEPHANT_MELEE {
        return elephant_melee(phase, world, mob);
    }
    let (Ok(mobs), Ok(ai), Ok(entities), Ok(stacks), Ok(tags), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        stacks::require(),
        tags::require(),
        world.game_time(),
    ) else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    if key == EAT {
        let Some(state) = meal(mob) else { return false };
        if phase == goal_phase::TICK
            && matches!(state.get("Ready"), Some(Value::Long(ready)) if now >= *ready)
        {
            eat(world, mob, kind, state);
        }
        return true;
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        write_state(mob, FOOD_TARGET, &HashMap::new());
        return false;
    }
    if meal(mob).is_some()
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || (kind == CAPUCHIN && super::pack3_capuchin::sitting(mob))
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        return (now % 10 == 0 || super::random(10) == 0)
            && find_food(world, mob, kind)
                .is_some_and(|target| write_state(mob, FOOD_TARGET, &target));
    }
    let Some(state) = read_state(mob, FOOD_TARGET) else {
        return false;
    };
    let (Some(Value::Int(id)), Some(uuid), Some(view)) =
        (state.get("Id"), read_uuid(&state, "Uuid"), mob.view())
    else {
        return false;
    };
    entities
        .with_entity(world, *id, |entity| {
            if mobs.uuid(entity) != Some(uuid) {
                return false;
            }
            let (Some(bytes), Some(target)) = (stacks.entity_stack(entity), entity.view()) else {
                return false;
            };
            let Some(item) = stack_id(&bytes) else {
                return false;
            };
            if !dropped_food(kind, &item, |tag, item| tags.contains("item", tag, item)) {
                return false;
            }
            if phase == goal_phase::TICK || phase == goal_phase::START {
                let reach_squared = if kind == ELEPHANT {
                    // The original elephant's pickup range is its width plus three blocks.
                    mob.body()
                        .map_or(2., |body| (body.max[0] - body.min[0] + 3.).powi(2))
                } else {
                    2.
                };
                if distance_squared(view.position, target.position) < reach_squared {
                    let thrower = stacks.thrower(entity);
                    if let Some(single) = stacks.take_one(entity, &bytes) {
                        if kind == CAPUCHIN {
                            capuchin_eats(world, mob, &item, thrower);
                            write_state(mob, FOOD_TARGET, &HashMap::new());
                        } else if !begin_meal(mob, kind, item, thrower, now) {
                            stacks.spawn(world, target.position, [0.; 3], &single);
                        }
                        ai.stop(mob);
                    }
                } else {
                    ai.walk_to(mob, target.position, 1.);
                }
            }
            true
        })
        .unwrap_or(false)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_compostability()?;
    moddedmc_api::wandering_trades::require()?;
    super::pack3_peel::require()?;
    super::pack3_pouch::require()?;
    content::require()?.require_extension(content::WorldExtension::Survival)?;
    content::require()?.require_extension(content::WorldExtension::DescribeState)?;
    content::require()?.require_extension(content::WorldExtension::BlockSolid)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::MobUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    entities::require()?.require_extension(EntitiesExtension::IncomingDamage)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    entities::require()?.require_extension(EntitiesExtension::NativeMotion)?;
    entities::require()?.require_extension(EntitiesExtension::Projectiles)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    stacks::require()?.require_pickup()?;
    stacks::require()?.require_damage()?;
    stacks::require_inspection()?;
    mobs::require()?.require_extension(mobs::MobsExtension::AgeAndBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::EggLaying)?;
    mobs::require()?.require_extension(mobs::MobsExtension::SuccessfulSpawns)?;
    mobs::require()?.require_extension(mobs::MobsExtension::OffspringInitialization)?;
    mobs::require()?.require_extension(mobs::MobsExtension::ProjectileImpacts)?;
    mobs::require()?.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    mobs::require()?.require_extension(mobs::MobsExtension::MovementCollision)?;
    mobs::require()?.require_extension(mobs::MobsExtension::CombatHistory)?;
    mobs::require()?.require_rider_offset()?;
    mobs::require()?.require_extension(mobs::MobsExtension::ControlledProjectiles)?;
    mobs::require()?.require_extension(mobs::MobsExtension::ControlledProjectileHit)?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    Ok(())
}

pub(super) fn use_mob(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags)) =
        (click.mob, click.player, mobs::require(), tags::require())
    else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let item = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
        .and_then(|mut stack| match stack.remove("id") {
            Some(Value::String(id)) => Some(id),
            _ => None,
        })
        .unwrap_or_default();
    let tag = match kind {
        "alexsmobs:kangaroo" => Some("alexsmobs:kangaroo_tameables"),
        "alexsmobs:capuchin_monkey" => Some("alexsmobs:capuchin_monkey_tameables"),
        _ => None,
    };
    let mut state = Taming::load(mob);
    let tamed = state.owner.is_some();
    if kind == KANGAROO
        && tamed
        && mobs.health(mob).is_some_and(|(hp, max)| hp < max)
        && let Some(nutrition) = click.stack.read().and_then(|bytes| kangaroo_food(&bytes))
    {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        mobs.heal(mob, nutrition as f32);
        kangaroo_eat_sound(click.world, mob, "minecraft:entity.horse.eat");
        return UseResult::Success;
    }
    if kind == ELEPHANT && click.sneaking {
        let result = super::pack3_pouch::elephant_use(click, &item);
        if !matches!(result, UseResult::Pass) {
            return result;
        }
    }
    if kind == CAPUCHIN
        && tamed
        && tags.contains("item", "alexsmobs:capuchin_monkey_tameables", &item)
        && tags.contains("item", "alexsmobs:capuchin_monkey_foodstuffs", &item)
        && !tags.contains("item", "alexsmobs:capuchin_monkey_breedables", &item)
        && mobs.health(mob).is_some_and(|(health, max)| health < max)
    {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        mobs.heal(mob, 5.);
        super::pack3_capuchin::eat_sound(click.world, mob);
        return UseResult::Success;
    }
    if kind == GORILLA
        && tamed
        && tame_tag(kind).is_some_and(|tag| tags.contains("item", tag, &item))
        && mobs.health(mob).is_some_and(|(health, max)| health < max)
    {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        mobs.heal(mob, 5.);
        return UseResult::Success;
    }
    if kind == ELEPHANT
        && food_tag(kind).is_some_and(|tag| tags.contains("item", tag, &item))
        && !breeding_tag(kind, tamed).is_some_and(|tag| tags.contains("item", tag, &item))
    {
        let (Some(now), Some(uuid)) = (click.world.game_time(), mobs.uuid(player)) else {
            return UseResult::Fail;
        };
        if click.stack.count() == 0 || !begin_meal(mob, kind, item, Some(uuid), now) {
            return UseResult::Fail;
        }
        click.stack.shrink(1);
        return UseResult::Success;
    }
    if tamed || !tag.is_some_and(|tag| tags.contains("item", tag, &item)) {
        if breeding_tag(kind, tamed).is_some_and(|tag| tags.contains("item", tag, &item)) {
            return if mobs.feed_breeding(mob, player, &mut click.stack) {
                UseResult::Success
            } else {
                UseResult::Fail
            };
        }
        if kind == KANGAROO
            && item != "minecraft:name_tag"
            && state.owner.is_some_and(|id| mobs.uuid(player) == Some(id))
        {
            if !click.sneaking {
                let command = next_kangaroo_command(kangaroo_mode(mob));
                if !mob.set_opaque_data(KANGAROO_COMMAND, &[command]) {
                    return UseResult::Fail;
                }
                mob.set_opaque_data(KANGAROO_IDLE_SIT, &[]);
                if command == 2
                    && let Ok(ai) = mob_ai::require()
                {
                    ai.stop(mob);
                    ai.set_target(click.world, mob, None);
                }
                mobs.message(
                    player,
                    ["Kangaroo: wander", "Kangaroo: follow", "Kangaroo: stay"]
                        [usize::from(command)],
                    true,
                );
                return UseResult::Success;
            }
            if mobs::require_lifecycle()
                .ok()
                .and_then(|l| l.age(mob))
                .is_some_and(|age| age < 0)
            {
                return UseResult::Success;
            }
            return if super::pack3_pouch::open(click.world, mob, player) {
                UseResult::Success
            } else {
                UseResult::Fail
            };
        }
        // Don't let the vanilla carrier accept its own unrelated breeding foods.
        if mobs.is_breeding_food(mob, &item)
            || (kind == "alexsmobs:capuchin_monkey" && item == "minecraft:bone")
        {
            return UseResult::Fail;
        }
        if kind == GORILLA
            && item != "minecraft:name_tag"
            && owner(mob).is_some_and(|id| mobs.uuid(player) == Some(id))
        {
            let sitting = !gorilla_sitting(mob);
            if !write_state(
                mob,
                GORILLA_SIT,
                &HashMap::from([("Sitting".into(), Value::Byte(sitting as i8))]),
            ) {
                return UseResult::Fail;
            }
            if sitting && let Ok(ai) = mob_ai::require() {
                ai.stop(mob);
                ai.set_target(click.world, mob, None);
            }
            return UseResult::Success;
        }
        if kind == CAPUCHIN {
            return super::pack3_capuchin::owner_use(click, &item);
        }
        if kind == ELEPHANT {
            let result = super::pack3_pouch::elephant_use(click, &item);
            if !matches!(result, UseResult::Pass) {
                return result;
            }
            return super::pack3_elephant::mount(click, &item);
        }
        return UseResult::Pass;
    }
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    if click.stack.count() == 0 {
        return UseResult::Fail;
    }
    let success = if kind == "alexsmobs:kangaroo" {
        state.feedings = state.feedings.saturating_add(1);
        kangaroo_tame(state.feedings, super::random(2) == 0)
    } else {
        super::random(5) == 0
    };
    if success {
        state.owner = Some(uuid);
    }
    if !state.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if kind == KANGAROO
        && let (Ok(fx), Some(view)) = (moddedmc_api::effects::require(), mob.view())
    {
        // EntityKangaroo.java:225–235: every taming feeding emits EAT and horse eat.
        let baby = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.age(mob))
            .is_some_and(|age| age < 0);
        let pitch = if baby { 1.5 } else { 1.0 }
            + (super::random(1000) as f32 - super::random(1000) as f32) * 0.0002;
        fx.emit_game_event(click.world, "minecraft:eat", view.position, Some(mob.id()));
        fx.play_sound(
            click.world,
            view.position,
            "minecraft:entity.horse.eat",
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.,
            pitch,
        );
    }
    if success {
        mobs.make_persistent(mob);
    }
    mobs.tame_effect(click.world, mob, success);
    UseResult::Success
}

/// Released isFood predicates. The elephant, gorilla and capuchin
/// only accept breeding food once tamed; emus and kangaroos do not.
pub fn breeding_tag(kind: &str, tamed: bool) -> Option<&'static str> {
    match kind {
        "alexsmobs:elephant" if tamed => Some("alexsmobs:elephant_breedables"),
        "alexsmobs:gorilla" if tamed => Some("alexsmobs:gorilla_breedables"),
        "alexsmobs:capuchin_monkey" if tamed => Some("alexsmobs:capuchin_monkey_breedables"),
        "alexsmobs:kangaroo" => Some("alexsmobs:kangaroo_breedables"),
        "alexsmobs:emu" => Some("alexsmobs:emu_breedables"),
        _ => None,
    }
}

type Species = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, f64)],
);
pub const SPECIES: &[Species] = &[
    (
        "alexsmobs:elephant",
        "Elephant",
        "minecraft:cow",
        &[
            ("minecraft:max_health", 85.),
            ("minecraft:follow_range", 32.),
            ("minecraft:knockback_resistance", 0.9_f32 as f64),
            ("minecraft:attack_damage", 10.),
            ("minecraft:movement_speed", 0.35_f32 as f64),
        ],
    ),
    (
        "alexsmobs:gorilla",
        "Gorilla",
        "minecraft:polar_bear",
        &[
            ("minecraft:max_health", 30.),
            ("minecraft:follow_range", 32.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 7.),
            ("minecraft:knockback_resistance", 0.5),
            ("minecraft:movement_speed", 0.25),
        ],
    ),
    (
        "alexsmobs:kangaroo",
        "Kangaroo",
        "minecraft:horse",
        &[
            ("minecraft:max_health", 22.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.5),
            ("minecraft:attack_damage", 4.),
        ],
    ),
    (
        "alexsmobs:emu",
        "Emu",
        "minecraft:chicken",
        &[
            ("minecraft:max_health", 20.),
            ("minecraft:movement_speed", 0.35_f32 as f64),
            ("minecraft:attack_damage", 3.),
        ],
    ),
    (
        "alexsmobs:capuchin_monkey",
        "Capuchin Monkey",
        "minecraft:wolf",
        &[
            ("minecraft:max_health", 10.),
            ("minecraft:attack_damage", 2.),
            ("minecraft:movement_speed", 0.4_f32 as f64),
        ],
    ),
];

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}

const SAVANNA: &[&str] = &[
    "#minecraft:is_savanna",
    "terralith:arid_highlands",
    "terralith:brushland",
    "terralith:fractured_savanna",
    "terralith:savanna_badlands",
    "terralith:savanna_slopes",
    "terralith:red_oasis",
];
const JUNGLE: &[&str] = &[
    "minecraft:jungle",
    "minecraft:sparse_jungle",
    "terralith:amethyst_canyon",
    "terralith:amethyst_rainforest",
    "terralith:jungle_mountains",
    "terralith:rocky_jungle",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (tag, air) = match check.kind {
        "alexsmobs:elephant" => return true,
        "alexsmobs:gorilla" => ("alexsmobs:gorilla_spawns", true),
        "alexsmobs:kangaroo" => ("alexsmobs:kangaroo_spawns", false),
        "alexsmobs:emu" => ("alexsmobs:emu_spawns", false),
        "alexsmobs:capuchin_monkey" => ("alexsmobs:capuchin_monkey_spawns", true),
        _ => return false,
    };
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let mut states = [0];
    if !world.read(&[floor], &mut states) {
        return false;
    }
    let Some(state) = content.describe_state(states[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    (tags.contains("block", tag, block) || (air && block == "minecraft:air"))
        && world
            .raw_brightness(check.position, 0)
            .is_some_and(|light| light > 8)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    super::pack3_peel::register(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: carrier models and native goals are temporary; exact geometry,
    // movement, and selective native goal replacement need the shared host work.
    for &(id, _, carrier, attributes) in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id,
                carrier,
                attributes,
            },
        )?;
        let dimensions = match id {
            ELEPHANT => [3.1, 3.5, 3.5 * 0.85],
            GORILLA => [1.15, 1.35, 1.35 * 0.85],
            KANGAROO => [1.65, 1.5, 1.5 * 0.85],
            EMU => [1.1, 1.8, 1.8 * 0.85],
            CAPUCHIN => [0.65, 0.75, 0.75 * 0.85],
            _ => unreachable!(),
        };
        entities::require()
            .map_err(missing)?
            .mob_geometry(reg, id, dimensions, false, "")?;
    }
    // Pouch and chest death callbacks require their mob types to be staged.
    super::pack3_pouch::register(reg)?;
    let interaction = interaction::require().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    super::pack3_emu::register(reg)?;
    mobs.on_death(reg, CAPUCHIN, super::pack3_capuchin::death)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: CAPUCHIN,
            key: super::pack3_capuchin_combat::BALLOON,
            priority: 5,
            controls: goal_control::TARGET,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: CAPUCHIN,
            key: super::pack3_capuchin_combat::MELEE,
            priority: 3,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: CAPUCHIN,
            key: super::pack3_capuchin::FOLLOW,
            priority: 6,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.on_hurt(reg, GORILLA, super::hurt_veto)?;
    for kind in [GORILLA, CAPUCHIN, KANGAROO] {
        for (key, priority) in [
            (
                super::pack3_defense::DEFEND,
                if kind == CAPUCHIN { 2 } else { 1 },
            ),
            (
                super::pack3_defense::ASSIST,
                if kind == CAPUCHIN { 3 } else { 2 },
            ),
        ] {
            ai.add_goal(
                reg,
                &Goal {
                    kind,
                    key,
                    priority,
                    controls: goal_control::TARGET,
                },
            )?;
        }
    }
    ai.add_goal(
        reg,
        &Goal {
            kind: KANGAROO,
            key: KANGAROO_MELEE,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KANGAROO,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KANGAROO,
            key: KANGAROO_FOLLOW,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: ELEPHANT,
            key: ELEPHANT_MELEE,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: GORILLA,
            key: GORILLA_MELEE,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    for kind in [GORILLA, KANGAROO] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: RIDE_PARENT,
                priority: 4,
                controls: goal_control::MOVE,
            },
        )?;
    }
    for (kind, priority) in [(GORILLA, 2), (ELEPHANT, 7)] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: super::pack3_caravan::FOLLOW,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    ai.add_goal(
        reg,
        &Goal {
            kind: GORILLA,
            key: super::pack3_looker::CHARGE,
            priority: 3,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: GORILLA,
            key: super::pack3_forage::FORAGE,
            priority: 5,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    for (kind, priority) in [(ELEPHANT, 4), (GORILLA, 1)] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: EAT,
                priority: 0,
                controls: 0,
            },
        )?;
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: PICK_UP_FOOD,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    ai.add_goal(
        reg,
        &Goal {
            kind: CAPUCHIN,
            key: PICK_UP_FOOD,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )?;
    for (kind, priority) in [
        ("alexsmobs:elephant", 3),
        ("alexsmobs:gorilla", 5),
        ("alexsmobs:kangaroo", 3),
        ("alexsmobs:emu", 3),
        ("alexsmobs:capuchin_monkey", 7),
    ] {
        interaction.on_use_mob(reg, kind, use_mob)?;
        mobs.add_breeding_goal(reg, kind, priority, 1.0)?;
    }
    mobs.set_egg_lay_table(reg, "alexsmobs:emu", "alexsmobs:gameplay/emu_lay")?;
    for kind in [ELEPHANT, GORILLA, EMU, CAPUCHIN] {
        mobs.on_spawned(reg, kind, spawned)?;
        mobs.on_bred(reg, kind, bred)?;
        mobs::require_lifecycle().map_err(missing)?.configure(
            reg,
            kind,
            if kind == EMU {
                mobs::carrier_behavior::FLUTTER
            } else {
                0
            },
            Some(super::pack5::lifecycle_tick),
            if matches!(kind, GORILLA | CAPUCHIN | ELEPHANT) {
                Some(super::pack5::lifecycle_travel)
            } else {
                None
            },
        )?;
    }
    for (kind, weight, min_count, max_count, base, extra, carrier_rules) in [
        (
            "alexsmobs:elephant",
            30,
            3,
            5,
            SAVANNA,
            &["terralith:shrubland"][..],
            true,
        ),
        ("alexsmobs:gorilla", 25, 7, 7, JUNGLE, &[][..], false),
        (
            "alexsmobs:kangaroo",
            25,
            3,
            5,
            SAVANNA,
            &[
                "#minecraft:is_badlands",
                "terralith:warped_mesa",
                "terralith:white_mesa",
                "biomesoplenty:lush_desert",
            ][..],
            false,
        ),
        (
            "alexsmobs:emu",
            20,
            2,
            5,
            SAVANNA,
            &[
                "#minecraft:is_badlands",
                "terralith:warped_mesa",
                "terralith:white_mesa",
                "biomesoplenty:lush_desert",
            ][..],
            false,
        ),
        (
            "alexsmobs:capuchin_monkey",
            28,
            9,
            16,
            JUNGLE,
            &["minecraft:mangrove_swamp"][..],
            false,
        ),
    ] {
        for biome in base.iter().chain(extra) {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind,
                    biomes: biome,
                    category: SpawnCategory::Creature,
                    weight,
                    min_count,
                    max_count,
                    location: SpawnLocation::OnGround,
                    carrier_rules,
                },
                super::spawn_rule,
            )?;
        }
    }
    let defaults = items::require_defaults().map_err(missing)?;
    for (id, name, model, nutrition, modifier, max_stack, bowl) in [
        ("banana", "Banana", "apple", 4, 0.3_f32, 64, false),
        (
            "sopa_de_macaco",
            "Sopa de Macaco",
            "mushroom_stew",
            5,
            0.4,
            1,
            true,
        ),
        ("boiled_emu_egg", "Boiled Emu Egg", "egg", 4, 1., 64, false),
        (
            "kangaroo_meat",
            "Raw Kangaroo Meat",
            "beef",
            4,
            0.6,
            64,
            false,
        ),
        (
            "cooked_kangaroo_meat",
            "Cooked Kangaroo Meat",
            "cooked_beef",
            8,
            0.85,
            64,
            false,
        ),
        (
            "kangaroo_burger",
            "Kangaroo Burger",
            "cooked_beef",
            12,
            1.,
            64,
            false,
        ),
    ] {
        let carrier = if bowl {
            "minecraft:mushroom_stew"
        } else {
            "minecraft:paper"
        };
        let mut components = HashMap::from([
            ("minecraft:max_stack_size".to_owned(), Value::Int(max_stack)),
            (
                "minecraft:food".to_owned(),
                compound([
                    ("nutrition", Value::Int(nutrition)),
                    ("saturation", Value::Float(nutrition as f32 * modifier * 2.)),
                ]),
            ),
            (
                "minecraft:consumable".to_owned(),
                compound([
                    ("consume_seconds", Value::Float(1.6)),
                    ("animation", string("eat")),
                    ("has_consume_particles", Value::Byte(1)),
                ]),
            ),
        ]);
        if bowl {
            components.insert(
                "minecraft:use_remainder".to_owned(),
                compound([("id", string("minecraft:bowl")), ("count", Value::Int(1))]),
            );
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string(carrier)),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &format!("alexsmobs:{id}"),
                display_name: name,
                carrier,
                model: &format!("minecraft:item/{model}"),
            },
            &bytes,
        )?;
    }
    let compost = items::require_compostability().map_err(missing)?;
    compost.register(reg, "alexsmobs:banana", 0.65)?;
    compost.register(reg, super::pack3_peel::ID, 1.)?;
    if crate::config::wandering_trader_offers() {
        moddedmc_api::wandering_trades::require()
            .map_err(missing)?
            .register(
                reg,
                &moddedmc_api::wandering_trades::Trade {
                    pool: moddedmc_api::wandering_trades::Pool::Uncommon,
                    cost: "minecraft:emerald",
                    cost_count: 1,
                    result: super::pack3_peel::ID,
                    result_count: 2,
                    max_uses: 1,
                    xp: 1,
                    price_multiplier: 0.05,
                },
            )?;
    }
    for (id, name, model, count) in [
        ("ancient_dart", "Ancient Dart", "arrow", 1),
        ("emu_egg", "Emu Egg", "egg", 8),
        ("emu_feather", "Emu Feather", "feather", 64),
        ("kangaroo_hide", "Kangaroo Hide", "leather", 64),
    ] {
        let mut components =
            HashMap::from([("minecraft:max_stack_size".to_owned(), Value::Int(count))]);
        if id == "ancient_dart" {
            components.insert("minecraft:rarity".to_owned(), string("uncommon"));
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string("minecraft:paper")),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &format!("alexsmobs:{id}"),
                display_name: name,
                carrier: "minecraft:paper",
                model: &format!("minecraft:item/{model}"),
            },
            &bytes,
        )?;
    }
    let carrier = "minecraft:leather_leggings";
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(carrier)),
        ("components", emu_leggings_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: "alexsmobs:emu_leggings",
            display_name: "Emu Leggings",
            carrier,
            model: "minecraft:item/leather_leggings",
        },
        &bytes,
    )?;
    moddedmc_api::equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_worn_hurt(reg, "alexsmobs:emu_leggings", super::equipment::worn_hurt)?;
    Ok(())
}

fn emu_leggings_components() -> Value {
    let armor = |attribute: &str, amount: f64| {
        compound([
            ("type", string(attribute)),
            (
                "id",
                string(&format!(
                    "alexsmobs:emu_leggings/{}",
                    attribute.split(':').next_back().unwrap_or(attribute)
                )),
            ),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("legs")),
        ])
    };
    compound([
        ("minecraft:max_damage", Value::Int(15 * 9)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(20))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("#alexsmobs:emu_feather_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                armor("minecraft:armor", 4.),
                armor("minecraft:armor_toughness", 0.5),
            ]),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("legs")),
                ("equip_sound", string("minecraft:item.armor.equip_leather")),
                ("asset_id", string("minecraft:leather")),
            ]),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emu_leggings_use_packaged_repair_tag() {
        let Value::Compound(components) = emu_leggings_components() else {
            panic!("expected armor components");
        };
        crate::tests::assert_custom_repair_tag(&components["minecraft:repairable"], "emu_feather");
    }

    #[test]
    fn kangaroo_idle_sitting_uses_source_duration_and_combat_interrupt() {
        assert_eq!(next_kangaroo_idle(0, 0, false, false, 0, 0), 501);
        assert_eq!(next_kangaroo_idle(0, 0, false, false, 0, 349), 850);
        assert_eq!(next_kangaroo_idle(501, 0, false, false, 1, 0), 500);
        assert_eq!(next_kangaroo_idle(501, 0, false, true, 1, 0), 0);
        assert_eq!(next_kangaroo_idle(0, 1, false, false, 0, 0), 0);
        assert_eq!(next_kangaroo_idle(0, 0, true, false, 0, 0), 0);
    }

    #[test]
    fn juvenile_parent_goal_uses_source_distances_and_seat_height() {
        assert!(!parent_distance(1.99, true));
        assert!(parent_distance(2., true));
        assert!(parent_distance(256., false));
        assert!(!parent_distance(256.01, false));
        assert!((parent_seat(KANGAROO, 2., false) - 0.7).abs() < 1e-6);
        assert!((parent_seat(GORILLA, 2., true) - 1.2675).abs() < 1e-6);
    }

    #[test]
    fn capuchin_dropped_food_accepts_all_three_source_tags() {
        for tag in [
            "alexsmobs:capuchin_monkey_foodstuffs",
            "alexsmobs:capuchin_monkey_breedables",
            "alexsmobs:capuchin_monkey_tameables",
        ] {
            assert!(dropped_food(CAPUCHIN, "example:food", |candidate, item| {
                candidate == tag && item == "example:food"
            }));
            assert!(!dropped_food(
                GORILLA,
                "example:food",
                |candidate, _| candidate == tag
            ));
        }
        assert!(!dropped_food(CAPUCHIN, "minecraft:stone", |_, _| false));
    }

    #[test]
    fn kangaroo_kick_and_punch_windows_and_knockback() {
        assert_eq!(kangaroo_attack_window(0), (8, 15, 1.3, 0.));
        assert_eq!(kangaroo_attack_window(1), (6, 13, 0.85, 90.));
        assert_eq!(kangaroo_attack_window(2), (6, 13, 0.85, -90.));
        assert_eq!(
            kangaroo_knockback([0.; 3], 0., 1.3, 0., true),
            [0., 0.4, 1.3]
        );
        assert_eq!(
            kangaroo_knockback([0.2, 0.1, 0.4], 0., 1.3, 1., true),
            [0.2, 0.1, 0.4]
        );
        let punch = kangaroo_knockback([0.; 3], 90., 0.85, 0.5, false);
        assert!((punch[0] + 0.425).abs() < 1e-12);
        assert_eq!(punch[1], 0.);
        assert!(punch[2].abs() < 1e-12);
    }

    #[test]
    fn kangaroo_water_lure_uses_source_surface_speed_and_contact() {
        let start = Pos { x: 4, y: 8, z: -2 };
        let water = Pos { y: 5, ..start };
        assert_eq!(
            kangaroo_water_surface(start, |p| Some(p.y > 5), |p| p == water),
            Some(water)
        );
        assert_eq!(kangaroo_water_surface(start, |_| None, |_| true), None);
        assert_eq!(
            kangaroo_water_surface(start, |p| Some(p.y > 6), |p| p == water),
            None
        );
        assert_eq!(kangaroo_water_speed(0.), 1.);
        assert_eq!(kangaroo_water_speed(4.), 2.);
        assert_eq!(kangaroo_water_speed(20.), 2.3);
        assert!(kangaroo_drowning_contact(3.99, 1., true));
        assert!(!kangaroo_drowning_contact(4., 1., true));
        assert!(!kangaroo_drowning_contact(1., 1., false));
    }

    #[test]
    fn elephant_charge_contact_and_launch() {
        assert!(charge_hit(2.09));
        assert!(!charge_hit(2.1));
        assert_eq!(
            launch_motion([0.; 3], [0.; 3], [3., 0., 4.], 1., 0.7),
            [0.6, 0.7, 0.8]
        );
        assert_eq!(
            launch_motion([0.; 3], [0.; 3], [0.; 3], 1., 0.7),
            [0., 0.7, 0.]
        );
    }

    #[test]
    fn elephant_charge_preparation_and_speed_follow_source_frames() {
        assert_eq!(elephant_charge_speed(0), 0.);
        assert_eq!(elephant_charge_speed(9), 0.);
        assert_eq!(elephant_charge_speed(10), 1.);
        assert_eq!(elephant_charge_speed(19), 1.);
        assert!((elephant_charge_speed(20) - 0.65 / 0.35).abs() < 1e-6);
        assert_eq!(elephant_charge_speed(120), elephant_charge_speed(20));
    }
    #[test]
    fn elephant_attack_windows_match_release() {
        assert_eq!(elephant_attack_window(true), (15, 25));
        assert_eq!(elephant_attack_window(false), (17, 20));
    }

    #[test]
    fn gorilla_idle_sit_expires_or_yields_to_combat_unless_eating() {
        assert!(!gorilla_idle_sit_ends(300, 301, false, false));
        assert!(gorilla_idle_sit_ends(301, 301, false, false));
        assert!(gorilla_idle_sit_ends(100, 301, true, false));
        assert!(!gorilla_idle_sit_ends(100, 301, true, true));
    }
    #[test]
    fn gorilla_strike_occurs_only_on_animation_tick_ten() {
        assert_eq!(
            (0..20)
                .filter(|tick| gorilla_hit_tick(*tick))
                .collect::<Vec<_>>(),
            vec![10]
        );
    }

    #[test]
    fn attack_lunge_preserves_species_strength_and_heading() {
        let motion = [0.1, 0.2, 0.3];
        for (actual, expected) in [
            (gorilla_lunge(motion, 90.), [0.08, 0.2, 0.3]),
            (capuchin_lunge(motion, 90.), [-0.2, 0.2, 0.3]),
        ] {
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn gorilla_release_knockback() {
        let v = gorilla_knockback([0.; 3], [0.; 3], [3., 0., 4.], 0.5, true);
        assert!((v[0] + 0.3).abs() < 1e-6);
        assert!((v[2] + 0.4).abs() < 1e-6);
        assert_eq!(v[1], 0.4);
        assert_eq!(
            gorilla_knockback([1.; 3], [0.; 3], [1., 0., 0.], 1., true),
            [1.; 3]
        );
    }

    #[test]
    fn emu_natural_variant_rare_roll_takes_precedence() {
        assert_eq!(emu_variant(0, 0), 2);
        assert_eq!(emu_variant(0, 2), 2);
        assert_eq!(emu_variant(1, 0), 1);
        assert_eq!(emu_variant(199, 2), 0);
    }

    #[test]
    fn elephant_and_gorilla_eat_at_release_ticks() {
        assert_eq!(eat_delay(ELEPHANT), 17);
        assert_eq!(eat_delay(GORILLA), 101);
        assert!(elephant_tameable(false, false));
        assert!(elephant_tameable(true, true));
        assert!(!elephant_tameable(true, false));
        let thrower = [0xab; 16];
        let state = super::super::MobNbt::from([("Thrower".into(), uuid_value(thrower))]);
        let saved: super::super::MobNbt =
            fastnbt::from_bytes(&fastnbt::to_bytes(&state).unwrap()).unwrap();
        assert_eq!(read_uuid(&saved, "Thrower"), Some(thrower));
        assert_eq!(read_uuid(&saved, "Unknown"), None);
    }

    #[test]
    fn kangaroo_taming_requires_eleven_feedings_and_is_guaranteed_at_sixteen() {
        assert!(!kangaroo_tame(10, true));
        assert!(kangaroo_tame(11, true));
        assert!(!kangaroo_tame(15, false));
        assert!(kangaroo_tame(16, false));
    }

    #[test]
    fn kangaroo_commands_cycle_and_invalid_saved_values_default_to_wander() {
        let mut command = kangaroo_command(&[]);
        for expected in [1, 2, 0] {
            command = next_kangaroo_command(command);
            assert_eq!(kangaroo_command(&[command]), expected);
        }
        assert_eq!(kangaroo_command(&[3]), 0);
        assert_eq!(kangaroo_command(&[2, 1]), 0);
    }

    #[test]
    fn released_breeding_food_requires_taming_for_three_species() {
        for kind in [
            "alexsmobs:elephant",
            "alexsmobs:gorilla",
            "alexsmobs:capuchin_monkey",
        ] {
            assert!(breeding_tag(kind, false).is_none());
            assert!(breeding_tag(kind, true).is_some());
        }
        for kind in ["alexsmobs:emu", "alexsmobs:kangaroo"] {
            assert_eq!(breeding_tag(kind, false), breeding_tag(kind, true));
            assert!(breeding_tag(kind, false).is_some());
        }
    }
}
