//! DragonlordArmorSetBonus and BloodTempestArmorSetBonus (0.9.88).
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    abi::{
        ENTITY_IN_WATER, ENTITY_ON_CLIMBABLE, PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD,
        PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT,
    },
    content::World,
    effects::SOUND_PLAYERS,
    entities::{
        ENTITY_ALIVE, ENTITY_FLYING, ENTITY_LIVING, Entity, EntityBody, EntityChange, EntityView,
        SET_MOTION,
    },
    tick_count,
};

// BloodTempestDodgeInput checks left before backward when both are pressed.
const DIRECTIONS: [(usize, i32); 4] = [
    (0, PLAYER_INPUT_FORWARD),
    (2, PLAYER_INPUT_LEFT),
    (1, PLAYER_INPUT_BACKWARD),
    (3, PLAYER_INPUT_RIGHT),
];
const DODGE_IFRAMES: u64 = 8;
const TAP_WINDOW: u64 = 4;

fn pressed_directions(pressed: i32) -> impl Iterator<Item = usize> {
    DIRECTIONS
        .into_iter()
        .filter_map(move |(direction, key)| (pressed & key != 0).then_some(direction))
}

/// The two input sources share one observed edge per direction and server tick.
/// A consumed double tap cannot become a new first tap via a duplicate packet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DodgeTap {
    pending: Option<u64>,
    last_edge: Option<u64>,
}

#[derive(Default)]
struct Movement {
    last_seen: u64,
    keys: i32,
    airborne: bool,
    used_midair_jump: bool,
    peak: Option<f64>,
    flight: bool,
    boost_until: u64,
    taps: [DodgeTap; 4],
    dodge_until: u64,
    immune_until: u64,
}

impl Movement {
    fn clear_disabled_dodge(&mut self) {
        self.taps = [DodgeTap::default(); 4];
        self.dodge_until = 0;
        self.immune_until = 0;
    }

    fn dodge_settings(&mut self, tempest: bool) -> Option<crate::config::BloodTempestDodge> {
        let settings = crate::config::blood_tempest_dodge();
        if settings.is_none() {
            self.clear_disabled_dodge();
        } else if !tempest {
            self.taps = [DodgeTap::default(); 4];
            self.immune_until = 0;
        }
        settings
    }

    fn record_jump(&mut self, y: f64) {
        self.used_midair_jump = true;
        self.peak = Some(y);
    }

    fn begin_flight(&mut self) {
        self.flight = true;
        self.peak = None;
    }

    fn reset_jump(&mut self) {
        self.used_midair_jump = false;
        self.peak = None;
    }
}

static MOVEMENT: LazyLock<Mutex<HashMap<i32, Movement>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_MOVEMENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn state(states: &mut HashMap<i32, Movement>, id: i32, now: u64) -> &mut Movement {
    let state = states.entry(id).or_default();
    if now.saturating_sub(state.last_seen) > 1 {
        *state = Movement::default();
    }
    state.last_seen = now;
    state
}

fn eligible(player: Entity<'_>) -> bool {
    player.flags() & (ENTITY_ALIVE | ENTITY_FLYING | ENTITY_IN_WATER | ENTITY_ON_CLIMBABLE)
        == ENTITY_ALIVE
        && player.vehicle().is_none()
        && crate::MOBS.get().and_then(|m| m.game_mode(player)) != Some(3)
}

fn motion(player: Entity<'_>, velocity: [f64; 3]) -> bool {
    player.change(&EntityChange {
        mask: SET_MOTION,
        motion: velocity,
        ..Default::default()
    })
}

fn sound(world: World<'_>, at: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Some(effects) = crate::EFFECTS.get() {
        effects.play_sound(world, at, id, SOUND_PLAYERS, volume, pitch);
    }
}

fn jump_velocity(mut velocity: [f64; 3], jump: f64) -> [f64; 3] {
    velocity[1] = jump.max(velocity[1] + jump);
    velocity
}

fn dodge_velocity(
    yaw: f32,
    direction: usize,
    y: f64,
    settings: crate::config::BloodTempestDodge,
) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let [x, z] = match direction {
        0 => [-sin, cos],
        1 => [sin, -cos],
        2 => [cos, sin],
        _ => [-cos, -sin],
    };
    let speed = if direction == 0 {
        settings.forward_speed
    } else {
        settings.side_back_speed
    };
    [x * speed, y, z * speed]
}

