//! Space Station's Wandering Eye, based on the pinned 2.2.4 WanderingEyeEntity
//! and its AbstractFlameborn / IAnimatedMob superclasses. Native combat and
//! reload state work with an unmodified Java client and a stock Blaze carrier.

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, wilds};

pub const ID: &str = "legendary_monsters:wandering_eye";
const MAGIC: [u8; 5] = *b"LMEY\x01";
const TARGET_GOAL: u64 = 0x4c4d_2001;
const ATTACK_GOAL: u64 = 0x4c4d_2002;
const APPROACH_GOAL: u64 = 0x4c4d_2003;
const WANDER_GOAL: u64 = 0x4c4d_2004;
const LOOK_GOAL: u64 = 0x4c4d_2005;
const PERSIST_GOAL: u64 = 0x4c4d_2006;
const FALL_GOAL: u64 = 0x4c4d_2007;

const FOLLOW: f64 = 20.0;
const ATTACK_START_RANGE: f64 = 2.5;
const CLEAVE_RANGE: f64 = 2.5;
const CLEAVE_HEIGHT: f64 = 2.5;
const CLEAVE_HALF_ARC: f64 = 90.0;
const CLEAVE_DAMAGE: f32 = 12.0;
const ATTACK_TICKS: u8 = 55;
const DASH_TICK: u8 = 19;
const HIT_TICK: u8 = 22;
const DASH_SCALE: f64 = 0.25;
const FALL_TELEPORT_DISTANCE: f32 = 10.0;
const FALL_ATTEMPTS: u64 = 15;
const FALL_DISTANCE_NEAR_ENEMY: f64 = 10.0;
const FALL_DISTANCE_IDLE: f64 = 25.0;
const ARM_SWING_SOUND: &str = "legendary_monsters:generic_arm_swing";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct State {
    frame: u8,
    falling: f32,
}

impl State {
    fn encode(self) -> [u8; 10] {
        let mut bytes = [0u8; 10];
        bytes[..5].copy_from_slice(&MAGIC);
        bytes[5] = self.frame;
        bytes[6..10].copy_from_slice(&self.falling.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 10 || bytes[..5] != MAGIC || bytes[5] > ATTACK_TICKS {
            return Self::default();
        }
        let falling = f32::from_le_bytes(bytes[6..10].try_into().unwrap_or_default());
        if !falling.is_finite() || !(0.0..=256.0).contains(&falling) {
            return Self::default();
        }
        Self {
            frame: bytes[5],
            falling,
        }
    }

    fn next_attack(&mut self) -> (bool, bool) {
        if self.frame == 0 {
            return (false, false);
        }
        let dash = self.frame == DASH_TICK;
        let cleave = self.frame == HIT_TICK;
        if self.frame >= ATTACK_TICKS {
            self.frame = 0;
        } else {
            self.frame += 1;
        }
        (dash, cleave)
    }
}

fn state(mob: Entity<'_>) -> State {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .map_or(State::default(), |bytes| State::decode(&bytes))
}

fn save(mob: Entity<'_>, value: State) {
    if let Some(mobs) = MOBS.get() {
        mobs.set_state(mob, &value.encode());
    }
}

pub fn damage_allowed(damage: &str) -> bool {
    // IAnimatedMob.hurt() rejects both; WanderingEyeEntity additionally
    // rejects FALL before calling super. Fire immunity comes from the Java
    // entity's fireImmune() registration and the vanilla Blaze carrier.
    !matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}

pub fn owns_goal(key: u64) -> bool {
    matches!(
        key,
        TARGET_GOAL
            | ATTACK_GOAL
            | APPROACH_GOAL
            | WANDER_GOAL
            | LOOK_GOAL
            | PERSIST_GOAL
            | FALL_GOAL
    )
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// Original ANNIHILATION_TEAM tag. Future species use the same native kind
/// IDs; host visual carrier IDs are not substituted into the release's tag.
fn allied(id: &str) -> bool {
    matches!(
        id,
        ID | "legendary_monsters:the_obliterator"
            | "legendary_monsters:annihilation_pursuer"
            | "legendary_monsters:flameborn_guard"
            | "legendary_monsters:flame_drifter"
            | "legendary_monsters:flameborn_warrior"
    )
}

/// Priority is inherited from source targetSelector:
/// retaliation > players > iron golems > snow golems / choruslings.
fn classify(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(allied)
    {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        return MOBS
            .get()?
            .game_mode(entity)
            .filter(|mode| *mode == 0 || *mode == 2)
            .map(|_| (0, view.position));
    }
    let priority = match entity
        .type_id()
        .strip_prefix("minecraft:")
        .unwrap_or(entity.type_id())
    {
        "iron_golem" => 1,
        "snow_golem" => 2,
        _ if MOBS.get().and_then(|mobs| mobs.kind(entity)) == Some(wilds::CHORUSLING) => 2,
        _ => return None,
    };
    Some((priority, view.position))
}

fn combat_target(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES.get()?.with_entity(world, id, |entity| {
        let view = entity.view()?;
        if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
            return None;
        }
        if MOBS
            .get()
            .and_then(|mobs| mobs.kind(entity))
            .is_some_and(allied)
        {
            return None;
        }
        if view.kind & ENTITY_PLAYER != 0
            && !MOBS
                .get()?
                .game_mode(entity)
                .is_some_and(|mode| mode == 0 || mode == 2)
        {
            return None;
        }
        Some(view.position)
    })?
}

fn best_target(
    origin: [f64; 3],
    entries: impl IntoIterator<Item = (i32, u8, [f64; 3])>,
) -> Option<i32> {
    entries
        .into_iter()
        .filter_map(|(id, priority, position)| {
            let distance = dist2(position, origin);
            (distance <= FOLLOW * FOLLOW).then_some((priority, distance, id))
        })
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        })
        .map(|(_, _, id)| id)
}

