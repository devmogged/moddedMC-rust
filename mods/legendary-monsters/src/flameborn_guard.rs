//! Flameborn Guard from the pinned Legendary Monsters 2.2.4 Space Station.
//! Native target selection, two source-timed sweeps, projectile evasion and the
//! defensive block/behind-target teleport are saved on each Wither Skeleton.

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{
        ENTITY_ALIVE, ENTITY_ITEM, ENTITY_LIVING, ENTITY_PLAYER, ENTITY_PUSH_IGNORED, Entity,
        EntityChange, SET_MOTION,
    },
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

pub const ID: &str = "legendary_monsters:flameborn_guard";

const TARGET: u64 = 0x4c4d_5101;
const ATTACK: u64 = 0x4c4d_5102;
const BLOCK: u64 = 0x4c4d_5103;
const WALK: u64 = 0x4c4d_5104;
const WATCH: u64 = 0x4c4d_5105;
const LOOK: u64 = 0x4c4d_5106;
const PERSIST: u64 = 0x4c4d_5107;

const FOLLOW: f64 = 20.0;
const ATTACK_RANGE: f64 = 3.5;
const SWEEP_RANGE: f64 = 3.25;
const SWEEP_HEIGHT: f64 = 3.0;
const SINGLE_DURATION: u8 = 40;
const DOUBLE_DURATION: u8 = 60;
const BLOCK_DURATION: u8 = 26;
const BLOCK_TICK: u8 = 11;
const BLOCK_INVULNERABLE_UNTIL: u8 = 15;
const BLOCK_COOLDOWN: u8 = 60;
const DAMAGE: f32 = 12.0;
const FALL_TELEPORT_AT: f32 = 10.0;
const MAGIC: [u8; 5] = *b"LMFG\x01";

const IDLE: u8 = 0;
const SWEEP: u8 = 2;
const BLOCKING: u8 = 4;
const DOUBLE_SWEEP: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    mode: u8,
    frame: u8,
    next_sweep: u8,
    block_cooldown: u8,
    repath: u8,
    attack_delay: u8,
    falling: f32,
    last_hurt_timestamp: i32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            mode: IDLE,
            frame: 0,
            next_sweep: 1,
            block_cooldown: BLOCK_COOLDOWN,
            repath: 0,
            attack_delay: 0,
            falling: 0.0,
            last_hurt_timestamp: i32::MIN,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Frame {
    dash: bool,
    hit: bool,
}