fn double_tap(tap: &mut DodgeTap, now: u64) -> bool {
    if tap.last_edge == Some(now) {
        return false;
    }
    tap.last_edge = Some(now);
    if tap
        .pending
        .is_some_and(|then| now > then && now - then <= TAP_WINDOW)
    {
        tap.pending = None;
        true
    } else {
        tap.pending = Some(now);
        false
    }
}

fn try_jump(world: World<'_>, player: Entity<'_>, view: EntityView, state: &mut Movement) {
    if view.on_ground {
        return;
    }
    if state.flight || state.used_midair_jump {
        if !crate::config::dragonlord_flight_enabled() {
            stop_flight(player, state);
            return;
        }
        if !state.flight {
            if !player.set_player_fall_flying(true) {
                return;
            }
            state.begin_flight();
            player.reset_fall_distance();
        }
        let now = tick_count();
        if now >= state.boost_until {
            let duration = 40 + crate::ai::random(6) as u32 + crate::ai::random(7) as u32;
            player.player_flight_boost(duration);
            state.boost_until = now + 80;
            let flap = "saintsdragons:dragonlord_armor_flap";
            let pitch = 0.96 + crate::ai::random(81) as f32 / 1000.0;
            if let Some(effects) = crate::EFFECTS.get()
                && !effects.play_entity_sound(world, player.id(), flap, SOUND_PLAYERS, 0.9, pitch)
            {
                sound(world, view.position, flap, 0.9, pitch);
            }
        }
        return;
    }
    if !view.on_ground
        && state.airborne
        && !state.used_midair_jump
        && player.player_fall_flying() == Some(false)
        && motion(
            player,
            jump_velocity(view.motion, crate::config::dragonlord_jump_velocity()),
        )
    {
        player.reset_fall_distance();
        state.record_jump(view.position[1]);
        sound(
            world,
            view.position,
            "saintsdragons:dragonlord_armor_double_jump",
            0.75,
            1.0,
        );
    }
}

fn stop_flight(player: Entity<'_>, state: &mut Movement) {
    if state.flight {
        player.set_player_fall_flying(false);
        player.player_flight_boost(0);
        state.flight = false;
    }
}

fn try_dodge(
    world: World<'_>,
    player: Entity<'_>,
    view: EntityView,
    state: &mut Movement,
    direction: usize,
    now: u64,
    settings: crate::config::BloodTempestDodge,
) {
    if double_tap(&mut state.taps[direction], now)
        && now >= state.dodge_until
        && motion(
            player,
            dodge_velocity(view.yaw, direction, view.motion[1], settings),
        )
    {
        state.dodge_until = now.saturating_add(settings.cooldown);
        state.immune_until = now + DODGE_IFRAMES;
        if let Some(effects) = crate::EFFECTS.get() {
            effects.player_afterimage(world, player.id(), 0, view.position, view.position);
        }
        sound(
            world,
            view.position,
            "saintsdragons:blood_tempest_armor_dodge",
            0.8,
            1.1,
        );
    }
}

