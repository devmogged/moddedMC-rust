//! Wild Legendary Monsters from the pinned 2.2.4 release: Bomber and Chorusling.
//!
//! Bomber uses a real Creeper carrier, retaining its 30-tick swelling, radius-3
//! vanilla explosion, flint-and-steel ignition, powered lightning explosions and
//! naturally saved fuse. Chorusling owns its longer melee wind-up and cooldown
//! in a separate, versioned per-mob state so restarts cannot grant free hits.
//! The original NeoForge biome modifiers are retained as source data. Native
//! spawn pool entries and placement predicates are registered below.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    effects::{EffectCategory, SOUND_NEUTRAL},
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    items::{Item, ItemDefaults},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, WORLDGEN};

pub const BOMBER: &str = "legendary_monsters:bomber";
pub const CHORUSLING: &str = "legendary_monsters:chorusling";
pub const GOLEM_TARGET: u64 = 0x4c4d_1000;
pub const CHORUS_TARGET: u64 = 0x4c4d_1001;
pub const CHORUS_ATTACK: u64 = 0x4c4d_1002;
pub const CHORUS_PERSIST: u64 = 0x4c4d_1003;
pub const CHORUS_WANDER: u64 = 0x4c4d_1004;
pub const CHORUS_WATCH: u64 = 0x4c4d_1005;
pub const CHORUS_LOOK_AROUND: u64 = 0x4c4d_1006;
pub const BOMBER_MELEE: u64 = 0x4c4d_1007;
pub const CHORUS_FLOAT: u64 = 0x4c4d_1008;
pub const BOMBER_FLOAT: u64 = 0x4c4d_1009;

const BOMBER_FOLLOW_RANGE: f64 = 35.0;
const CHORUS_FOLLOW_RANGE: f64 = 14.0;
const WATCH_RANGE: f64 = 3.0;
const CHORUS_ATTACK_REACH_SQ: f64 = 12.25;
const CHORUS_INITIAL_DELAY: u8 = 9;
const CHORUS_RECOVERY: u8 = 18;
const CHORUS_DAMAGE: f32 = 5.0;
const CHORUS_ATTACK_SOUND: &str = "legendary_monsters:chorusling_attack";
const CHORUS_STATE_MAGIC_V2: &[u8; 5] = b"LMWC\x02";
// ModEffects.CHORUSINFECTION and ChoruslingAttackGoal.performAttack in the
// pinned 2.2.4 bytecode: level zero for 60 ticks on an unblocked victim.
pub(crate) const CHORUS_INFECTION: &str = "legendary_monsters:chorus_infection";
const CHORUS_INFECTION_TICKS: i32 = 60;

pub(crate) fn register_effects(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // ModEffects.lambda$static$1 in the released JAR: harmful, color
    // 3124687, no attribute modifiers. ChorusInfection overrides
    // applyEffectTick but not MobEffect.shouldApplyEffectTickThisTick,
    // whose default is false. Its random damage/teleport helper is never
    // scheduled by the ordinary status-effect lifecycle.
    EFFECTS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            registry,
            CHORUS_INFECTION,
            EffectCategory::Harmful,
            3_124_687,
            &[],
            |_, _, _| true,
        )
}