impl State {
    fn encode(self) -> [u8; 19] {
        let mut bytes = [0; 19];
        bytes[..5].copy_from_slice(&MAGIC);
        bytes[5] = self.mode;
        bytes[6] = self.frame;
        bytes[7] = self.next_sweep;
        bytes[8] = self.block_cooldown;
        bytes[9] = self.repath;
        bytes[10] = self.attack_delay;
        bytes[11..15].copy_from_slice(&self.falling.to_le_bytes());
        bytes[15..19].copy_from_slice(&self.last_hurt_timestamp.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 19 || bytes[..5] != MAGIC {
            return Self::default();
        }
        let mode = bytes[5];
        let frame = bytes[6];
        let valid_frame = match mode {
            IDLE => frame == 0,
            SWEEP => (1..=SINGLE_DURATION).contains(&frame),
            BLOCKING => (1..=BLOCK_DURATION + 1).contains(&frame),
            DOUBLE_SWEEP => (1..=DOUBLE_DURATION).contains(&frame),
            _ => false,
        };
        if !valid_frame
            || !(1..=2).contains(&bytes[7])
            || bytes[8] > BLOCK_COOLDOWN
            || bytes[9] > 10
            || bytes[10] > 3
        {
            return Self::default();
        }
        let falling = f32::from_le_bytes(bytes[11..15].try_into().unwrap_or_default());
        let last_hurt_timestamp = i32::from_le_bytes(bytes[15..19].try_into().unwrap_or_default());
        if !falling.is_finite()
            || !(0.0..=256.0).contains(&falling)
            || (last_hurt_timestamp < 0 && last_hurt_timestamp != i32::MIN)
        {
            return Self::default();
        }
        Self {
            mode,
            frame,
            next_sweep: bytes[7],
            block_cooldown: bytes[8],
            repath: bytes[9],
            attack_delay: bytes[10],
            falling,
            last_hurt_timestamp,
        }
    }

    fn advance_attack(&mut self, entropy: u64) -> Frame {
        let frame = self.frame;
        let event = match self.mode {
            SWEEP => Frame {
                dash: frame == 13,
                hit: frame == 16,
            },
            DOUBLE_SWEEP => Frame {
                dash: matches!(frame, 15 | 28),
                hit: matches!(frame, 18 | 31),
            },
            _ => return Frame::default(),
        };
        let duration = if self.mode == SWEEP {
            SINGLE_DURATION
        } else {
            DOUBLE_DURATION
        };
        if frame >= duration {
            self.mode = IDLE;
            self.frame = 0;
            self.next_sweep = 1 + (mix(entropy ^ 0x4b2d_6a91_37e5_c80f) & 1) as u8;
            self.attack_delay = if self.block_cooldown == 0 { 3 } else { 0 };
            self.repath = 0;
        } else {
            self.frame += 1;
        }
        event
    }

    fn advance_block(&mut self) -> bool {
        let teleport = self.frame == BLOCK_TICK;
        if self.frame >= BLOCK_DURATION {
            self.frame = BLOCK_DURATION + 1;
        } else {
            self.frame += 1;
        }
        teleport
    }
}

fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn seed(mob: Entity<'_>) -> u64 {
    let uuid = MOBS
        .get()
        .and_then(|mobs| mobs.uuid(mob))
        .unwrap_or_default();
    u64::from_le_bytes(uuid[..8].try_into().unwrap_or_default())
        ^ u64::from_le_bytes(uuid[8..].try_into().unwrap_or_default())
}

fn state(mob: Entity<'_>) -> State {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .map_or_else(State::default, |bytes| State::decode(&bytes))
}

fn save(mob: Entity<'_>, next: State) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &next.encode());
    }
}

fn is_ally(kind: &str) -> bool {
    matches!(
        kind,
        ID | "legendary_monsters:wandering_eye"
            | "legendary_monsters:the_obliterator"
            | "legendary_monsters:annihilation_pursuer"
            | "legendary_monsters:flame_drifter"
            | "legendary_monsters:flameborn_warrior"
    )
}

fn valid_enemy(entity: Entity<'_>) -> Option<[f64; 3]> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    let kind = MOBS.get().and_then(|mobs| mobs.kind(entity));
    if kind.is_some_and(is_ally) {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        MOBS.get()?
            .game_mode(entity)
            .filter(|mode| *mode == 0 || *mode == 2)?;
    }
    Some(view.position)
}

fn candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let at = valid_enemy(entity)?;
    let kind = MOBS.get().and_then(|mobs| mobs.kind(entity));
    if entity.view()?.kind & ENTITY_PLAYER != 0 {
        return Some((0, at));
    }
    if kind == Some("legendary_monsters:chorusling") {
        return Some((2, at));
    }
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" => Some((1, at)),
        "snow_golem" => Some((2, at)),
        _ => None,
    }
}

fn valid_enemy_at(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES.get()?.with_entity(world, id, valid_enemy)?
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    let position = valid_enemy_at(world, id)?;
    Some((id, position))
}

fn dist2(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum()
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let mut current = state(mob);
    let retaliation = ai
        .last_hurt_by(mob)
        .filter(|(_, timestamp)| *timestamp != current.last_hurt_timestamp);
    let new_retaliation = retaliation.and_then(|(id, timestamp)| {
        current.last_hurt_timestamp = timestamp;
        save(mob, current);
        (id != mob.id()
            && valid_enemy_at(world, id).is_some_and(|at| dist2(from, at) <= FOLLOW * FOLLOW))
        .then_some(id)
    });
    let current_target = ai.target(mob).filter(|id| {
        *id != mob.id()
            && valid_enemy_at(world, *id).is_some_and(|at| dist2(from, at) <= FOLLOW * FOLLOW)
    });
    let preferred = new_retaliation.or(current_target).or_else(|| {
        let low = from.map(|value| value - FOLLOW);
        let high = from.map(|value| value + FOLLOW);
        entities
            .entities_matching(
                world,
                low,
                high,
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                let (priority, at) = entities.with_entity(world, id, candidate)??;
                let distance = dist2(from, at);
                (distance <= FOLLOW * FOLLOW).then_some((priority, distance, id))
            })
            .min_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            })
            .map(|(_, _, id)| id)
    });
    if ai.target(mob) != preferred {
        ai.set_target(world, mob, preferred);
    }
}