pub fn tick(world: World<'_>, now: u64) {
    let (Some(entities), Some(equipment), Some(mobs)) = (
        crate::ENTITIES.get(),
        crate::EQUIPMENT.get(),
        crate::MOBS.get(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            let Some(view) = player.view() else { return };
            let Some(armor) = equipment.worn_armor(player) else {
                return;
            };
            let armor_ids = armor.each_ref().map(String::as_str);
            let dragonlord = crate::armor::full_set(armor_ids, &crate::armor::DRAGONLORD);
            let tempest = crate::armor::full_set(armor_ids, &crate::armor::BLOOD_TEMPEST);
            if !dragonlord && !tempest && !HAS_MOVEMENT.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let input = mobs.player_input(player).unwrap_or(0);
            let mut states = MOVEMENT.lock().unwrap_or_else(|e| e.into_inner());
            if !dragonlord && !tempest && !states.contains_key(&id) {
                return;
            }
            HAS_MOVEMENT.store(true, std::sync::atomic::Ordering::Relaxed);
            if !dragonlord
                && !tempest
                && states
                    .get(&id)
                    .is_some_and(|s| !s.flight && now >= s.dodge_until && now >= s.boost_until)
            {
                states.remove(&id);
                return;
            }
            let s = state(&mut states, id, now);
            let pressed = input & !s.keys;
            s.keys = input;
            let can_move = eligible(player);
            if !can_move || !dragonlord {
                stop_flight(player, s);
                s.reset_jump();
            }
            let dodge = s.dodge_settings(tempest);
            if player.flags() & ENTITY_ALIVE == 0 {
                stop_flight(player, s);
                states.remove(&id);
                return;
            }
            let mut landing = false;
            if dragonlord && can_move {
                if !crate::config::dragonlord_flight_enabled() {
                    stop_flight(player, s);
                }
                if view.on_ground {
                    stop_flight(player, s);
                    landing = s.peak.take().is_some_and(|peak| {
                        peak - view.position[1] >= crate::config::dragonlord_landing().minimum_drop
                    });
                    s.reset_jump();
                } else {
                    if s.flight {
                        player.set_player_fall_flying(true);
                    }
                    if let Some(peak) = s.peak.as_mut() {
                        *peak = peak.max(view.position[1]);
                    }
                    if pressed & PLAYER_INPUT_JUMP != 0 {
                        try_jump(world, player, view, s);
                    }
                }
            }
            s.airborne = can_move && !view.on_ground;
            if let Some(settings) =
                dodge.filter(|_| tempest && can_move && player.player_fall_flying() == Some(false))
            {
                for direction in pressed_directions(pressed) {
                    try_dodge(world, player, view, s, direction, now, settings);
                }
            } else {
                s.taps = [DodgeTap::default(); 4];
            }
            drop(states);
            if landing {
                shockwave(world, player, view.position);
            }
        });
    }
    if now.is_multiple_of(20) && HAS_MOVEMENT.load(std::sync::atomic::Ordering::Relaxed) {
        let mut states = MOVEMENT.lock().unwrap_or_else(|e| e.into_inner());
        states.retain(|_, s| now.saturating_sub(s.last_seen) <= 1);
        if states.is_empty() {
            HAS_MOVEMENT.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Optional named bindings use the same state as vanilla movement, avoiding a second
/// default mapping on Space/WASD. The shared primary (R) is reserved for both swords.
pub fn action(world: World<'_>, player: Entity<'_>, id: &str) {
    if id == "saintsdragons:ability_primary" {
        sword_action(world, player);
        return;
    }
    let (Some(view), Some(armor)) = (
        player.view(),
        crate::EQUIPMENT.get().and_then(|e| e.worn_armor(player)),
    ) else {
        return;
    };
    if !eligible(player) {
        return;
    }
    let now = tick_count();
    let mut states = MOVEMENT.lock().unwrap_or_else(|e| e.into_inner());
    HAS_MOVEMENT.store(true, std::sync::atomic::Ordering::Relaxed);
    let s = state(&mut states, player.id(), now);
    let armor_ids = armor.each_ref().map(String::as_str);
    if id == "saintsdragons:dragonlord_jump"
        && crate::armor::full_set(armor_ids, &crate::armor::DRAGONLORD)
    {
        try_jump(world, player, view, s);
    } else if crate::armor::full_set(armor_ids, &crate::armor::BLOOD_TEMPEST)
        && player.player_fall_flying() == Some(false)
    {
        let direction = match id {
            "saintsdragons:blood_tempest_forward" => 0,
            "saintsdragons:blood_tempest_back" => 1,
            "saintsdragons:blood_tempest_left" => 2,
            "saintsdragons:blood_tempest_right" => 3,
            _ => return,
        };
        if let Some(settings) = s.dodge_settings(true) {
            try_dodge(world, player, view, s, direction, now, settings);
        }
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn scale(a: [f64; 3], n: f64) -> [f64; 3] {
    a.map(|v| v * n)
}

pub(crate) fn sword_target(player: Entity<'_>, target: Entity<'_>) -> bool {
    target.flags() & ENTITY_ALIVE != 0
        && target.is_attackable() == Some(true)
        && can_chain_from_hit(player, target)
}

/// SwordAbilityTargeting.canChainFromSuccessfulHit also accepts a dead primary.
fn can_chain_from_hit(player: Entity<'_>, target: Entity<'_>) -> bool {
    let Some(mobs) = crate::MOBS.get() else {
        return false;
    };
    target.id() != player.id()
        && !crate::taming::is_tamed(target)
        && target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        && mobs.pet_owner(target).is_none()
        && !mobs.allied(player, target)
        && !mobs.allied(target, player)
}

pub fn successful_katana_hit(
    world: World<'_>,
    _item: &str,
    player: Entity<'_>,
    target: Entity<'_>,
    _damage: f32,
) {
    if can_chain_from_hit(player, target) {
        chain(world, player, target);
    }
}

fn chain_target(player: Entity<'_>, target: Entity<'_>) -> bool {
    sword_target(player, target)
        && !crate::TAGS.get().is_some_and(|tags| {
            let kind = crate::MOBS.get().and_then(|mobs| mobs.kind(target));
            let id = kind.unwrap_or_else(|| target.type_id());
            tags.contains("entity_type", "saintsdragons:immune_to/electricity", id)
        })
}

fn center(target: Entity<'_>) -> Option<[f64; 3]> {
    let body = target.body()?;
    Some(std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5))
}

fn dash_distance(mut clear: impl FnMut(f64) -> bool) -> f64 {
    let mut distance = 0.0;
    for step in 1..=80 {
        let d = f64::from(step) * 0.25;
        if !clear(d) {
            break;
        }
        distance = d;
    }
    distance
}

fn is_dragonlord_stack(bytes: &[u8]) -> bool {
    use fastnbt::Value;
    fastnbt::from_bytes::<HashMap<String, Value>>(bytes).is_ok_and(|stack| {
        matches!(stack.get("id"), Some(Value::String(id)) if id == crate::worldroot::DRAGONLORD_SWORD)
    })
}

fn sword_action(world: World<'_>, player: Entity<'_>) {
    let Some(slot) = player.player_selected_slot() else {
        return;
    };
    let (Some(view), Some(item), Some(dimension), Some(entities)) = (
        player.view(),
        player.player_inventory_item(slot),
        world.dimension_id(),
        crate::ENTITIES.get(),
    ) else {
        return;
    };
    if player.flags() & ENTITY_ALIVE == 0
        || crate::MOBS.get().and_then(|m| m.game_mode(player)) == Some(3)
        || !player.player_item_ready(&item, 0)
        || f64::from(view.pitch).to_radians().cos().powi(2) < 1e-4
    {
        return;
    }
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let forward = [-sin, 0.0, cos];
    if item == "saintsdragons:dragonlord_sword" {
        let Some(settings) = crate::config::dragonlord_sword() else {
            return;
        };
        let stack = player.player_inventory_stack(slot);
        if stack.as_deref().is_some_and(is_dragonlord_stack)
            && player.player_item_ready(&item, settings.cooldown)
        {
            crate::pillars::sword_wave(world, player, view.position, forward, &settings);
        }
    } else if item == "saintsdragons:blood_tempest_katana"
        && eligible(player)
        && player.player_fall_flying() == Some(false)
    {
        let (Some(body), Some(handle), Some(attack)) = (
            player.body(),
            player.as_player(),
            player.attribute_value("minecraft:attack_damage"),
        ) else {
            return;
        };
        let distance = dash_distance(|d| player.can_move_by(scale(forward, d)));
        if distance < 0.75 {
            return;
        }
        let delta = scale(forward, distance);
        let destination = add(view.position, delta);
        let min = std::array::from_fn(|i| body.min[i] + delta[i].min(0.0) - 1.0);
        let max = std::array::from_fn(|i| body.max[i] + delta[i].max(0.0) + 1.0);
        let eye = [view.position[0], body.max[1] - 0.18, view.position[2]];
        let targets: Vec<_> = entities
            .entities_matching(
                world,
                min,
                max,
                player.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::entities::ENTITY_NON_LIVING,
            )
            .into_iter()
            .filter(|&id| {
                entities
                    .with_entity(world, id, |target| {
                        sword_target(player, target)
                            && center(target).is_some_and(|to| {
                                world
                                    .raycast(eye, to, Some(player.id()))
                                    .is_some_and(|(block, _)| block.is_none())
                            })
                    })
                    .unwrap_or(false)
            })
            .collect();
        if !player.player_item_ready(&item, 60) {
            return;
        }
        if !handle.teleport(
            dimension,
            destination[0],
            destination[1],
            destination[2],
            None,
        ) {
            return;
        }
        player.player_reset_attack();
        motion(player, [0.0; 3]);
        if let Some(effects) = crate::EFFECTS.get() {
            effects.player_afterimage(world, player.id(), 1, view.position, destination);
        }
        let mut chained = false;
        for id in targets {
            entities.with_entity(world, id, |target| {
                if target.hurt_by(
                    player.id(),
                    "minecraft:player_attack",
                    (attack * 2.65) as f32,
                ) == Some(true)
                {
                    if !chained {
                        chained = true;
                        chain(world, player, target);
                    }
                    if let Some(v) = target.view() {
                        let resistance = target
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.0);
                        let strength = 0.25 * (1.0 - resistance.clamp(0.0, 1.0));
                        if strength > 0.0 {
                            motion(
                                target,
                                [
                                    v.motion[0] * 0.5 + forward[0] * strength,
                                    if v.on_ground {
                                        (v.motion[1] * 0.5 + strength).min(0.4)
                                    } else {
                                        v.motion[1]
                                    },
                                    v.motion[2] * 0.5 + forward[2] * strength,
                                ],
                            );
                        }
                    }
                    if player
                        .player_selected_slot()
                        .and_then(|slot| player.player_inventory_item(slot))
                        .as_deref()
                        == Some(item.as_str())
                    {
                        player.player_damage_held_item(1);
                    }
                }
            });
        }
        sound(
            world,
            destination,
            "saintsdragons:blood_tempest_armor_ability",
            1.0,
            1.0,
        );
    }
}

fn chain(world: World<'_>, player: Entity<'_>, first: Entity<'_>) {
    let (Some(entities), Some(mut at)) = (crate::ENTITIES.get(), center(first)) else {
        return;
    };
    let mut seen = vec![first.id()];
    let mut damage = 10.0;
    for jump in 0..5 {
        let nearest = entities
            .entities_matching(
                world,
                add(at, [-8.0; 3]),
                add(at, [8.0; 3]),
                player.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::entities::ENTITY_NON_LIVING,
            )
            .into_iter()
            .filter(|id| !seen.contains(id))
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |target| {
                        if !chain_target(player, target) {
                            return None;
                        }
                        let body = target.body()?;
                        let d: f64 = (0..3)
                            .map(|i| (at[i] - at[i].clamp(body.min[i], body.max[i])).powi(2))
                            .sum();
                        (d <= 64.0).then_some((id, d))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((id, _)) = nearest else {
            if jump == 0 {
                if chain_target(player, first) {
                    first.hurt_by(player.id(), "minecraft:player_attack", damage);
                }
                crate::vfx::arc(world, add(at, [0.0, 0.35, 0.0]), at, true, 5, 1.0);
                if let Some(effects) = crate::EFFECTS.get() {
                    effects.particles(
                        world,
                        "minecraft:electric_spark",
                        add(at, [0.0, 0.175, 0.0]),
                        [0.06; 3],
                        0.0,
                        2,
                    );
                }
            }
            break;
        };
        entities.with_entity(world, id, |target| {
            let to = center(target);
            target.hurt_by(player.id(), "minecraft:player_attack", damage);
            if let Some(to) = to {
                crate::vfx::arc(world, at, to, true, 5, 1.0);
                if let Some(effects) = crate::EFFECTS.get() {
                    let midpoint = scale(add(at, to), 0.5);
                    effects.particles(
                        world,
                        "minecraft:electric_spark",
                        midpoint,
                        [0.06; 3],
                        0.0,
                        2,
                    );
                }
                at = to;
            }
        });
        seen.push(id);
        damage *= 0.75;
    }
}

pub fn dodge_blocks(player: Entity<'_>, damage_type: &str) -> bool {
    let bypasses = crate::TAGS.get().is_some_and(|t| {
        t.contains(
            "damage_type",
            "minecraft:bypasses_invulnerability",
            damage_type,
        )
    }) || matches!(
        damage_type,
        "minecraft:out_of_world" | "minecraft:generic_kill"
    );
    !bypasses
        && crate::config::blood_tempest_dodge().is_some()
        && MOVEMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&player.id())
            .is_some_and(|s| tick_count() < s.immune_until)
}

fn shockwave_bounds(body: EntityBody, radius: f64) -> ([f64; 3], [f64; 3]) {
    let expansion = [radius, 5.0, radius];
    (
        std::array::from_fn(|i| body.min[i] - expansion[i]),
        std::array::from_fn(|i| body.max[i] + expansion[i]),
    )
}

fn shockwave_launch(
    hurt: impl FnOnce(),
    current_motion: impl FnOnce() -> Option<[f64; 3]>,
    knock_up: f64,
) -> Option<[f64; 3]> {
    hurt();
    let mut velocity = current_motion()?;
    velocity[1] += knock_up;
    Some(velocity)
}

fn shockwave(world: World<'_>, player: Entity<'_>, at: [f64; 3]) {
    let Some(entities) = crate::ENTITIES.get() else {
        return;
    };
    let settings = crate::config::dragonlord_landing();
    let radius = settings.radius;
    let body = player.body().unwrap_or(EntityBody {
        min: at,
        max: at,
        ..EntityBody::default()
    });
    let (min, max) = shockwave_bounds(body, radius);
    for id in entities.entities_matching(
        world,
        min,
        max,
        player.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::entities::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |target| {
            let Some(view) = target.view() else { return };
            if !sword_target(player, target)
                || (view.position[0] - at[0]).powi(2) + (view.position[2] - at[2]).powi(2)
                    > radius.powi(2)
            {
                return;
            }
            if let Some(velocity) = shockwave_launch(
                || {
                    target.hurt_by(player.id(), "minecraft:player_attack", settings.damage);
                },
                || target.view().map(|view| view.motion),
                settings.knock_up,
            ) {
                motion(target, velocity);
            }
        });
    }
    sound(
        world,
        at,
        "saintsdragons:dragonlord_armor_impact",
        1.35,
        0.92,
    );
    crate::effect_actors::fissure(world, player, at);
    if let Some(effects) = crate::EFFECTS.get() {
        effects.camera_impulse(world, player.id(), at, 36.0, 2.25, 16);
    }
}

#[cfg(test)]
mod dodge_settings_tests {
    use super::*;
    use crate::config::BloodTempestDodge;

    #[test]
    fn forward_and_other_directions_use_independent_settings() {
        let settings = BloodTempestDodge {
            cooldown: 0,
            forward_speed: 1.25,
            side_back_speed: 0.5,
        };
        assert_eq!(dodge_velocity(0.0, 0, -0.25, settings), [-0.0, -0.25, 1.25]);
        assert_eq!(dodge_velocity(0.0, 1, -0.25, settings), [0.0, -0.25, -0.5]);
        assert_eq!(dodge_velocity(0.0, 2, -0.25, settings), [0.5, -0.25, 0.0]);
        assert_eq!(dodge_velocity(0.0, 3, -0.25, settings), [-0.5, -0.25, -0.0]);
    }

    #[test]
    fn duplicate_on_the_consumed_tick_cannot_start_an_extra_zero_cooldown_dodge() {
        let mut tap = DodgeTap::default();
        assert!(!double_tap(&mut tap, 10));
        assert!(!double_tap(&mut tap, 10));
        assert!(double_tap(&mut tap, 11));
        assert!(!double_tap(&mut tap, 11));
        assert!(!double_tap(&mut tap, 12));
        assert!(!double_tap(&mut tap, 12));
        assert!(double_tap(&mut tap, 13));

        // A distinct direction retains its own edges. An expired pending edge
        // cannot activate a dodge even if a second input arrives subsequently.
        let mut other = DodgeTap::default();
        assert!(!double_tap(&mut other, 12));
        assert!(double_tap(&mut other, 13));
        assert!(!double_tap(&mut tap, 20));
        assert!(!double_tap(&mut tap, 25));
        assert!(double_tap(&mut tap, 26));
    }

    #[test]
    fn disabled_dodge_does_not_clear_other_armor_movement() {
        let mut state = Movement {
            keys: PLAYER_INPUT_JUMP | PLAYER_INPUT_FORWARD,
            last_seen: 4,
            airborne: true,
            used_midair_jump: true,
            peak: Some(20.0),
            flight: true,
            boost_until: 80,
            taps: [DodgeTap {
                pending: Some(3),
                last_edge: Some(3),
            }; 4],
            dodge_until: 33,
            immune_until: 11,
        };
        state.clear_disabled_dodge();
        assert_eq!(state.taps, [DodgeTap::default(); 4]);
        assert_eq!(state.dodge_until, 0);
        assert_eq!(state.immune_until, 0);
        assert_eq!(state.keys, PLAYER_INPUT_JUMP | PLAYER_INPUT_FORWARD);
        assert_eq!(state.last_seen, 4);
        assert!(state.airborne && state.used_midair_jump && state.flight);
        assert_eq!(state.peak, Some(20.0));
        assert_eq!(state.boost_until, 80);
    }
}