/// The released Infected Chorus Fruit is an ordinary Item with FoodProperties:
/// 5 nutrition, 0.2 saturation modifier, guaranteed custom infection (160t).
/// Normal consuming and exact food levels work today. The native consumable
/// path only applies vanilla effect IDs, so the registered custom effect
/// still needs a server-side consume completion hook.
fn infected_fruit_defaults() -> Result<Vec<u8>, RegistrationError> {
    fn compound<const N: usize>(properties: [(String, Value); N]) -> Value {
        Value::Compound(HashMap::from(properties))
    }
    let food = compound([
        ("nutrition".to_owned(), Value::Int(5)),
        ("saturation".to_owned(), Value::Float(2.0)),
    ]);
    let consumable = compound([
        ("consume_seconds".to_owned(), Value::Float(1.6)),
        ("animation".to_owned(), Value::String("eat".to_owned())),
        ("has_consume_particles".to_owned(), Value::Byte(1)),
    ]);
    let components = compound([
        ("minecraft:food".to_owned(), food),
        ("minecraft:consumable".to_owned(), consumable),
    ]);
    let stack = compound([
        ("id".to_owned(), Value::String("minecraft:paper".to_owned())),
        ("components".to_owned(), components),
    ]);
    fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register_food(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    defaults.add_item(
        registry,
        &Item {
            id: "legendary_monsters:infected_chorus_fruit",
            display_name: "Infected Chorus Fruit",
            carrier: "minecraft:paper",
            model: "legendary_monsters:item/infected_chorus_fruit",
        },
        &infected_fruit_defaults()?,
    )
}

/// No current target id or world-local entity id is persisted. The source's
/// initial nine-tick warmup, eighteen-tick interval, path refresh delay and
/// retaliation UUID/timestamp survive chunk unload/restart per mob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChorusAttack {
    remaining: u8,
    initialized: bool,
    repath: u8,
    last_hurt_timestamp: Option<i32>,
    retaliation_uuid: Option<[u8; 16]>,
}

impl Default for ChorusAttack {
    fn default() -> Self {
        Self {
            remaining: CHORUS_INITIAL_DELAY,
            initialized: false,
            repath: 0,
            last_hurt_timestamp: None,
            retaliation_uuid: None,
        }
    }
}

impl ChorusAttack {
    fn decode(saved: &[u8]) -> Self {
        match saved {
            [b'L', b'M', b'W', b'C', 1, remaining, 1] if *remaining <= CHORUS_RECOVERY => Self {
                remaining: *remaining,
                initialized: true,
                ..Self::default()
            },
            [
                b'L',
                b'M',
                b'W',
                b'C',
                2,
                remaining,
                initialized,
                repath,
                t0,
                t1,
                t2,
                t3,
                has_uuid,
                u0,
                u1,
                u2,
                u3,
                u4,
                u5,
                u6,
                u7,
                u8,
                u9,
                u10,
                u11,
                u12,
                u13,
                u14,
                u15,
            ] if *remaining <= CHORUS_RECOVERY
                && *initialized <= 1
                && *repath <= 10
                && *has_uuid <= 1
                && (*has_uuid == 0 || i32::from_le_bytes([*t0, *t1, *t2, *t3]) != i32::MIN)
                && (*has_uuid == 0
                    || [
                        *u0, *u1, *u2, *u3, *u4, *u5, *u6, *u7, *u8, *u9, *u10, *u11, *u12, *u13,
                        *u14, *u15,
                    ] != [0; 16])
                && (*has_uuid == 1
                    || [
                        *u0, *u1, *u2, *u3, *u4, *u5, *u6, *u7, *u8, *u9, *u10, *u11, *u12, *u13,
                        *u14, *u15,
                    ] == [0; 16]) =>
            {
                let timestamp = i32::from_le_bytes([*t0, *t1, *t2, *t3]);
                let uuid = [
                    *u0, *u1, *u2, *u3, *u4, *u5, *u6, *u7, *u8, *u9, *u10, *u11, *u12, *u13, *u14,
                    *u15,
                ];
                Self {
                    remaining: *remaining,
                    initialized: *initialized == 1,
                    repath: *repath,
                    last_hurt_timestamp: (timestamp != i32::MIN).then_some(timestamp),
                    retaliation_uuid: (*has_uuid == 1).then_some(uuid),
                }
            }
            _ => Self::default(),
        }
    }

    fn encode(self) -> [u8; 29] {
        let mut bytes = [0; 29];
        bytes[..5].copy_from_slice(CHORUS_STATE_MAGIC_V2);
        bytes[5] = self.remaining;
        bytes[6] = u8::from(self.initialized);
        bytes[7] = self.repath;
        bytes[8..12].copy_from_slice(&self.last_hurt_timestamp.unwrap_or(i32::MIN).to_le_bytes());
        if let Some(uuid) = self.retaliation_uuid {
            bytes[12] = 1;
            bytes[13..29].copy_from_slice(&uuid);
        }
        bytes
    }