fn choose_attack(mob: Entity<'_>, current: State) -> Option<u8> {
    let entropy = mix(seed(mob) ^ moddedmc_api::tick_count());
    if current.next_sweep == 1 && mix(entropy ^ 0x2c4e_7a91_5b3d_806f) % 100 < 20 {
        Some(SWEEP)
    } else if mix(entropy ^ 0x8e17_4b62_a5c9_30df) % 100 < 16 {
        Some(DOUBLE_SWEEP)
    } else {
        None
    }
}

fn in_sweep(origin: [f64; 3], to: [f64; 3], yaw: f32) -> bool {
    let dx = to[0] - origin[0];
    let dz = to[2] - origin[2];
    if dx * dx + dz * dz > SWEEP_RANGE * SWEEP_RANGE || (to[1] - origin[1]).abs() > SWEEP_HEIGHT {
        return false;
    }
    let angle =
        (dz.atan2(dx).to_degrees() - 90.0 - f64::from(yaw) + 180.0).rem_euclid(360.0) - 180.0;
    angle.abs() <= 90.0
}

fn sweep(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view), Some(body)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), mob.body())
    else {
        return;
    };
    let low = [
        body.min[0] - SWEEP_RANGE,
        body.min[1] - SWEEP_HEIGHT,
        body.min[2] - SWEEP_RANGE,
    ];
    let high = [
        body.max[0] + SWEEP_RANGE,
        body.max[1] + SWEEP_HEIGHT,
        body.max[2] + SWEEP_RANGE,
    ];
    let mut victims: Vec<i32> = entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter(|id| {
            entities
                .with_entity(world, *id, |entity| {
                    let Some(target_view) = entity.view() else {
                        return false;
                    };
                    if entity.flags() & ENTITY_ALIVE == 0
                        || target_view.kind & ENTITY_LIVING == 0
                        || MOBS
                            .get()
                            .and_then(|mobs| mobs.kind(entity))
                            .is_some_and(is_ally)
                    {
                        return false;
                    }
                    in_sweep(view.position, target_view.position, view.body_yaw)
                })
                .unwrap_or(false)
        })
        .collect();
    victims.sort_unstable();
    victims.dedup();
    for id in victims {
        if ai.attack(world, mob, id, DAMAGE)
            && let Some(effects) = EFFECTS.get()
        {
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.zombie.attack_iron_door",
                SOUND_NEUTRAL,
                1.0,
                0.75,
            );
        }
    }
}