fn select_target(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let ai = MOB_AI.get()?;
    let origin = mob.view()?.position;
    let old = ai.target(mob);
    if let Some((attacker, _)) = ai.last_hurt_by(mob)
        && attacker != mob.id()
        && combat_target(world, attacker)
            .is_some_and(|position| dist2(origin, position) <= FOLLOW * FOLLOW)
    {
        if old != Some(attacker) {
            ai.set_target(world, mob, Some(attacker));
        }
        return Some(attacker);
    }
    let min = origin.map(|coord| coord - FOLLOW);
    let max = origin.map(|coord| coord + FOLLOW);
    let nearby = ENTITIES.get()?.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    let ranked = nearby.into_iter().filter_map(|id| {
        let (priority, position) = ENTITIES.get()?.with_entity(world, id, classify)??;
        Some((id, priority, position))
    });
    let choice = best_target(origin, ranked);
    if old != choice {
        ai.set_target(world, mob, choice);
    }
    choice
}

fn target_pos(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    let at = combat_target(world, id)?;
    Some((id, at))
}

fn cleave_hit(from: [f64; 3], to: [f64; 3], body_yaw: f32) -> bool {
    let dx = to[0] - from[0];
    let dz = to[2] - from[2];
    let separation = (dx * dx + dz * dz).sqrt();
    if separation > CLEAVE_RANGE || (to[1] - from[1]).abs() > CLEAVE_HEIGHT {
        return false;
    }
    let candidate_yaw = dz.atan2(dx).to_degrees() - 90.0;
    let relative = (candidate_yaw - f64::from(body_yaw) + 180.0).rem_euclid(360.0) - 180.0;
    relative.abs() <= CLEAVE_HALF_ARC
}