    /// One countdown update per server AI tick. Leaving melee reach resets
    /// the source's 2*attackDelay recovery; it never strikes through range.
    fn advance(&mut self, in_reach: bool) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.remaining = CHORUS_INITIAL_DELAY;
        }
        if !in_reach {
            self.remaining = CHORUS_RECOVERY;
            return false;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            return false;
        }
        // Java resets inside performAttack(), then decrements in the same
        // goal tick. The next strike is eighteen ticks later, not nineteen.
        self.remaining = CHORUS_RECOVERY - 1;
        true
    }

    fn remember_retaliation(&mut self, timestamp: i32, uuid: Option<[u8; 16]>) -> bool {
        if timestamp == i32::MIN || uuid.is_some_and(|value| value == [0; 16]) {
            return false;
        }
        if self.last_hurt_timestamp == Some(timestamp) {
            if self.retaliation_uuid.is_none() && uuid.is_some() {
                self.retaliation_uuid = uuid;
                self.initialized = true;
                return true;
            }
            return false;
        }
        self.last_hurt_timestamp = Some(timestamp);
        self.retaliation_uuid = uuid;
        self.initialized = true;
        true
    }
}

/// The source emits its attack cue once on entering the nine-tick animation
/// window. Its first swing has a nine-tick windup; subsequent windows begin
/// halfway through the eighteen-tick cooldown. Restarts retain this boundary.
fn attack_sound_due(before: ChorusAttack, after: ChorusAttack, in_reach: bool) -> bool {
    in_reach
        && before.remaining == CHORUS_INITIAL_DELAY
        && after.remaining == CHORUS_INITIAL_DELAY - 1
}

fn should_apply_infection(player: bool, damage_applied: bool) -> bool {
    !player || damage_applied
}

pub fn damage_allowed(kind: &str, damage: &str) -> bool {
    match kind {
        CHORUSLING => !matches!(
            damage,
            "minecraft:in_fire" | "minecraft:arrow" | "minecraft:fall" | "minecraft:trident"
        ),
        // Bomber explicitly takes fall damage; landing advances its vanilla
        // creeper carrier's fuse, as in BomberEntity.causeFallDamage.
        BOMBER => true,
        _ => true,
    }
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn mob_seed(mob: Entity<'_>) -> u64 {
    let uuid = MOBS
        .get()
        .and_then(|mobs| mobs.uuid(mob))
        .unwrap_or_default();
    u64::from_le_bytes(uuid[..8].try_into().unwrap_or_default())
        ^ u64::from_le_bytes(uuid[8..].try_into().unwrap_or_default())
}

fn repath_delay(seed: u64, tick: u64) -> u8 {
    4 + (crate::haunted_guard::mix(seed ^ tick) % 7) as u8
}

fn float_jump_due(seed: u64, tick: u64) -> bool {
    !crate::haunted_guard::mix(seed ^ tick).is_multiple_of(5)
}

fn preferred_target(
    origin: [f64; 3],
    follow_range: f64,
    candidates: impl IntoIterator<Item = (i32, [f64; 3], u8)>,
) -> Option<(i32, [f64; 3])> {
    candidates
        .into_iter()
        .filter_map(|(id, position, priority)| {
            let distance = distance_squared(origin, position);
            (distance <= follow_range * follow_range).then_some((id, position, priority, distance))
        })
        // Source target selector priorities: player before AbstractFlameborn
        // before snow golem for Chorusling; player before iron golem for Bomber.
        .min_by(|a, b| {
            a.2.cmp(&b.2)
                .then_with(|| a.3.total_cmp(&b.3))
                .then_with(|| a.0.cmp(&b.0))
        })
        .map(|(id, position, _, _)| (id, position))
}

fn source_ambient_priority(
    type_id: &str,
    kind: Option<&str>,
    player: bool,
    chorusling: bool,
) -> Option<u8> {
    if player {
        return Some(0);
    }
    if chorusling {
        if matches!(
            kind,
            Some(crate::wandering_eye::ID | crate::flameborn_warrior::ID)
        ) {
            Some(1)
        } else if crate::vanilla_type_path(type_id) == "snow_golem" {
            Some(2)
        } else {
            None
        }
    } else if crate::vanilla_type_path(type_id) == "iron_golem" {
        Some(1)
    } else {
        None
    }
}

fn source_retaliation_allowed(type_id: &str, chorusling: bool) -> bool {
    // BomberEntity.setTarget explicitly rejects every Goat, including a
    // goat selected by HurtByTargetGoal. Chorusling has no such override.
    chorusling || crate::vanilla_type_path(type_id) != "goat"
}

fn remember_retaliation(
    state: &mut ChorusAttack,
    type_id: &str,
    chorusling: bool,
    timestamp: i32,
    uuid: Option<[u8; 16]>,
) -> bool {
    source_retaliation_allowed(type_id, chorusling) && state.remember_retaliation(timestamp, uuid)
}

fn living_target(
    world: World<'_>,
    id: i32,
    chorusling: bool,
    retaliation: bool,
) -> Option<(i32, [f64; 3], u8)> {
    ENTITIES.get()?.with_entity(world, id, |entity| {
        let view = entity.view()?;
        if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
            return None;
        }
        if view.kind & ENTITY_PLAYER != 0 {
            return MOBS
                .get()?
                .game_mode(entity)
                .filter(|mode| *mode == 0 || *mode == 2)
                .map(|_| (id, view.position, 0));
        }
        // Accept the host's bare vanilla resource names and qualified IDs.
        let type_id = entity.type_id();
        // HurtByTargetGoal is not restricted to the two ambient target
        // classes. A living attacker can be chased even if it is not a golem.
        let kind = MOBS.get().and_then(|mobs| mobs.kind(entity));
        if retaliation && source_retaliation_allowed(type_id, chorusling) {
            return Some((id, view.position, if chorusling { 0 } else { 2 }));
        }
        source_ambient_priority(type_id, kind, false, chorusling)
            .map(|priority| (id, view.position, priority))
    })?
}