fn dash(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some((_, at)), Some(view)) = (MOB_AI.get(), target(world, mob), mob.view())
    else {
        return;
    };
    ai.look_at(mob, at);
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [
            (at[0] - view.position[0]) * 0.2,
            0.0,
            (at[2] - view.position[2]) * 0.2,
        ],
        ..EntityChange::default()
    });
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            view.position,
            "legendary_monsters:generic_arm_swing",
            SOUND_NEUTRAL,
            1.0,
            1.25,
        );
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = target(world, mob);
    let close = enemy
        .zip(mob.view())
        .is_some_and(|((_, at), view)| dist2(view.position, at) < ATTACK_RANGE * ATTACK_RANGE);
    match phase {
        goal_phase::CAN_START => {
            matches!(current.mode, SWEEP | DOUBLE_SWEEP)
                || (current.mode == IDLE
                    && current.attack_delay == 0
                    && close
                    && choose_attack(mob, current).is_some())
        }
        goal_phase::CONTINUE => matches!(current.mode, SWEEP | DOUBLE_SWEEP),
        goal_phase::START => {
            if current.mode == IDLE
                && current.attack_delay == 0
                && close
                && let Some(mode) = choose_attack(mob, current)
            {
                let mut next = current;
                next.mode = mode;
                next.frame = 1;
                next.repath = 0;
                next.attack_delay = if next.block_cooldown == 0 { 3 } else { 0 };
                save(mob, next);
            }
            ai.stop(mob);
            false
        }
        goal_phase::STOP => {
            if matches!(current.mode, SWEEP | DOUBLE_SWEEP) {
                let mut next = current;
                next.mode = IDLE;
                next.frame = 0;
                next.next_sweep = 1 + (mix(seed(mob) ^ moddedmc_api::tick_count()) & 1) as u8;
                next.attack_delay = if next.block_cooldown == 0 { 3 } else { 0 };
                save(mob, next);
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            if !matches!(current.mode, SWEEP | DOUBLE_SWEEP) {
                return false;
            }
            ai.stop(mob);
            let look_until = if current.mode == SWEEP { 35 } else { 50 };
            if current.frame < look_until
                && let Some((_, at)) = enemy
            {
                ai.look_at(mob, at);
            }
            let mut next = current;
            let event = next.advance_attack(seed(mob) ^ moddedmc_api::tick_count());
            save(mob, next);
            if event.dash {
                dash(world, mob);
            }
            if event.hit {
                sweep(world, mob);
            }
            false
        }
        _ => false,
    }
}

