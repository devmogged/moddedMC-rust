//! Flameborn Warrior from the pinned 2.2.4 Space Station.
//! Randomized 49-tick single / 62-tick double combos, dash frames13/31 and
//! frontal 12-damage strikes frames16/34. Native attack/fall state persists.

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

pub const ID: &str = "legendary_monsters:flameborn_warrior";
const TARGET: u64 = 0x4c4d_5001;
const ATTACK: u64 = 0x4c4d_5002;
const WALK: u64 = 0x4c4d_5003;
const LOOK: u64 = 0x4c4d_5004;
const PERSIST: u64 = 0x4c4d_5005;
const FALL: u64 = 0x4c4d_5006;
const FOLLOW: f64 = 20.0;
const ATTACK_RANGE: f64 = 3.5;
const SWEEP_RANGE: f64 = 2.5;
const SINGLE_DURATION: u8 = 49;
const DOUBLE_DURATION: u8 = 62;
const FIRST_DASH: u8 = 13;
const FIRST_SWEEP: u8 = 16;
const SECOND_DASH: u8 = 31;
const SECOND_SWEEP: u8 = 34;
const DAMAGE: f32 = 12.0;
const FALL_TELEPORT_AT: f32 = 10.0;
const MAGIC: [u8; 5] = *b"LMFW\x01";

#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    frame: u8,
    variant: u8,
    next_single: u8,
    next_double: u8,
    falling: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            frame: 0,
            variant: 0,
            next_single: 1,
            next_double: 1,
            falling: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Frames {
    dash: bool,
    strike: bool,
    second: bool,
}

impl State {
    fn encode(self) -> [u8; 13] {
        let mut bytes = [0; 13];
        bytes[..5].copy_from_slice(&MAGIC);
        bytes[5] = self.frame;
        bytes[6] = self.variant;
        bytes[7] = self.next_single;
        bytes[8] = self.next_double;
        bytes[9..13].copy_from_slice(&self.falling.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 13
            || bytes[..5] != MAGIC
            || bytes[5] > DOUBLE_DURATION
            || bytes[6] > 4
            || !(1..=2).contains(&bytes[7])
            || !(1..=2).contains(&bytes[8])
        {
            return Self::default();
        }
        let falling = f32::from_le_bytes(bytes[9..13].try_into().unwrap_or_default());
        if !falling.is_finite() || !(0.0..=256.0).contains(&falling) {
            return Self::default();
        }
        Self {
            frame: bytes[5],
            variant: bytes[6],
            next_single: bytes[7],
            next_double: bytes[8],
            falling,
        }
    }

    fn advance(&mut self) -> Frames {
        if self.frame == 0 {
            return Frames::default();
        }
        let first = self.frame == FIRST_DASH || self.frame == FIRST_SWEEP;
        let second = self.variant >= 3 && (self.frame == SECOND_DASH || self.frame == SECOND_SWEEP);
        let result = Frames {
            dash: first && self.frame == FIRST_DASH || second && self.frame == SECOND_DASH,
            strike: first && self.frame == FIRST_SWEEP || second && self.frame == SECOND_SWEEP,
            second,
        };
        let end = if self.variant <= 2 {
            SINGLE_DURATION
        } else {
            DOUBLE_DURATION
        };
        if self.frame >= end {
            self.frame = 0;
            self.variant = 0;
        } else {
            self.frame += 1;
        }
        result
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
    // Source projectile hits teleport the mob and return false. The
    // typed projectile source is not exposed; generic arrow and trident
    // damage names are blocked until that callback can implement the dodge.
    !matches!(
        damage,
        "minecraft:fall" | "minecraft:in_wall" | "minecraft:arrow" | "minecraft:trident"
    )
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | WALK | LOOK | PERSIST | FALL)
}

fn is_ally(kind: &str) -> bool {
    matches!(
        kind,
        ID | "legendary_monsters:wandering_eye"
            | "legendary_monsters:the_obliterator"
            | "legendary_monsters:annihilation_pursuer"
            | "legendary_monsters:flameborn_guard"
            | "legendary_monsters:flame_drifter"
    )
}

fn dist2(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum()
}

fn candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(entity))
        .is_some_and(is_ally)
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
    if MOBS.get().and_then(|mobs| mobs.kind(entity)) == Some("legendary_monsters:chorusling") {
        return Some((2, view.position));
    }
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" => Some((1, view.position)),
        "snow_golem" => Some((2, view.position)),
        _ => None,
    }
}

fn target(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES
        .get()?
        .with_entity(world, id, |entity| candidate(entity).map(|(_, at)| at))?
}