fn is_target(world: World<'_>, id: i32, chorusling: bool) -> Option<(i32, [f64; 3], u8)> {
    living_target(world, id, chorusling, false)
}

fn combat_target(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    chorusling: bool,
) -> Option<(i32, [f64; 3], u8)> {
    if id == mob.id() {
        return None;
    }
    let recent = MOB_AI
        .get()?
        .last_hurt_by(mob)
        .is_some_and(|(attacker, _)| attacker == id);
    let saved = MOBS
        .get()?
        .state(mob)
        .map_or_else(ChorusAttack::default, |bytes| ChorusAttack::decode(&bytes));
    let retained = saved.retaliation_uuid.is_some_and(|uuid| {
        ENTITIES
            .get()
            .and_then(|entities| {
                entities.with_entity(world, id, |attacker| {
                    MOBS.get().and_then(|mobs| mobs.uuid(attacker))
                })
            })
            .flatten()
            == Some(uuid)
    });
    let retaliation = recent || retained;
    living_target(world, id, chorusling, retaliation)
}

fn find_target(world: World<'_>, mob: Entity<'_>, chorusling: bool) -> Option<(i32, [f64; 3])> {
    let ai = MOB_AI.get()?;
    let mobs = MOBS.get()?;
    let entities = ENTITIES.get()?;
    let origin = mob.view()?.position;
    let follow_range = if chorusling {
        CHORUS_FOLLOW_RANGE
    } else {
        BOMBER_FOLLOW_RANGE
    };
    let old = ai.target(mob);
    let saved = mobs.state(mob).unwrap_or_default();
    let mut state = ChorusAttack::decode(&saved);
    let mut changed = false;
    let recent = ai.last_hurt_by(mob);
    let fresh_retaliator = if let Some((id, timestamp)) = recent {
        let fresh = entities
            .with_entity(world, id, |attacker| {
                remember_retaliation(
                    &mut state,
                    attacker.type_id(),
                    chorusling,
                    timestamp,
                    mobs.uuid(attacker),
                )
            })
            .unwrap_or(false);
        changed |= fresh;
        fresh.then_some(id)
    } else {
        None
    };
    let retaliation = state
        .retaliation_uuid
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .and_then(|id| living_target(world, id, chorusling, true).map(|(_, at, _)| (id, at)))
        .or_else(|| {
            recent
                .map(|(id, _)| id)
                .filter(|id| old == Some(*id) || fresh_retaliator == Some(*id))
                .and_then(|id| {
                    living_target(world, id, chorusling, true).map(|(_, at, _)| (id, at))
                })
        });
    if state.retaliation_uuid.is_some() && retaliation.is_none() {
        state.retaliation_uuid = None;
        changed = true;
    }
    if changed {
        mobs.set_state(mob, &state.encode());
    }
    let current = old
        .and_then(|id| combat_target(world, mob, id, chorusling))
        .filter(|(_, pos, _)| distance_squared(origin, *pos) <= follow_range * follow_range);
    // Chorusling's HurtByTargetGoal precedes its ordinary player/golem
    // goals. Bomber's Player/IronGolem goals precede HurtByTargetGoal.
    if let Some((id, location, priority)) = current {
        let current_is_retaliator = retaliation.is_some_and(|(retaliator, _)| retaliator == id);
        if priority <= 1 || (chorusling && current_is_retaliator) {
            return Some((id, location));
        }
    }
    if chorusling && let Some((id, location)) = retaliation {
        if old != Some(id) {
            ai.set_target(world, mob, Some(id));
        }
        return Some((id, location));
    }
    let min = origin.map(|axis| axis - follow_range);
    let max = origin.map(|axis| axis + follow_range);
    let nearby = entities
        .entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| is_target(world, id, chorusling));
    let selected = preferred_target(
        origin,
        follow_range,
        current
            .filter(|(id, _, _)| is_target(world, *id, chorusling).is_some())
            .into_iter()
            .chain(nearby),
    )
    .or(retaliation);
    if old != selected.map(|(id, _)| id) {
        ai.set_target(world, mob, selected.map(|(id, _)| id));
    }
    selected
}