fn body_clear(world: World<'_>, position: [f64; 3], half_x: f64, height: f64, half_z: f64) -> bool {
    let low = [position[0] - half_x, position[1], position[2] - half_z];
    let high = [
        position[0] + half_x,
        position[1] + height,
        position[2] + half_z,
    ];
    let start = low.map(|value| value.floor() as i32);
    let end = high.map(|value| (value - 1.0e-7).floor() as i32);
    for x in start[0]..=end[0] {
        for y in start[1]..=end[1] {
            for z in start[2]..=end[2] {
                let pos = Pos { x, y, z };
                let Some(fluid) = world.fluid_id(pos) else {
                    return false;
                };
                if fluid != "minecraft:empty" {
                    return false;
                }
                let Some(shape) = world.collision_shape(pos) else {
                    return false;
                };
                for block in shape {
                    let block_min = [
                        f64::from(x) + block.min[0],
                        f64::from(y) + block.min[1],
                        f64::from(z) + block.min[2],
                    ];
                    let block_max = [
                        f64::from(x) + block.max[0],
                        f64::from(y) + block.max[1],
                        f64::from(z) + block.max[2],
                    ];
                    if (0..3)
                        .all(|axis| block_max[axis] > low[axis] && block_min[axis] < high[axis])
                    {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn entity_clear(
    world: World<'_>,
    mob: Entity<'_>,
    position: [f64; 3],
    half_x: f64,
    height: f64,
    half_z: f64,
) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    let low = [position[0] - half_x, position[1], position[2] - half_z];
    let high = [
        position[0] + half_x,
        position[1] + height,
        position[2] + half_z,
    ];
    !entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .any(|id| {
            entities
                .with_entity(world, id, |entity| {
                    let flags = entity.flags();
                    flags & ENTITY_ALIVE != 0
                        && flags & ENTITY_PUSH_IGNORED == 0
                        && entity
                            .view()
                            .is_none_or(|view| view.kind & ENTITY_ITEM == 0)
                })
                .unwrap_or(false)
        })
}

fn safe_landing(
    world: World<'_>,
    mob: Entity<'_>,
    x: f64,
    z: f64,
    start_y: f64,
) -> Option<[f64; 3]> {
    if !x.is_finite()
        || !z.is_finite()
        || !start_y.is_finite()
        || x.abs() >= 30_000_000.0
        || z.abs() >= 30_000_000.0
        || !(-10_000.0..=10_000.0).contains(&start_y)
    {
        return None;
    }
    // ModEntities registers the source entity at exactly 1x3 blocks. The
    // Wither Skeleton carrier is smaller, so reserve the original dimensions
    // when validating teleports.
    let half_x = 0.5;
    let height = 3.0;
    let half_z = 0.5;
    let mut y = start_y.floor() as i32;
    for _ in 0..=512 {
        let ground_y = y.checked_sub(1)?;
        let ground = Pos {
            x: x.floor() as i32,
            y: ground_y,
            z: z.floor() as i32,
        };
        let shape = world.collision_shape(ground)?;
        let at = [x, f64::from(y), z];
        if !shape.is_empty()
            && body_clear(world, at, half_x, height, half_z)
            && entity_clear(world, mob, at, half_x, height, half_z)
        {
            return Some(at);
        }
        y = y.checked_sub(1)?;
    }
    None
}

fn teleport_randomly(
    world: World<'_>,
    mob: Entity<'_>,
    origin: [f64; 3],
    range: f64,
    attempts: u64,
    volume: f32,
) -> bool {
    let Some(view) = mob.view() else { return false };
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            view.position,
            "minecraft:entity.shulker.teleport",
            SOUND_NEUTRAL,
            volume,
            1.0,
        );
    }
    let unit = |value: u64| ((value >> 11) as f64) / 9_007_199_254_740_992.0;
    for attempt in 0..attempts {
        let entropy = mix(seed(mob)
            ^ moddedmc_api::tick_count().rotate_left(17)
            ^ attempt.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let x = origin[0] + (unit(entropy) - 0.5) * range;
        let z = origin[2] + (unit(mix(entropy)) - 0.5) * range;
        if let Some(at) = safe_landing(world, mob, x, z, view.position[1]) {
            mob.set_position(at);
            mob.reset_fall_distance();
            return true;
        }
    }
    false
}

fn teleport_behind_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let Some(target_id) = ai.target(mob) else {
        return;
    };
    let Some(Some((target_position, target_yaw))) =
        entities.with_entity(world, target_id, |target| {
            target.view().map(|view| (view.position, view.body_yaw))
        })
    else {
        return;
    };
    let theta = f64::from(target_yaw).to_radians() + std::f64::consts::FRAC_PI_2;
    let x = target_position[0] - 4.0 * theta.cos();
    let z = target_position[2] - 4.0 * theta.sin();
    if let Some(at) = safe_landing(world, mob, x, z, view.position[1]) {
        mob.set_position(at);
        mob.reset_fall_distance();
    }
}

fn block(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    match phase {
        goal_phase::CAN_START => current.mode == BLOCKING,
        goal_phase::CONTINUE => current.mode == BLOCKING && current.frame <= BLOCK_DURATION,
        goal_phase::START => {
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            if current.mode != BLOCKING {
                return false;
            }
            if current.frame < BLOCK_DURATION
                && let Some((_, at)) = target(world, mob)
            {
                ai.look_at(mob, at);
            }
            let mut next = current;
            let teleport = next.advance_block();
            save(mob, next);
            if teleport {
                teleport_behind_target(world, mob);
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if current.mode == BLOCKING {
                let mut next = current;
                next.mode = IDLE;
                next.frame = 0;
                next.block_cooldown = BLOCK_COOLDOWN;
                next.next_sweep = 1 + (mix(seed(mob) ^ moddedmc_api::tick_count()) & 1) as u8;
                next.attack_delay = 3;
                next.repath = 0;
                save(mob, next);
            }
            false
        }
        _ => false,
    }
}

fn walk(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let destination = target(world, mob)
        .zip(mob.view())
        .filter(|((_, at), view)| {
            current.mode == IDLE && dist2(view.position, *at) > ATTACK_RANGE * ATTACK_RANGE
        })
        .map(|((_, at), _)| at);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => destination.is_some(),
        goal_phase::START => {
            if let Some(at) = destination {
                ai.walk_to(mob, at, 3.0);
                let mut next = current;
                next.repath = 4 + (mix(seed(mob) ^ moddedmc_api::tick_count()) % 7) as u8;
                save(mob, next);
            }
            false
        }
        goal_phase::TICK => {
            if let Some(at) = destination {
                let mut next = current;
                if !ai.navigating(mob) || next.repath == 0 {
                    ai.walk_to(mob, at, 3.0);
                    next.repath = 4 + (mix(seed(mob) ^ moddedmc_api::tick_count()) % 7) as u8;
                } else {
                    next.repath -= 1;
                }
                if next != current {
                    save(mob, next);
                }
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if current.repath != 0 {
                let mut next = current;
                next.repath = 0;
                save(mob, next);
            }
            false
        }
        _ => false,
    }
}

fn watch_player(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
        return None;
    };
    let low = view.position.map(|value| value - 8.0);
    let high = view.position.map(|value| value + 8.0);
    entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |entity| {
                let target = entity.view()?;
                if entity.flags() & ENTITY_ALIVE == 0 || target.kind & ENTITY_PLAYER == 0 {
                    return None;
                }
                let distance = dist2(view.position, target.position);
                (distance <= 64.0).then_some((distance, target.position))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, at)| at)
}

fn tick_lifecycle(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let mut current = state(mob);
    let before = current;
    current.block_cooldown = current.block_cooldown.saturating_sub(1);
    current.attack_delay = current.attack_delay.saturating_sub(1);
    current.falling = 0.0;
    let escape = EFFECTS
        .get()
        .and_then(|effects| effects.fall_distance(mob))
        .is_some_and(|distance| distance > FALL_TELEPORT_AT);
    if current != before {
        save(mob, current);
    }
    if escape {
        let (origin, range) = target(world, mob)
            .map(|(_, at)| (at, 10.0))
            .unwrap_or((view.position, 25.0));
        teleport_randomly(world, mob, origin, range, 15, 4.0);
    }
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    let mut current = state(mob);
    if current.mode == BLOCKING && current.frame < BLOCK_INVULNERABLE_UNTIL {
        return false;
    }
    if projectile_damage(damage) {
        if let Some(view) = mob.view() {
            teleport_randomly(world, mob, view.position, 8.0, 10, 1.0);
        }
        return false;
    }
    if damage == "minecraft:fall" {
        return false;
    }
    // The released hurt override reduces damage before the block threshold
    // and before vanilla armor/cooldown calculation. The commented-out
    // state-3 sweep/slam goal is not reachable in the released goal list.
    let amount = amount * 0.75;
    if current.mode == IDLE
        && current.block_cooldown == 0
        && amount > 1.0
        && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some())
    {
        current.mode = BLOCKING;
        current.frame = 1;
        current.repath = 0;
        current.attack_delay = 3;
        save(mob, current);
        if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
            effects.play_sound(
                world,
                view.position,
                "minecraft:item.shield.block",
                SOUND_NEUTRAL,
                1.0,
                1.25,
            );
        }
        return false;
    }
    mob.set_incoming_damage(amount) == Some(true)
}