fn choose_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let last = ai.last_hurt_by(mob).map(|(id, _)| id).filter(|id| {
        *id != mob.id() && target(world, *id).is_some_and(|at| dist2(from, at) <= FOLLOW * FOLLOW)
    });
    let preferred = last.or_else(|| {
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
                let d = dist2(from, at);
                (d <= FOLLOW * FOLLOW).then_some((priority, d, id))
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

fn sweep_target(from: [f64; 3], to: [f64; 3], yaw: f32, height: f64) -> bool {
    let dx = to[0] - from[0];
    let dz = to[2] - from[2];
    let length = (dx * dx + dz * dz).sqrt();
    if length > SWEEP_RANGE || (to[1] - from[1]).abs() > height {
        return false;
    }
    let angle = dz.atan2(dx).to_degrees() - 90.0;
    ((angle - f64::from(yaw) + 180.0).rem_euclid(360.0) - 180.0).abs() <= 90.0
}

fn sweep(world: World<'_>, mob: Entity<'_>, height: f64) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let low = [
        from[0] - SWEEP_RANGE,
        from[1] - height,
        from[2] - SWEEP_RANGE,
    ];
    let high = [
        from[0] + SWEEP_RANGE,
        from[1] + height,
        from[2] + SWEEP_RANGE,
    ];
    let mut ids: Vec<_> = entities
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
                    let view = entity.view()?;
                    if entity.flags() & ENTITY_ALIVE == 0
                        || view.kind & ENTITY_LIVING == 0
                        || MOBS
                            .get()
                            .and_then(|mobs| mobs.kind(entity))
                            .is_some_and(is_ally)
                    {
                        return None;
                    }
                    sweep_target(from, view.position, mob.view()?.body_yaw, height).then_some(())
                })
                .flatten()
                .is_some()
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        ai.attack(world, mob, id, DAMAGE);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            from,
            "minecraft:entity.zombie.attack_iron_door",
            SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
}

fn dash(world: World<'_>, mob: Entity<'_>, second: bool) {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return;
    };
    let Some(at) = ai.target(mob).and_then(|id| target(world, id)) else {
        return;
    };
    ai.look_at(mob, at);
    let factor = if second { 0.2 } else { 0.25 };
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [
            (at[0] - view.position[0]) * factor,
            0.0,
            (at[2] - view.position[2]) * factor,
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
            1.0,
        );
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn roll(mob: Entity<'_>) -> Option<u8> {
    let saved = state(mob);
    let seed = mix(mob.id() as u64 ^ moddedmc_api::tick_count());
    // Source evaluates two independent 20%-chance attack goals, single
    // first and double next. Each type selects its last randomized 1/2.
    if seed % 100 < 20 {
        Some(saved.next_single)
    } else if mix(seed) % 100 < 20 {
        Some(saved.next_double + 2)
    } else {
        None
    }
}

fn combat_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let current = state(mob);
    let enemy = ai.target(mob).and_then(|id| target(world, id));
    match phase {
        goal_phase::CAN_START => {
            current.frame > 0
                || enemy.zip(mob.view()).is_some_and(|(at, view)| {
                    dist2(view.position, at) <= ATTACK_RANGE * ATTACK_RANGE && roll(mob).is_some()
                })
        }
        goal_phase::CONTINUE => current.frame > 0,
        goal_phase::START => {
            if current.frame == 0
                && let Some(variant) = roll(mob)
            {
                save(
                    mob,
                    State {
                        frame: 1,
                        variant,
                        ..current
                    },
                );
            }
            ai.stop(mob);
            false
        }
        goal_phase::TICK => {
            let mut now = current;
            let event = now.advance();
            if current.frame > 0 && now.frame == 0 {
                let seed = mix(moddd_tick(mob));
                now.next_single = 1 + (seed & 1) as u8;
                now.next_double = 1 + ((seed >> 1) & 1) as u8;
            }
            if now != current {
                save(mob, now);
            }
            if event.dash {
                dash(world, mob, event.second);
            }
            if event.strike {
                sweep(world, mob, if event.second { 4.0 } else { 2.0 });
            }
            false
        }
        goal_phase::STOP => false,
        _ => false,
    }
}

fn moddd_tick(mob: Entity<'_>) -> u64 {
    moddedmc_api::tick_count() ^ (mob.id() as u64).rotate_left(19)
}