fn chorus_attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return false;
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => ai
            .target(mob)
            .is_some_and(|id| combat_target(world, mob, id, true).is_some()),
        goal_phase::START => {
            let saved = mobs.state(mob).unwrap_or_default();
            let mut state = ChorusAttack::decode(&saved);
            state.initialized = true;
            state.repath = 0;
            if saved.as_slice() != state.encode().as_slice() {
                mobs.set_state(mob, &state.encode());
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            let mut state = ChorusAttack::decode(&mobs.state(mob).unwrap_or_default());
            if state.repath != 0 {
                state.repath = 0;
                mobs.set_state(mob, &state.encode());
            }
            false
        }
        goal_phase::TICK => {
            let Some((id, target)) = ai.target(mob).and_then(|id| {
                combat_target(world, mob, id, true).map(|(_, position, _)| (id, position))
            }) else {
                return false;
            };
            let Some(from) = mob.view().map(|view| view.position) else {
                return false;
            };
            ai.look_at(mob, target);
            let distance = distance_squared(from, target);
            let mut state = ChorusAttack::decode(&mobs.state(mob).unwrap_or_default());
            let before = state;
            if !ai.navigating(mob) || state.repath == 0 {
                ai.walk_to(mob, target, 3.0);
                state.repath = repath_delay(mob_seed(mob), moddedmc_api::tick_count());
            } else {
                state.repath -= 1;
            }
            let in_reach = distance <= CHORUS_ATTACK_REACH_SQ;
            let strike = state.advance(in_reach);
            if state != before {
                mobs.set_state(mob, &state.encode());
            }
            if attack_sound_due(before, state, in_reach)
                && let Some(effects) = EFFECTS.get()
            {
                effects.play_sound(world, from, CHORUS_ATTACK_SOUND, SOUND_NEUTRAL, 1.0, 1.0);
            }
            if strike && combat_target(world, mob, id, true).is_some() {
                // The host's damage result rejects a shielded strike. The
                // released goal applies the infection when the target isn't
                // blocking; this keeps current servers safe until the shared
                // host exposes a first-class shield-state query.
                let hit = ai.attack(world, mob, id, CHORUS_DAMAGE);
                if let Some(entities) = ENTITIES.get() {
                    entities.with_entity(world, id, |target| {
                        let player = target
                            .view()
                            .is_some_and(|view| view.kind & ENTITY_PLAYER != 0);
                        // Source applies infection to every non-player living
                        // target, and to a player only when the shield did not
                        // block. Damage failure for a non-player does not gate it.
                        if should_apply_infection(player, hit) {
                            target.add_effect(
                                CHORUS_INFECTION,
                                CHORUS_INFECTION_TICKS,
                                0,
                                false,
                                true,
                            );
                        }
                    });
                }
            }
            false
        }
        _ => false,
    }
}