fn projectile_damage(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:arrow"
            | "minecraft:trident"
            | "minecraft:mob_projectile"
            | "minecraft:fireball"
            | "minecraft:unattributed_fireball"
            | "minecraft:shulker_bullet"
            | "minecraft:wind_charge"
            | "minecraft:breeze_wind_charge"
            | "minecraft:spit"
            | "minecraft:thrown"
            | "minecraft:fireworks"
    )
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | BLOCK | WALK | WATCH | LOOK | PERSIST)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        BLOCK => block(phase, world, mob),
        WALK => walk(phase, world, mob),
        WATCH => {
            let at = watch_player(world, mob);
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => {
                    state(mob).mode == IDLE
                        && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none())
                        && at.is_some()
                }
                goal_phase::TICK => {
                    if let Some(at) = at
                        && let Some(ai) = MOB_AI.get()
                    {
                        ai.look_at(mob, at);
                    }
                    false
                }
                _ => false,
            }
        }
        LOOK => {
            let idle =
                state(mob).mode == IDLE && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none());
            match phase {
                goal_phase::CAN_START => {
                    idle && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(40)
                }
                goal_phase::CONTINUE => idle && watch_player(world, mob).is_none(),
                goal_phase::TICK => {
                    if let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) {
                        let angle = (mix(seed(mob) ^ (moddedmc_api::tick_count() / 40)) % 360)
                            as f64
                            * std::f64::consts::PI
                            / 180.0;
                        ai.look_at(
                            mob,
                            [
                                view.position[0] + angle.cos() * 3.0,
                                view.position[1] + 0.5,
                                view.position[2] + angle.sin() * 3.0,
                            ],
                        );
                    }
                    false
                }
                _ => false,
            }
        }
        PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            if phase == goal_phase::TICK {
                tick_lifecycle(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    MOBS.get().ok_or(missing)?.add_mob(
        registry,
        &Mob {
            id: ID,
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 60.0),
                ("minecraft:knockback_resistance", 1.0),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 8.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 10.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (PERSIST, 0, 0),
        (
            BLOCK,
            0,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (WALK, 2, goal_control::MOVE),
        (WATCH, 7, goal_control::LOOK),
        (LOOK, 8, goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_single_and_double_sweeps_hit_on_the_released_frames() {
        for (mode, duration, dashes, hits) in [
            (SWEEP, SINGLE_DURATION, vec![13], vec![16]),
            (DOUBLE_SWEEP, DOUBLE_DURATION, vec![15, 28], vec![18, 31]),
        ] {
            let mut current = State {
                mode,
                frame: 1,
                ..State::default()
            };
            let mut observed_dashes = Vec::new();
            let mut observed_hits = Vec::new();
            for tick in 1..=duration {
                let event = current.advance_attack(u64::from(tick));
                if event.dash {
                    observed_dashes.push(tick);
                }
                if event.hit {
                    observed_hits.push(tick);
                }
                if tick == 9 {
                    current = State::decode(&current.encode());
                }
            }
            assert_eq!(observed_dashes, dashes);
            assert_eq!(observed_hits, hits);
            assert_eq!(current.mode, IDLE);
            assert_eq!(current.frame, 0);
        }
    }

    #[test]
    fn block_teleports_on_tick_eleven_and_ends_after_tick_twenty_six() {
        let mut current = State {
            mode: BLOCKING,
            frame: 1,
            block_cooldown: 0,
            ..State::default()
        };
        let mut teleports = Vec::new();
        for tick in 1..=BLOCK_DURATION {
            if current.advance_block() {
                teleports.push(tick);
            }
            current = State::decode(&current.encode());
        }
        assert_eq!(teleports, [BLOCK_TICK]);
        assert_eq!(current.frame, BLOCK_DURATION + 1);
    }

    #[test]
    fn durable_state_rejects_invalid_frames_and_never_stores_entity_ids() {
        let current = State {
            mode: DOUBLE_SWEEP,
            frame: 31,
            next_sweep: 2,
            block_cooldown: 17,
            repath: 6,
            attack_delay: 2,
            falling: 4.5,
            last_hurt_timestamp: 812,
        };
        let restored = State::decode(&current.encode());
        assert_eq!(restored, current);
        let mut corrupt = current.encode();
        corrupt[6] = DOUBLE_DURATION + 1;
        assert_eq!(State::decode(&corrupt), State::default());
        assert_eq!(current.encode().len(), 19);
    }

    #[test]
    fn source_sweep_is_a_three_point_two_five_block_half_circle() {
        assert!(in_sweep([0.0; 3], [0.0, 0.0, 3.0], 0.0));
        assert!(!in_sweep([0.0; 3], [0.0, 0.0, -3.0], 0.0));
        assert!(!in_sweep([0.0; 3], [0.0, 4.0, 1.0], 0.0));
        assert!(!in_sweep([0.0; 3], [0.0, 0.0, 3.5], 0.0));
    }

    #[test]
    fn source_projectile_and_alliance_filters_are_explicit() {
        for projectile in [
            "minecraft:arrow",
            "minecraft:trident",
            "minecraft:mob_projectile",
            "minecraft:fireball",
            "minecraft:shulker_bullet",
            "minecraft:wind_charge",
        ] {
            assert!(projectile_damage(projectile));
        }
        assert!(!projectile_damage("minecraft:player_attack"));
        assert!(is_ally("legendary_monsters:flameborn_guard"));
        assert!(is_ally("legendary_monsters:wandering_eye"));
        assert!(!is_ally("legendary_monsters:chorusling"));
    }
}