fn sweep(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(ai), Some(view)) = (ENTITIES.get(), MOB_AI.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let min = [
        from[0] - CLEAVE_RANGE,
        from[1] - CLEAVE_HEIGHT,
        from[2] - CLEAVE_RANGE,
    ];
    let max = [
        from[0] + CLEAVE_RANGE,
        from[1] + CLEAVE_HEIGHT,
        from[2] + CLEAVE_RANGE,
    ];
    let mut ids: Vec<_> = entities
        .entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter(|id| {
            combat_target(world, *id).is_some_and(|at| cleave_hit(from, at, view.body_yaw))
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        if combat_target(world, id).is_some() {
            ai.attack(world, mob, id, CLEAVE_DAMAGE);
        }
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let active = state(mob);
    match phase {
        goal_phase::CAN_START => {
            // Native goal instances are recreated after a chunk/world
            // reload. A saved frame must resume the same 55-tick animation
            // even when its target has left during restart.
            active.frame != 0
                || target_pos(world, mob)
                    .zip(mob.view())
                    .is_some_and(|((_, at), view)| {
                        dist2(at, view.position) < ATTACK_START_RANGE.powi(2)
                    })
        }
        goal_phase::CONTINUE => active.frame != 0,
        goal_phase::START => {
            let mut current = active;
            if current.frame == 0 {
                current.frame = 1;
                save(mob, current);
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut current = active;
            let (dash, hit) = current.next_attack();
            if current != active {
                save(mob, current);
            }
            if let Some((_, at)) = target_pos(world, mob) {
                ai.look_at(mob, at);
                if dash && let Some(view) = mob.view() {
                    // IAnimatedMonster.calculatedDash(0.25f): retains zero Y
                    // momentum and sets X/Z to 1/4 of target displacement.
                    mob.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: [
                            (at[0] - view.position[0]) * DASH_SCALE,
                            0.0,
                            (at[2] - view.position[2]) * DASH_SCALE,
                        ],
                        ..EntityChange::default()
                    });
                }
            }
            if dash && let (Some(view), Some(effects)) = (mob.view(), EFFECTS.get()) {
                effects.play_sound(
                    world,
                    view.position,
                    ARM_SWING_SOUND,
                    SOUND_NEUTRAL,
                    1.0,
                    1.35,
                );
            }
            if hit {
                // The source's SideAreaAttack hits all nonallied living
                // entities in the cone, even when the original target fled.
                sweep(world, mob);
            }
            false
        }
        goal_phase::STOP => {
            let mut current = active;
            current.frame = 0;
            save(mob, current);
            false
        }
        _ => false,
    }
}

fn move_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let approach = target_pos(world, mob)
        .zip(mob.view())
        .filter(|((_, position), view)| {
            dist2(*position, view.position) >= ATTACK_START_RANGE.powi(2) && state(mob).frame == 0
        })
        .map(|((_, position), _)| position);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => approach.is_some(),
        goal_phase::START => {
            if let Some(position) = approach {
                ai.walk_to(mob, position, 3.0);
            }
            false
        }
        goal_phase::TICK => {
            if let Some(position) = approach
                && (!ai.navigating(mob)
                    || (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(12))
            {
                ai.walk_to(mob, position, 3.0);
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

fn wander(phase: u32, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => {
            ai.target(mob).is_none()
                && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(160)
        }
        goal_phase::CONTINUE => ai.target(mob).is_none() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(view) = mob.view() {
                let seed = mix(moddedmc_api::tick_count() ^ mob.id() as u64);
                let delta = |shift: u32| (seed.rotate_left(shift) % 17) as f64 - 8.0;
                ai.walk_to(
                    mob,
                    [
                        view.position[0] + delta(9),
                        view.position[1],
                        view.position[2] + delta(29),
                    ],
                    1.0,
                );
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

fn look(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(ai), Some(view)) = (ENTITIES.get(), MOB_AI.get(), mob.view()) else {
        return;
    };
    if ai.target(mob).is_some() {
        return;
    }
    let low = view.position.map(|point| point - 8.0);
    let high = view.position.map(|point| point + 8.0);
    let player = entities
        .entities_matching(
            world,
            low,
            high,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            let entity = entities.with_entity(world, id, |entity| {
                let view = entity.view()?;
                (view.kind & ENTITY_PLAYER != 0 && entity.flags() & ENTITY_ALIVE != 0)
                    .then_some((id, view.position))
            })??;
            let distance = dist2(entity.1, view.position);
            (distance < 64.0).then_some((entity.0, entity.1, distance))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
    if let Some((_, position, _)) = player {
        ai.look_at(mob, position);
    } else {
        let seed = mix((mob.id() as u64) ^ (moddedmc_api::tick_count() / 40));
        let angle = (seed % 360) as f64 * std::f64::consts::PI / 180.0;
        ai.look_at(
            mob,
            [
                view.position[0] + angle.cos() * 3.0,
                view.position[1] + 0.4,
                view.position[2] + angle.sin() * 3.0,
            ],
        );
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// On long falls AbstractFlameborn tries 15 random targets at the same Y,
/// centered on its combat target if any, else itself. Collision is evaluated
/// through the native loaded-block interface so unloaded regions fail closed.
fn escape_fall(world: World<'_>, mob: Entity<'_>) {
    let (Some(_content), Some(view)) = (CONTENT.get(), mob.view()) else {
        return;
    };
    let target = target_pos(world, mob).map_or(view.position, |(_, at)| at);
    let range = if target_pos(world, mob).is_some() {
        FALL_DISTANCE_NEAR_ENEMY
    } else {
        FALL_DISTANCE_IDLE
    };
    for attempt in 0..FALL_ATTEMPTS {
        let seed = mix((mob.id() as u64).rotate_left(14)
            ^ moddedmc_api::tick_count()
            ^ attempt.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let unit = |value: u64| ((value >> 11) as f64) / 9_007_199_254_740_992.0;
        let at = [
            target[0] + (unit(seed) - 0.5) * range,
            target[1],
            target[2] + (unit(mix(seed)) - 0.5) * range,
        ];
        if !at.iter().all(|coord| coord.is_finite())
            || at[0].abs() >= 30_000_000.0
            || at[2].abs() >= 30_000_000.0
            || at[1] < -10000.0
            || at[1] > 10000.0
        {
            continue;
        }
        let base = moddedmc_api::Pos {
            x: at[0].floor() as i32,
            y: at[1].floor() as i32,
            z: at[2].floor() as i32,
        };
        let floor = moddedmc_api::Pos {
            y: base.y - 1,
            ..base
        };
        if !world
            .collision_shape(base)
            .is_some_and(|shape| shape.is_empty())
            || !world
                .collision_shape(floor)
                .is_some_and(|shape| !shape.is_empty())
        {
            continue;
        }
        mob.set_position(at);
        mob.reset_fall_distance();
        if let Some(effects) = EFFECTS.get() {
            effects.particles(
                world,
                "minecraft:portal",
                [view.position[0], view.position[1] + 3.0, view.position[2]],
                [0.0; 3],
                0.0,
                1,
            );
            effects.play_sound(
                world,
                at,
                "minecraft:entity.shulker.teleport",
                SOUND_NEUTRAL,
                4.0,
                1.0,
            );
        }
        break;
    }
}

fn track_fall(world: World<'_>, mob: Entity<'_>) {
    let Some(distance) = EFFECTS.get().and_then(|effects| effects.fall_distance(mob)) else {
        return;
    };
    let mut current = state(mob);
    if current.falling != 0.0 {
        current.falling = 0.0;
        save(mob, current);
    }
    if distance > FALL_TELEPORT_DISTANCE {
        escape_fall(world, mob);
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET_GOAL => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK_GOAL => attack(phase, world, mob),
        APPROACH_GOAL => move_goal(phase, world, mob),
        WANDER_GOAL => wander(phase, mob),
        LOOK_GOAL => {
            if phase == goal_phase::TICK {
                look(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        PERSIST_GOAL => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        FALL_GOAL => {
            if phase == goal_phase::TICK {
                track_fall(world, mob);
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
            // The release has a floating, fire-immune 1x1.75 monster. Blaze
            // gives vanilla clients a closest fire-immune, animated carrier;
            // no licensed model bytes are shipped.
            carrier: "minecraft:blaze",
            attributes: &[
                ("minecraft:max_health", 30.0),
                ("minecraft:knockback_resistance", 0.34754),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 7.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 10.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (PERSIST_GOAL, 0, 0),
        (FALL_GOAL, 0, 0),
        (TARGET_GOAL, 1, goal_control::TARGET),
        (ATTACK_GOAL, 1, goal_control::MOVE | goal_control::LOOK),
        (APPROACH_GOAL, 2, goal_control::MOVE),
        (LOOK_GOAL, 7, goal_control::LOOK),
        (WANDER_GOAL, 8, goal_control::MOVE),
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
    fn source_attack_hits_tick22_after_dash_at_tick19_and_restores_on_reload() {
        let mut state = State {
            frame: 1,
            falling: 3.125,
        };
        let mut dashes = vec![];
        let mut hits = vec![];
        for tick in 1..=ATTACK_TICKS {
            let (dash, hit) = state.next_attack();
            if dash {
                dashes.push(tick);
            }
            if hit {
                hits.push(tick);
            }
            if tick == 18 {
                state = State::decode(&state.encode());
                assert_eq!(state.frame, 19, "saved frame survives goal recreation");
            }
        }
        assert_eq!(dashes, [19]);
        assert_eq!(hits, [22]);
        assert_eq!(state.frame, 0);
        assert_eq!(state.falling, 3.125);
    }

    #[test]
    fn corrupt_or_future_attack_state_fails_closed() {
        for bytes in [
            b"LMEY\x02\x14\x00\x00\x00\x00".as_slice(),
            b"LMEY\x01\xff\x00\x00\x00\x00",
            b"LMEY\x01\x10\x00\x00\xc0\x7f",
            b"bad",
        ] {
            assert_eq!(State::decode(bytes), State::default());
        }
    }

    #[test]
    fn source_cone_and_allegiance_deny_rear_cleave_and_friendly_fire() {
        assert!(cleave_hit([0.0; 3], [0.0, 0.0, 2.0], 0.0));
        assert!(!cleave_hit([0.0; 3], [0.0, 0.0, -2.0], 0.0));
        assert!(!cleave_hit([0.0; 3], [0.0, 3.0, 2.0], 0.0));
        assert!(!cleave_hit([0.0; 3], [0.0, 0.0, 3.0], 0.0));
        assert!(allied(ID));
        assert!(allied("legendary_monsters:the_obliterator"));
        assert!(!allied(wilds::CHORUSLING));
    }

    #[test]
    fn source_target_priorities_and_damage_immunities() {
        let center = [0.0; 3];
        let candidate = best_target(
            center,
            [
                (3, 2, [1.0, 0.0, 1.0]),
                (5, 1, [2.0, 0.0, 2.0]),
                (9, 0, [19.0, 0.0, 0.0]),
                (7, 0, [19.0, 0.0, 0.0]),
                (12, 0, [25.0, 0.0, 0.0]),
            ],
        );
        assert_eq!(candidate, Some(7));
        assert!(!damage_allowed("minecraft:fall"));
        assert!(!damage_allowed("minecraft:in_wall"));
        assert!(damage_allowed("minecraft:generic"));
    }
}