fn wander_candidate(from: [f64; 3], entity: i32, tick: u64, attempt: u64) -> [f64; 3] {
    let seed = (entity as u64)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(tick.rotate_left(17))
        .wrapping_add(attempt.wrapping_mul(0xd6e8_feb8_6659_fd93));
    let dx = (seed.rotate_left(13) % 21) as f64 - 10.0;
    let dy = (seed.rotate_left(23) % 15) as f64 - 7.0;
    let dz = (seed.rotate_left(29) % 21) as f64 - 10.0;
    [from[0] + dx, from[1] + dy, from[2] + dz]
}

fn wander_target(
    from: [f64; 3],
    entity: i32,
    tick: u64,
    mut is_water: impl FnMut(Pos) -> bool,
) -> Option<[f64; 3]> {
    (0..10)
        .map(|attempt| wander_candidate(from, entity, tick, attempt))
        .find(|target| {
            !is_water(Pos {
                x: target[0].floor() as i32,
                y: target[1].floor() as i32,
                z: target[2].floor() as i32,
            })
        })
}

/// Watch living players within three blocks, irrespective of game mode. The
/// released LookAtPlayerGoal is separate from attack selection and can observe
/// creative players without treating them as hostile. Stable tie-breaking
/// avoids a head flicker when two players stand at the same distance.
fn nearest_watched_player(
    origin: [f64; 3],
    candidates: impl IntoIterator<Item = (i32, [f64; 3])>,
) -> Option<[f64; 3]> {
    candidates
        .into_iter()
        .filter_map(|(id, at)| {
            let squared = distance_squared(origin, at);
            (squared <= WATCH_RANGE * WATCH_RANGE).then_some((id, at, squared))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)))
        .map(|(_, at, _)| at)
}

fn watch_player(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let entities = ENTITIES.get()?;
    let origin = mob.view()?.position;
    let min = origin.map(|axis| axis - WATCH_RANGE);
    let max = origin.map(|axis| axis + WATCH_RANGE);
    let players = entities
        .entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |entity| {
                if entity.flags() & ENTITY_ALIVE != 0
                    && let Some(view) = entity.view()
                    && view.kind & ENTITY_PLAYER != 0
                {
                    Some((id, view.position))
                } else {
                    None
                }
            })?
        });
    nearest_watched_player(origin, players)
}

fn look_target(from: [f64; 3], id: i32, tick: u64) -> [f64; 3] {
    let seed = (id as u64).wrapping_mul(0x517c_c1b7_2722_0a95) ^ tick.rotate_left(17);
    let theta = (seed % 360) as f64 * std::f64::consts::PI / 180.0;
    [
        from[0] + theta.cos() * 3.0,
        from[1] + 0.5,
        from[2] + theta.sin() * 3.0,
    ]
}

fn chorus_wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    // Chorusling's WaterAvoidingRandomStrollGoal operates at priority three,
    // below active combat. The native pathfinder handles terrain and obstacles.
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => {
            ai.target(mob).is_none()
                && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(120)
        }
        goal_phase::CONTINUE => ai.target(mob).is_none() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(view) = mob.view()
                && let Some(target) =
                    wander_target(view.position, mob.id(), moddedmc_api::tick_count(), |pos| {
                        world.fluid_id(pos).as_deref() == Some("minecraft:water")
                    })
            {
                ai.walk_to(mob, target, 3.0);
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

pub(crate) fn float_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(view) = mob.view() else { return false };
    let pos = Pos {
        x: view.position[0].floor() as i32,
        y: view.position[1].floor() as i32,
        z: view.position[2].floor() as i32,
    };
    let in_water = world.fluid_id(pos).as_deref() == Some("minecraft:water");
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => in_water,
        goal_phase::TICK
            if in_water && float_jump_due(mob_seed(mob), moddedmc_api::tick_count()) =>
        {
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [view.motion[0], 0.42, view.motion[2]],
                ..Default::default()
            });
            false
        }
        _ => false,
    }
}