fn walking(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let position = ai
        .target(mob)
        .and_then(|id| target(world, id))
        .zip(mob.view())
        .filter(|(at, view)| {
            state(mob).frame == 0 && dist2(*at, view.position) > ATTACK_RANGE * ATTACK_RANGE
        })
        .map(|(at, _)| at);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => position.is_some(),
        goal_phase::START => {
            if let Some(at) = position {
                ai.walk_to(mob, at, 3.0);
            }
            false
        }
        goal_phase::TICK => {
            if let Some(at) = position
                && (!ai.navigating(mob) || moddd_tick(mob).is_multiple_of(10))
            {
                ai.walk_to(mob, at, 3.0);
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

fn escape_fall(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let reference = MOB_AI
        .get()
        .and_then(|ai| ai.target(mob))
        .and_then(|id| target(world, id));
    let origin = reference.unwrap_or(view.position);
    let range = if reference.is_some() { 10.0 } else { 25.0 };
    for attempt in 0..15u64 {
        let seed = mix(moddd_tick(mob) ^ attempt);
        let unit = |v: u64| ((v >> 11) as f64) / 9_007_199_254_740_992.0;
        let at = [
            origin[0] + (unit(seed) - 0.5) * range,
            origin[1],
            origin[2] + (unit(mix(seed)) - 0.5) * range,
        ];
        if !at.iter().all(|v| v.is_finite())
            || at[0].abs() >= 30_000_000.0
            || at[2].abs() >= 30_000_000.0
            || at[1] < -10_000.0
            || at[1] > 10_000.0
        {
            continue;
        }
        let pos = moddedmc_api::Pos {
            x: at[0].floor() as i32,
            y: at[1].floor() as i32,
            z: at[2].floor() as i32,
        };
        let ground = moddedmc_api::Pos {
            y: pos.y - 1,
            ..pos
        };
        if world
            .collision_shape(pos)
            .is_some_and(|shape| shape.is_empty())
            && world
                .collision_shape(ground)
                .is_some_and(|shape| !shape.is_empty())
        {
            mob.set_position(at);
            mob.reset_fall_distance();
            if let Some(effects) = EFFECTS.get() {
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
}

fn fall_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let Some(distance) = EFFECTS.get().and_then(|effects| effects.fall_distance(mob)) else {
        return false;
    };
    let mut now = state(mob);
    if now.falling != 0.0 {
        now.falling = 0.0;
        save(mob, now);
    }
    if distance > FALL_TELEPORT_AT {
        escape_fall(world, mob);
    }
    false
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                choose_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => combat_goal(phase, world, mob),
        WALK => walking(phase, world, mob),
        LOOK => {
            if phase == goal_phase::TICK
                && let Some(ai) = MOB_AI.get()
                && let Some(id) = ai.target(mob)
                && let Some(at) = target(world, id)
            {
                ai.look_at(mob, at);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        FALL => fall_goal(phase, world, mob),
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
                ("minecraft:max_health", 50.0),
                ("minecraft:knockback_resistance", 0.3),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 4.0),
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
        (FALL, 0, 0),
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (WALK, 2, goal_control::MOVE),
        (LOOK, 3, goal_control::LOOK),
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
    fn source_single_two_visual_variants_share_same_single_hit() {
        for variant in [1, 2] {
            let mut state = State {
                frame: 1,
                variant,
                ..State::default()
            };
            let mut dashes = vec![];
            let mut strikes = vec![];
            for tick in 1..=SINGLE_DURATION {
                let result = state.advance();
                if result.dash {
                    dashes.push(tick);
                }
                if result.strike {
                    strikes.push(tick);
                }
                if tick == 24 {
                    state = State::decode(&state.encode());
                }
            }
            assert_eq!(dashes, [FIRST_DASH]);
            assert_eq!(strikes, [FIRST_SWEEP]);
            assert_eq!(state.frame, 0);
        }
    }
    #[test]
    fn source_double_combo_two_separate_sweeps_survives_restart() {
        let mut state = State {
            frame: 1,
            variant: 4,
            falling: 1.25,
            ..State::default()
        };
        let mut dashes = vec![];
        let mut strikes = vec![];
        for tick in 1..=DOUBLE_DURATION {
            let frame = state.advance();
            if frame.dash {
                dashes.push((tick, frame.second));
            }
            if frame.strike {
                strikes.push((tick, frame.second));
            }
            if tick == 19 {
                state = State::decode(&state.encode());
            }
        }
        assert_eq!(dashes, [(FIRST_DASH, false), (SECOND_DASH, true)]);
        assert_eq!(strikes, [(FIRST_SWEEP, false), (SECOND_SWEEP, true)]);
        assert_eq!(state.frame, 0);
        assert_eq!(state.falling, 1.25);
    }
    #[test]
    fn source_alliance_and_projectile_immunity() {
        assert!(is_ally(ID));
        assert!(is_ally("legendary_monsters:wandering_eye"));
        assert!(!is_ally("legendary_monsters:chorusling"));
        assert!(!damage_allowed("minecraft:arrow"));
        assert!(!damage_allowed("minecraft:trident"));
        assert!(!damage_allowed("minecraft:fall"));
        assert!(damage_allowed("minecraft:generic"));
        assert!(sweep_target([0.0; 3], [0.0, 0.0, 1.0], 0.0, 2.0));
        assert!(!sweep_target([0.0; 3], [0.0, 0.0, -1.0], 0.0, 2.0));
    }
}