fn bomber_melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return false;
    };
    let target = ai
        .target(mob)
        .and_then(|id| combat_target(world, mob, id, false).map(|(_, position, _)| position));
    let mut state = ChorusAttack::decode(&mobs.state(mob).unwrap_or_default());
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => target.is_some(),
        goal_phase::START | goal_phase::TICK => {
            if let Some(target) = target {
                let before = state;
                if !ai.navigating(mob) || state.repath == 0 {
                    // BomberEntity.doHurtTarget deliberately returns true
                    // without dealing melee damage. The Creeper carrier keeps
                    // the native swell/explosion goal; this supplies source
                    // speed-1 pursuit and its 4â€“10 tick path refresh.
                    ai.walk_to(mob, target, 1.0);
                    state.repath = repath_delay(mob_seed(mob), moddedmc_api::tick_count());
                } else {
                    state.repath -= 1;
                }
                if state != before {
                    mobs.set_state(mob, &state.encode());
                }
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if state.repath != 0 {
                state.repath = 0;
                mobs.set_state(mob, &state.encode());
            }
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        GOLEM_TARGET | CHORUS_TARGET => {
            if phase == goal_phase::TICK {
                find_target(world, mob, key == CHORUS_TARGET);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        CHORUS_ATTACK => chorus_attack(phase, world, mob),
        CHORUS_PERSIST => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        BOMBER_MELEE => bomber_melee(phase, world, mob),
        CHORUS_FLOAT | BOMBER_FLOAT => float_goal(phase, world, mob),
        CHORUS_WANDER => chorus_wander(phase, world, mob),
        CHORUS_WATCH => {
            let idle = MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none());
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => {
                    idle && watch_player(world, mob).is_some()
                }
                goal_phase::TICK if idle => {
                    if let (Some(ai), Some(at)) = (MOB_AI.get(), watch_player(world, mob)) {
                        ai.look_at(mob, at);
                    }
                    false
                }
                _ => false,
            }
        }
        CHORUS_LOOK_AROUND => {
            let idle = MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none());
            match phase {
                goal_phase::CAN_START => {
                    idle && (moddedmc_api::tick_count() ^ mob.id() as u64).is_multiple_of(100)
                }
                goal_phase::CONTINUE => idle && watch_player(world, mob).is_none(),
                goal_phase::TICK if idle => {
                    if let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) {
                        // Vanilla RandomLookAroundGoal holds its chosen
                        // direction briefly. Stable 40-tick phases avoid
                        // shaking the head every server tick.
                        ai.look_at(
                            mob,
                            look_target(view.position, mob.id(), moddedmc_api::tick_count() / 40),
                        );
                    }
                    false
                }
                _ => false,
            }
        }
        _ => false,
    }
}

const SPAWNS: &[Spawn<'static>] = &[
    Spawn {
        kind: BOMBER,
        biomes: "minecraft:desert",
        category: SpawnCategory::Monster,
        weight: 75,
        min_count: 1,
        max_count: 4,
        location: SpawnLocation::OnGround,
        carrier_rules: true,
    },
    Spawn {
        kind: CHORUSLING,
        biomes: "minecraft:end_highlands",
        category: SpawnCategory::Monster,
        weight: 3,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::OnGround,
        carrier_rules: false,
    },
    Spawn {
        kind: CHORUSLING,
        biomes: "minecraft:end_midlands",
        category: SpawnCategory::Monster,
        weight: 3,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::OnGround,
        carrier_rules: false,
    },
    Spawn {
        kind: CHORUSLING,
        biomes: "minecraft:small_end_islands",
        category: SpawnCategory::Monster,
        weight: 3,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::OnGround,
        carrier_rules: false,
    },
];

fn chorus_placement(y: i32, bottom: i32, floor: bool, feet: bool, head: bool) -> bool {
    y > bottom.saturating_add(5) && floor && feet && head
}

fn spawn_check(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    if spawn.kind == BOMBER {
        return spawn.biome == "minecraft:desert";
    }
    if spawn.kind != CHORUSLING
        || !SPAWNS
            .iter()
            .any(|entry| entry.kind == CHORUSLING && entry.biomes == spawn.biome)
    {
        return false;
    }
    let Some((bottom, _)) = WORLDGEN
        .get()
        .and_then(|lookup| lookup.height_bounds(world))
    else {
        return false;
    };
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let p = spawn.position;
    let (Some(below), Some(above)) = (p.y.checked_sub(1), p.y.checked_add(1)) else {
        return false;
    };
    let mut states = [0; 3];
    if !world.read(
        &[Pos { y: below, ..p }, p, Pos { y: above, ..p }],
        &mut states,
    ) {
        return false;
    }
    let air = |state| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|name| content.state(name) == Some(state))
    };
    chorus_placement(
        p.y,
        bottom,
        content.state("minecraft:end_stone") == Some(states[0]),
        air(states[1]),
        air(states[2]),
    ) && world.monster_spawn_dark(p) == Some(true)
}

#[test]
fn natural_spawn_source_contract() {
    assert_eq!(SPAWNS.len(), 4);
    assert_eq!(
        (SPAWNS[0].weight, SPAWNS[0].min_count, SPAWNS[0].max_count),
        (75, 1, 4)
    );
    assert!(
        SPAWNS[1..]
            .iter()
            .all(|s| (s.weight, s.min_count, s.max_count) == (3, 1, 1))
    );
    assert!(!chorus_placement(-59, -64, true, true, true));
    assert!(chorus_placement(-58, -64, true, true, true));
    assert!(!chorus_placement(100, 0, false, true, true));
    assert!(!chorus_placement(100, 0, true, false, true));
    assert!(!chorus_placement(100, 0, true, true, false));
}
pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: BOMBER,
            carrier: "minecraft:creeper",
            // The 2.2.4 Bomber uses Monster.createMonsterAttributes()
            // with the original movement-speed override of 0.4.
            attributes: &[
                ("minecraft:max_health", 20.0),
                ("minecraft:movement_speed", 0.4),
                ("minecraft:follow_range", BOMBER_FOLLOW_RANGE),
            ],
        },
    )?;
    mobs.add_mob(
        registry,
        &Mob {
            id: CHORUSLING,
            // Dark, tall, native living entity available on the stock client;
            // no proprietary model bytes are bundled in this server-only mod.
            carrier: "minecraft:wither_skeleton",
            attributes: &[
                ("minecraft:max_health", 70.0),
                ("minecraft:knockback_resistance", 0.5),
                ("minecraft:follow_range", CHORUS_FOLLOW_RANGE),
                ("minecraft:armor", 6.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 5.0),
            ],
        },
    )?;
    for spawn in SPAWNS {
        mobs.add_spawn(registry, spawn, spawn_check)?;
    }
    let ai = MOB_AI.get().ok_or(missing)?;
    // Retain Creeper's stock swelling, ignition and explosion goals for
    // Bomber. These are exactly the vanilla mechanics the Java mod copies.
    ai.add_goal(
        registry,
        &Goal {
            kind: BOMBER,
            key: GOLEM_TARGET,
            priority: 1,
            controls: goal_control::TARGET,
        },
    )?;
    ai.add_goal(
        registry,
        &Goal {
            kind: BOMBER,
            key: BOMBER_FLOAT,
            priority: 0,
            controls: goal_control::JUMP,
        },
    )?;
    ai.add_goal(
        registry,
        &Goal {
            kind: BOMBER,
            key: BOMBER_MELEE,
            priority: 4,
            controls: goal_control::MOVE,
        },
    )?;
    ai.replace_goals(registry, CHORUSLING)?;
    for (key, priority, controls) in [
        (CHORUS_FLOAT, 0, goal_control::JUMP),
        (CHORUS_TARGET, 1, goal_control::TARGET),
        (CHORUS_ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (CHORUS_WATCH, 2, goal_control::LOOK),
        (CHORUS_WANDER, 3, goal_control::MOVE),
        (CHORUS_LOOK_AROUND, 3, goal_control::LOOK),
        (CHORUS_PERSIST, 0, 0),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: CHORUSLING,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}
