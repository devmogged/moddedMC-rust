//! Native Ancient Stronghold encounters: Spiky Bug and Ambusher.
//! The stock client sees vanilla-compatible carriers, while target selection,
//! timed attack windows, immunities, persistence and death reinforcements are
//! handled natively. Original proprietary models/sounds are not redistributed.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Command, RegistrationError, Registry,
    commands::{Argument, Node},
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{
    COMMANDS, CONTENT, ENTITIES, MOB_AI, MOBS, ancient_guardian, dune_sentinel, endersent,
    flameborn_guard, flameborn_warrior, fractured, fractured_apostle, frostbitten_golem,
    haunted_guard, haunted_knight, hovering_hurricane, lava_eater, shulker_mimic, skeletosaurus,
    wandering_eye, warped_fungussus, wilds,
};

pub const SPIKY_BUG: &str = "legendary_monsters:spiky_bug";
pub const AMBUSHER: &str = "legendary_monsters:ambusher";
const TARGET: u64 = 1;
const ATTACK: u64 = 2;
const WANDER: u64 = 3;
const LOOK: u64 = 4;
const PERSIST: u64 = 5;
const FOLLOW_RANGE: f64 = 14.0;
const REACH_SQUARED: f64 = 8.75;
const ATTACK_DELAY: u8 = 8;
const MELEE_DAMAGE: f32 = 3.0;
const AMBUSHER_DAMAGE: f32 = 8.0;
const AMBUSHER_REACH_SQUARED: f64 = 16.0;
const AMBUSHER_START_REACH_SQUARED: f64 = 3.5 * 3.5;
const AMBUSHER_HEIGHT: f64 = 3.0;
const AMBUSHER_ARC: f64 = 150.0;
// Old native saves encoded 48 as recovery; Java IAttackGoal actually uses
// this as its look-at-target cutoff, not a post-attack cooldown.
const AMBUSHER_LEGACY_RECOVERY: u8 = 48;
const AMBUSHER_ATTACK_WINDOW: u8 = 15;
const AMBUSHER_IMPACT_TICK: u8 = 8;
// EffectsV1 sound category uses vanilla SoundSource declaration order; the
// SDK currently omits a named constant for HOSTILE (5).
const HOSTILE_SOUND_SOURCE: u8 = 5;
const ENCOUNTER_STATE_MAGIC: [u8; 5] = *b"LMCH\x01";
const SPIKY_STATE_MAGIC: [u8; 5] = *b"LMSB\x01";
const CHASE_IDLE_TICKS: u64 = 20 * 60 * 10;
const CHASE_CLEANUP_TICKS: u64 = 20 * 60;
const SPAWN_COMMAND: u64 = 101;
const FIND_COMMAND: u64 = 102;
const AMBUSHER_SPAWN_COMMAND: u64 = 103;
const AMBUSHER_FIND_COMMAND: u64 = 104;
const BOMBER_SPAWN_COMMAND: u64 = 105;
const BOMBER_FIND_COMMAND: u64 = 106;
const CHORUSLING_SPAWN_COMMAND: u64 = 107;
const CHORUSLING_FIND_COMMAND: u64 = 108;
const BOMBER_AREA_FIND_COMMAND: u64 = 109;
const CHORUSLING_AREA_FIND_COMMAND: u64 = 110;
const WANDERING_EYE_SPAWN_COMMAND: u64 = 111;
const WANDERING_EYE_FIND_COMMAND: u64 = 112;
const WARPED_FUNGUSSUS_SPAWN_COMMAND: u64 = 113;
const WARPED_FUNGUSSUS_FIND_COMMAND: u64 = 114;
const FRACTURED_SPAWN_COMMAND: u64 = 115;
const FRACTURED_FIND_COMMAND: u64 = 116;
const FLAMEBORN_WARRIOR_SPAWN_COMMAND: u64 = 117;
const FLAMEBORN_WARRIOR_FIND_COMMAND: u64 = 118;
const FRACTURED_APOSTLE_SPAWN_COMMAND: u64 = 119;
const FRACTURED_APOSTLE_FIND_COMMAND: u64 = 120;
const DUNE_SENTINEL_SPAWN_COMMAND: u64 = 121;
const DUNE_SENTINEL_FIND_COMMAND: u64 = 122;
const HAUNTED_GUARD_SPAWN_COMMAND: u64 = 123;
const HAUNTED_GUARD_FIND_COMMAND: u64 = 124;
const HAUNTED_KNIGHT_SPAWN_COMMAND: u64 = 125;
const HAUNTED_KNIGHT_FIND_COMMAND: u64 = 126;
const FLAMEBORN_GUARD_SPAWN_COMMAND: u64 = 127;
const FLAMEBORN_GUARD_FIND_COMMAND: u64 = 128;

#[derive(Default)]
struct Chase {
    target_ticks: u32,
    candidates: usize,
    valid: usize,
    target: Option<i32>,
    retaliation_tick: Option<i32>,
    retaliation_target: Option<i32>,
    countdown: u8,
    ambusher_attack_frame: u8,
    ambusher_recovery: u8,
    repath: u8,
    wander: Option<[f64; 3]>,
    persistence_done: bool,
}

impl Chase {
    // Transient entity ids and targets must never be saved. Only the attack
    // animation and remaining recovery belong to this mob's durable state.
    fn from_state(bytes: &[u8]) -> Self {
        let mut state = Self::default();
        if let [b'L', b'M', b'C', b'H', 1, recovery, frame] = bytes
            && *frame <= AMBUSHER_ATTACK_WINDOW
            && *recovery <= AMBUSHER_LEGACY_RECOVERY
        {
            state.ambusher_recovery = *recovery;
            state.ambusher_attack_frame = *frame;
        }
        state
    }

    fn saved_state(&self) -> [u8; 7] {
        [
            ENCOUNTER_STATE_MAGIC[0],
            ENCOUNTER_STATE_MAGIC[1],
            ENCOUNTER_STATE_MAGIC[2],
            ENCOUNTER_STATE_MAGIC[3],
            ENCOUNTER_STATE_MAGIC[4],
            self.ambusher_recovery,
            self.ambusher_attack_frame,
        ]
    }

    fn follow_target(&mut self, id: i32) {
        // IAttackGoal continues by attack state and frame, not target ID.
        // AreaAttack resolves the current target at impact, including after
        // reload when the old runtime entity ID is no longer meaningful.
        self.target = Some(id);
    }

    fn spiky_from_state(bytes: &[u8]) -> Self {
        let countdown = match bytes {
            [b'L', b'M', b'S', b'B', 1, remaining] if *remaining <= ATTACK_DELAY * 2 => *remaining,
            _ => ATTACK_DELAY,
        };
        Self {
            countdown,
            ..Self::default()
        }
    }

    fn spiky_saved_state(&self) -> [u8; 6] {
        let mut bytes = [0; 6];
        bytes[..5].copy_from_slice(&SPIKY_STATE_MAGIC);
        bytes[5] = self.countdown;
        bytes
    }

    fn advance_spiky_attack(&mut self, in_range: bool) -> bool {
        if !in_range {
            self.countdown = ATTACK_DELAY * 2;
            return false;
        }
        if self.countdown > 0 {
            self.countdown -= 1;
            return false;
        }
        // SpikeBugAttackGoal resets and decrements in the same tick.
        self.countdown = ATTACK_DELAY * 2 - 1;
        true
    }
}

struct ChaseEntry {
    state: Chase,
    last_seen: u64,
    uuid: Option<[u8; 16]>,
}

#[derive(Default)]
struct ChaseCache {
    // Entity ids are only unique inside a world; different dimensions must
    // never share targets, retaliation records or attack cooldowns.
    entries: HashMap<(&'static str, i32), ChaseEntry>,
    next_cleanup: u64,
}

impl ChaseCache {
    fn cleanup(&mut self, tick: u64) {
        if tick < self.next_cleanup {
            return;
        }
        // Unloaded chunks stop delivering callbacks. The recovery and attack
        // frame can be recovered from each mob's persisted state on revisit.
        self.entries
            .retain(|_, entry| tick.saturating_sub(entry.last_seen) < CHASE_IDLE_TICKS);
        self.next_cleanup = tick.saturating_add(CHASE_CLEANUP_TICKS);
    }
}

static CHASE: Mutex<Option<ChaseCache>> = Mutex::new(None);

fn with_chase<T>(world: World<'_>, mob: Entity<'_>, action: impl FnOnce(&mut Chase) -> T) -> T {
    let kind = MOBS.get();
    let ambusher = kind.is_some_and(|mobs| mobs.kind(mob) == Some(AMBUSHER));
    let tick = moddedmc_api::tick_count();
    let mut all = CHASE.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = all.get_or_insert_default();
    cache.cleanup(tick);
    let uuid = kind.and_then(|mobs| mobs.uuid(mob));
    let restored = || ChaseEntry {
        state: if ambusher {
            kind.and_then(|mobs| mobs.state(mob))
                .map_or_else(Chase::default, |bytes| Chase::from_state(&bytes))
        } else {
            kind.and_then(|mobs| mobs.state(mob)).map_or_else(
                || Chase::spiky_from_state(&[]),
                |bytes| Chase::spiky_from_state(&bytes),
            )
        },
        last_seen: tick,
        uuid,
    };
    let entry = cache
        .entries
        .entry((world.dimension_id().unwrap_or_default(), mob.id()))
        .or_insert_with(&restored);
    // Runtime IDs can be reused before the cache cleanup interval. The
    // persistent UUID prevents a replacement mob inheriting an old attack.
    if entry.uuid != uuid {
        *entry = restored();
    }
    entry.last_seen = tick;
    let state = &mut entry.state;
    let before = ambusher.then(|| state.saved_state());
    let spiky_before = (!ambusher).then(|| state.spiky_saved_state());
    let result = action(state);
    if before.is_some_and(|saved| saved != state.saved_state())
        && let Some(mobs) = kind
    {
        mobs.set_state(mob, &state.saved_state());
    }
    if spiky_before.is_some_and(|saved| saved != state.spiky_saved_state())
        && let Some(mobs) = kind
    {
        mobs.set_state(mob, &state.spiky_saved_state());
    }
    result
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// The released Ambusher attack is a 150-degree, four-block frontal cone
/// with a three-block vertical band. Normalize yaw around the wrap boundary,
/// otherwise targets near -180/+180 would incorrectly evade the attack.
fn ambusher_can_hit(from: [f64; 3], to: [f64; 3], facing: f32) -> bool {
    let dx = to[0] - from[0];
    let dz = to[2] - from[2];
    if dx * dx + dz * dz > AMBUSHER_REACH_SQUARED || (to[1] - from[1]).abs() > AMBUSHER_HEIGHT {
        return false;
    }
    let target_yaw = dz.atan2(dx).to_degrees() - 90.0;
    let angle = (target_yaw - f64::from(facing) + 180.0).rem_euclid(360.0) - 180.0;
    angle.abs() <= AMBUSHER_ARC / 2.0
}

/// Original IAttackGoal starts a 15-tick attack animation with the hit on
/// animation tick eight. The 48-tick parameter is the look cutoff, not a
/// recovery delay (the inherited attackDelayTicksValue returns zero). Keep the attack
/// phase independent of target tracking and never generate a second hit in
/// the same animation, even when the target leaves/re-enters the frontal arc.
fn advance_ambusher_attack(state: &mut Chase, in_range: bool) -> bool {
    if state.ambusher_attack_frame != 0 {
        state.ambusher_attack_frame += 1;
        let frame = state.ambusher_attack_frame;
        if frame >= AMBUSHER_ATTACK_WINDOW {
            state.ambusher_attack_frame = 0;
        }
        return frame == AMBUSHER_IMPACT_TICK;
    }
    if state.ambusher_recovery > 0 {
        state.ambusher_recovery -= 1;
        return false;
    }
    if !in_range {
        return false;
    }
    state.ambusher_attack_frame = 1;
    false
}

/// The released AreaAttack enumerates living entities, but explicitly requires
/// candidate == getTarget(). Adjacent bystanders never take this attack.
fn ambusher_selected_hit(
    origin: [f64; 3],
    facing: f32,
    selected: i32,
    candidate: (i32, [f64; 3]),
) -> bool {
    candidate.0 == selected && ambusher_can_hit(origin, candidate.1, facing)
}

fn ambusher_sweep(world: World<'_>, mob: Entity<'_>, from: [f64; 3]) {
    let (Some(ai), Some(view)) = (MOB_AI.get(), mob.view()) else {
        return;
    };
    let Some(id) = ai.target(mob).filter(|id| *id != mob.id()) else {
        return;
    };
    let Some((at, _)) = encounter_target(world, id, is_retaliating(world, mob, id), true) else {
        return;
    };
    if ambusher_selected_hit(from, view.head_yaw, id, (id, at)) {
        ai.attack(world, mob, id, AMBUSHER_DAMAGE);
    }
}

/// Both stronghold mobs prioritize retaliation, players, iron golems and
/// snow golems. A provoked living attacker need not be a golem or player.
fn encounter_target(
    world: World<'_>,
    id: i32,
    retaliating: bool,
    ambusher: bool,
) -> Option<([f64; 3], u8)> {
    ENTITIES.get()?.with_entity(world, id, |entity| {
        let view = entity.view()?;
        if entity.flags() & ENTITY_ALIVE == 0
            || view.kind & ENTITY_LIVING == 0
            || (ambusher && MOBS.get().and_then(|mobs| mobs.kind(entity)) == Some(AMBUSHER))
        {
            return None;
        }
        let priority = if view.kind & ENTITY_PLAYER != 0 {
            if !matches!(MOBS.get()?.game_mode(entity), Some(0 | 2)) {
                return None;
            }
            1
        } else {
            match crate::vanilla_type_path(entity.type_id()) {
                "iron_golem" => 2,
                "snow_golem" => 3,
                _ if retaliating => 4,
                _ => return None,
            }
        };
        Some((view.position, if retaliating { 0 } else { priority }))
    })?
}

fn is_retaliating(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    with_chase(world, mob, |chase| chase.retaliation_target == Some(id))
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(origin)) = (MOB_AI.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    let ambusher = MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some(AMBUSHER);
    let old = ai.target(mob);
    let recent = ai.last_hurt_by(mob).filter(|(id, _)| *id != mob.id());
    let (fresh, retained) = with_chase(world, mob, |chase| {
        let fresh = recent.filter(|(_, tick)| chase.retaliation_tick != Some(*tick));
        if let Some((_, tick)) = fresh {
            chase.retaliation_tick = Some(tick);
        }
        let retained = chase.retaliation_target.filter(|id| old == Some(*id));
        (fresh.map(|(id, _)| id), retained)
    });
    let attacker = fresh.or(retained);
    let in_range = |id: i32| {
        let (at, priority) = encounter_target(world, id, attacker == Some(id), ambusher)?;
        let distance = distance_squared(origin.position, at);
        (distance <= FOLLOW_RANGE.powi(2)).then_some((id, priority, distance))
    };
    let current = ai.target(mob).and_then(&in_range);
    if let Some((id, 0, _)) = attacker.and_then(&in_range) {
        with_chase(world, mob, |chase| chase.retaliation_target = Some(id));
        if ai.target(mob) != Some(id) {
            ai.set_target(world, mob, Some(id));
        }
        return;
    }
    with_chase(world, mob, |chase| chase.retaliation_target = None);
    if current.is_some_and(|(_, priority, _)| priority == 1) {
        return;
    }
    let min = origin.position.map(|axis| axis - FOLLOW_RANGE);
    let max = origin.position.map(|axis| axis + FOLLOW_RANGE);
    let nearby = entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    let candidates = nearby.len();
    let mut valid = 0;
    let chosen = nearby
        .into_iter()
        .filter_map(|id| {
            let candidate = in_range(id)?;
            valid += 1;
            Some(candidate)
        })
        .chain(current)
        .min_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        })
        .map(|(id, _, _)| id);
    with_chase(world, mob, |chase| {
        chase.candidates = candidates;
        chase.valid = valid;
    });
    if ai.target(mob) != chosen {
        ai.set_target(world, mob, chosen);
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let ambusher = MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some(AMBUSHER);
    let candidate = ai.target(mob).and_then(|id| {
        let at = encounter_target(world, id, is_retaliating(world, mob, id), ambusher)?.0;
        Some((id, at))
    });
    let position = mob.view().map(|view| view.position);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            position.is_some()
                && (candidate.is_some()
                    || (ambusher
                        && with_chase(world, mob, |state| state.ambusher_attack_frame != 0)))
        }
        goal_phase::START => {
            with_chase(world, mob, |state| {
                if !ambusher {
                    state.ambusher_attack_frame = 0;
                }
                state.repath = 0;
                if let Some((id, _)) = candidate {
                    state.follow_target(id);
                }
            });
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            with_chase(world, mob, |state| {
                state.target = None;
                if !ambusher {
                    state.ambusher_attack_frame = 0;
                }
            });
            false
        }
        goal_phase::TICK => {
            if ambusher && candidate.is_none() {
                // The Java animation finishes even if its target dies or
                // disconnects before impact. A replacement may be acquired
                // without granting a new swing or replaying the old hit.
                ai.stop(mob);
                with_chase(world, mob, |state| {
                    advance_ambusher_attack(state, false);
                });
                return false;
            }
            let (Some((id, at)), Some(from)) = (candidate, position) else {
                return false;
            };
            ai.look_at(mob, at);
            let gap = distance_squared(from, at);
            if ambusher {
                let within_reach = gap < AMBUSHER_START_REACH_SQUARED;
                let (strike, active, started) = with_chase(world, mob, |state| {
                    state.follow_target(id);
                    let was_idle = state.ambusher_attack_frame == 0;
                    let strike = advance_ambusher_attack(state, within_reach);
                    let active = state.ambusher_attack_frame != 0;
                    (strike, active, was_idle && active)
                });
                if started && let Some(effects) = crate::EFFECTS.get() {
                    effects.play_sound(
                        world,
                        from,
                        "minecraft:entity.slime.attack",
                        HOSTILE_SOUND_SOURCE,
                        1.0,
                        1.0,
                    );
                }
                if strike {
                    ambusher_sweep(world, mob, from);
                }
                if !within_reach && !active {
                    if !ai.navigating(mob) {
                        ai.walk_to(mob, at, 3.0);
                    }
                } else {
                    ai.stop(mob);
                }
                return false;
            }
            if gap > REACH_SQUARED {
                let repath = with_chase(world, mob, |state| {
                    state.advance_spiky_attack(false);
                    if state.repath > 0 {
                        state.repath -= 1;
                        false
                    } else {
                        state.repath = 4;
                        true
                    }
                });
                if repath || !ai.navigating(mob) {
                    ai.walk_to(mob, at, 3.0);
                }
                return false;
            }
            ai.stop(mob);
            let ready = with_chase(world, mob, |state| {
                state.follow_target(id);
                state.advance_spiky_attack(true)
            });
            if ready && encounter_target(world, id, is_retaliating(world, mob, id), false).is_some()
            {
                ai.attack(world, mob, id, MELEE_DAMAGE);
            }
            false
        }
        _ => false,
    }
}

fn wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    if ai.target(mob).is_some() {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            let tick = moddedmc_api::tick_count();
            if (tick ^ mob.id() as u64).is_multiple_of(180)
                && let Some(view) = mob.view()
            {
                let x = ((tick.rotate_left(13) ^ mob.id() as u64) % 17) as f64 - 8.0;
                let z = ((tick.rotate_left(29) ^ mob.id() as u64) % 17) as f64 - 8.0;
                with_chase(world, mob, |state| {
                    state.wander =
                        Some([view.position[0] + x, view.position[1], view.position[2] + z]);
                });
                return true;
            }
            false
        }
        goal_phase::CONTINUE => ai.navigating(mob),
        goal_phase::START => {
            if let Some(at) = with_chase(world, mob, |state| state.wander) {
                ai.walk_to(mob, at, 3.0);
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            with_chase(world, mob, |state| state.wander = None);
            false
        }
        _ => false,
    }
}

fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                with_chase(world, mob, |state| {
                    state.target_ticks = state.target_ticks.saturating_add(1)
                });
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        WANDER => wander(phase, world, mob),
        LOOK => {
            if phase == goal_phase::TICK
                && MOB_AI.get().is_some_and(|ai| ai.target(mob).is_none())
                && let Some(view) = mob.view()
            {
                let offset = f64::from(view.yaw).to_radians();
                MOB_AI.get().unwrap().look_at(
                    mob,
                    [
                        view.position[0] - offset.sin() * 3.0,
                        view.position[1] + 0.5,
                        view.position[2] + offset.cos() * 3.0,
                    ],
                );
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        PERSIST => {
            if phase == goal_phase::TICK
                && let Some(mobs) = MOBS.get()
            {
                with_chase(world, mob, |state| {
                    if !state.persistence_done {
                        state.persistence_done = mobs.make_persistent(mob);
                    }
                });
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ if wandering_eye::owns_goal(key) => wandering_eye::goal(phase, key, world, mob),
        _ if warped_fungussus::owns_goal(key) => warped_fungussus::goal(phase, key, world, mob),
        _ if fractured::owns_goal(key) => fractured::goal(phase, key, world, mob),
        _ if flameborn_warrior::owns_goal(key) => flameborn_warrior::goal(phase, key, world, mob),
        _ if fractured_apostle::owns_goal(key) => fractured_apostle::goal(phase, key, world, mob),
        _ if ancient_guardian::owns_goal(key) => ancient_guardian::goal(phase, key, world, mob),
        _ if endersent::owns_goal(key) => endersent::goal(phase, key, world, mob),
        _ if lava_eater::owns_goal(key) => lava_eater::goal(phase, key, world, mob),
        _ if frostbitten_golem::owns_goal(key) => frostbitten_golem::goal(phase, key, world, mob),
        _ if shulker_mimic::owns_goal(key) => shulker_mimic::goal(phase, key, world, mob),
        _ if skeletosaurus::owns_goal(key) => skeletosaurus::goal(phase, key, world, mob),
        _ if hovering_hurricane::owns_goal(key) => hovering_hurricane::goal(phase, key, world, mob),
        _ if crate::stratling::owns_goal(key) => crate::stratling::goal(phase, key, world, mob),
        _ if crate::skeloraptor::owns_goal(key) => crate::skeloraptor::goal(phase, key, world, mob),
        _ if crate::mossy_golem::owns_goal(key) => crate::mossy_golem::goal(phase, key, world, mob),
        _ if dune_sentinel::owns_goal(key) => dune_sentinel::goal(phase, key, world, mob),
        _ if haunted_guard::owns_goal(key) => haunted_guard::goal(phase, key, world, mob),
        _ if haunted_knight::owns_goal(key) => haunted_knight::goal(phase, key, world, mob),
        _ if flameborn_guard::owns_goal(key) => flameborn_guard::goal(phase, key, world, mob),
        _ if crate::companions::owns_goal(key) => crate::companions::goal(phase, world, mob),
        _ => wilds::goal(phase, key, world, mob),
    }
}

pub(crate) fn structure_init(mob: Entity<'_>, nbt: &[u8]) {
    match MOBS.get().and_then(|m| m.kind(mob)) {
        Some(ancient_guardian::ID) => ancient_guardian::spawned_from_structure(mob, nbt),
        Some(endersent::ID) => endersent::spawned_from_structure(mob, nbt),
        Some(lava_eater::ID) => lava_eater::spawned_from_structure(mob, nbt),
        Some(frostbitten_golem::ID) => frostbitten_golem::spawned_from_structure(mob, nbt),
        Some(shulker_mimic::ID) => shulker_mimic::spawned_from_structure(mob, nbt),
        Some(skeletosaurus::ID) => skeletosaurus::spawned_from_structure(mob, nbt),
        Some(haunted_guard::ID) => haunted_guard::spawned_from_structure(mob, nbt),
        Some(haunted_knight::ID) => haunted_knight::spawned_from_structure(mob, nbt),
        _ => {
            if let Ok(fields) = fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(nbt) {
                match fields.get("id") {
                    Some(fastnbt::Value::String(id)) if id == ancient_guardian::ID => {
                        ancient_guardian::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == endersent::ID => {
                        endersent::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == lava_eater::ID => {
                        lava_eater::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == frostbitten_golem::ID => {
                        frostbitten_golem::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == shulker_mimic::ID => {
                        shulker_mimic::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == skeletosaurus::ID => {
                        skeletosaurus::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == haunted_knight::ID => {
                        haunted_knight::spawned_from_structure(mob, nbt)
                    }
                    Some(fastnbt::Value::String(id)) if id == haunted_guard::ID => {
                        haunted_guard::spawned_from_structure(mob, nbt)
                    }
                    _ => {}
                }
            }
        }
    }
}

pub(crate) fn effect_allowed(_: World<'_>, mob: Entity<'_>, _: &str, _: i32, _: u8) -> bool {
    match MOBS.get().and_then(|mobs| mobs.kind(mob)) {
        Some(ancient_guardian::ID) => !ancient_guardian::sleeping(mob),
        Some(endersent::ID) => !endersent::sleeping(mob),
        Some(lava_eater::ID) => !lava_eater::sleeping(mob),
        Some(frostbitten_golem::ID) => !frostbitten_golem::sleeping(mob),
        Some(shulker_mimic::ID) => !shulker_mimic::sleeping(mob),
        Some(skeletosaurus::ID) => !skeletosaurus::sleeping(mob),
        _ => true,
    }
}

pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    // The SDK registers one callback trampoline for the entire mod. Dispatch
    // by persisted mob identity; registering a second Rust function for
    // Ambusher previously silently reused Spiky Bug's fall-only immunity.
    match MOBS.get().and_then(|mobs| mobs.kind(mob)) {
        Some(AMBUSHER) => ambusher_hurt(damage),
        Some(wilds::CHORUSLING | wilds::BOMBER) => wilds::damage_allowed(
            MOBS.get()
                .and_then(|mobs| mobs.kind(mob))
                .unwrap_or_default(),
            damage,
        ),
        Some(SPIKY_BUG) => damage != "minecraft:fall",
        Some(wandering_eye::ID) => wandering_eye::damage_allowed(damage),
        Some(warped_fungussus::ID) => warped_fungussus::damage_allowed(damage),
        Some(fractured::ID) => fractured::damage_allowed(damage),
        Some(flameborn_warrior::ID) => flameborn_warrior::damage_allowed(damage),
        Some(fractured_apostle::ID) => fractured_apostle::damage_allowed(damage),
        Some(ancient_guardian::ID) => ancient_guardian::damage_allowed(world, mob, damage, amount),
        Some(endersent::ID) => endersent::damage_allowed(world, mob, damage),
        Some(lava_eater::ID) => lava_eater::damage_allowed(world, mob, damage),
        Some(frostbitten_golem::ID) => frostbitten_golem::damage_allowed(world, mob, damage),
        Some(shulker_mimic::ID) => shulker_mimic::damage_allowed(mob, damage),
        Some(skeletosaurus::ID) => skeletosaurus::damage_allowed(world, mob, damage),
        Some(crate::companions::MOSSY_GOLEM) => crate::mossy_golem::damage_allowed(world, damage),
        Some(dune_sentinel::ID) => dune_sentinel::damage_allowed(damage),
        Some(haunted_guard::ID) => haunted_guard::damage_allowed(damage),
        Some(haunted_knight::ID) => haunted_knight::damage_allowed(world, mob),
        Some(flameborn_guard::ID) => flameborn_guard::damage_allowed(world, mob, damage, amount),
        _ => true,
    }
}

fn ambusher_hurt(kind: &str) -> bool {
    // Released default allows projectile immunity (arrows), fall immunity,
    // and trident immunity. Other damage sources still reach the mob.
    !matches!(
        kind,
        "minecraft:fall" | "minecraft:trident" | "minecraft:arrow"
    )
}

fn death(world: World<'_>, mob: Entity<'_>) {
    CHASE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entries
        .remove(&(world.dimension_id().unwrap_or_default(), mob.id()));
}

fn ambusher_death(world: World<'_>, mob: Entity<'_>) {
    let position = mob.view().map(|view| view.position);
    death(world, mob);
    // The released die() spawns exactly three live Spiky Bugs at the death
    // location. These are separate saved entities, not a particle substitute.
    if let (Some(mobs), Some(at)) = (MOBS.get(), position) {
        for _ in 0..3 {
            if let Some(id) = mobs.spawn(world, SPIKY_BUG, at)
                && let Some(entities) = ENTITIES.get()
            {
                entities.with_entity(world, id, |bug| mobs.make_persistent(bug));
            }
        }
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: SPIKY_BUG,
            carrier: "minecraft:silverfish",
            attributes: &[
                ("minecraft:max_health", 7.0),
                ("minecraft:knockback_resistance", 0.1),
                ("minecraft:follow_range", FOLLOW_RANGE),
                ("minecraft:armor", 6.0),
                ("minecraft:movement_speed", 0.105),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 3.0),
            ],
        },
    )?;
    mobs.on_death(registry, SPIKY_BUG, death)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: AMBUSHER,
            // Stock-client visual/physics carrier. Its AI and combat are native,
            // not the spider's built-in goals; proprietary skin is unavailable.
            carrier: "minecraft:spider",
            attributes: &[
                ("minecraft:max_health", 50.0),
                ("minecraft:knockback_resistance", 0.5),
                ("minecraft:follow_range", FOLLOW_RANGE),
                ("minecraft:armor", 6.0),
                ("minecraft:movement_speed", 0.1),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 8.0),
            ],
        },
    )?;
    mobs.on_death(registry, AMBUSHER, ambusher_death)?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.on_goal(goal)?;
    ancient_guardian::register(registry)?;
    ai.on_hurt(registry, ancient_guardian::ID, hurt)?;
    endersent::register(registry)?;
    ai.on_hurt(registry, endersent::ID, hurt)?;
    lava_eater::register(registry)?;
    ai.on_hurt(registry, lava_eater::ID, hurt)?;
    frostbitten_golem::register(registry)?;
    ai.on_hurt(registry, frostbitten_golem::ID, hurt)?;
    shulker_mimic::register(registry)?;
    ai.on_hurt(registry, shulker_mimic::ID, hurt)?;
    skeletosaurus::register(registry)?;
    hovering_hurricane::register(registry)?;
    crate::stratling::register(registry)?;
    wilds::register(registry)?;
    wandering_eye::register(registry)?;
    warped_fungussus::register(registry)?;
    fractured::register(registry)?;
    flameborn_warrior::register(registry)?;
    fractured_apostle::register(registry)?;
    dune_sentinel::register(registry)?;
    haunted_guard::register(registry)?;
    haunted_knight::register(registry)?;
    flameborn_guard::register(registry)?;
    ai.replace_goals(registry, SPIKY_BUG)?;
    ai.on_hurt(registry, SPIKY_BUG, hurt)?;
    ai.replace_goals(registry, AMBUSHER)?;
    ai.on_hurt(registry, AMBUSHER, hurt)?;
    ai.on_hurt(registry, wilds::CHORUSLING, hurt)?;
    ai.on_hurt(registry, wilds::BOMBER, hurt)?;
    ai.on_hurt(registry, wandering_eye::ID, hurt)?;
    ai.on_hurt(registry, warped_fungussus::ID, hurt)?;
    ai.on_hurt(registry, fractured::ID, hurt)?;
    ai.on_hurt(registry, flameborn_warrior::ID, hurt)?;
    ai.on_hurt(registry, fractured_apostle::ID, hurt)?;
    ai.on_hurt(registry, dune_sentinel::ID, hurt)?;
    ai.on_hurt(registry, haunted_guard::ID, hurt)?;
    ai.on_hurt(registry, haunted_knight::ID, hurt)?;
    ai.on_hurt(registry, flameborn_guard::ID, hurt)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 2, goal_control::MOVE),
        (LOOK, 3, goal_control::LOOK),
        (PERSIST, 0, 0),
    ] {
        for kind in [SPIKY_BUG, AMBUSHER] {
            ai.add_goal(
                registry,
                &Goal {
                    kind,
                    key,
                    priority,
                    controls,
                },
            )?;
        }
    }
    COMMANDS.get().ok_or(missing)?.add(
        registry,
        "legendary",
        "Operator commands for Legendary Monsters native encounters",
        2,
        &[
            Node {
                parent: None,
                name: "spiky",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(0),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(1),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(2),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(3),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(SPAWN_COMMAND),
            },
            Node {
                parent: Some(0),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(5),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(6),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(7),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "ambusher",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(9),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(10),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(11),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(12),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(AMBUSHER_SPAWN_COMMAND),
            },
            Node {
                parent: Some(9),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(14),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(15),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(16),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(AMBUSHER_FIND_COMMAND),
            },
            // Existing node indices 0..17 are stable for dedicated probes.
            Node {
                parent: None,
                name: "bomber",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(18),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(19),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(20),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(21),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(BOMBER_SPAWN_COMMAND),
            },
            Node {
                parent: Some(18),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(23),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(24),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(25),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(BOMBER_FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "chorusling",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(27),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(28),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(29),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(30),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(CHORUSLING_SPAWN_COMMAND),
            },
            Node {
                parent: Some(27),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(32),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(33),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(34),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(CHORUSLING_FIND_COMMAND),
            },
            // Optional area search is reserved for native-spawn validation.
            // Existing four-coordinate find commands and node indices remain
            // unchanged; only the two wild mobs have area variants.
            Node {
                parent: Some(26),
                name: "radius",
                argument: Argument::Integer { min: 1, max: 128 },
                tag: Some(BOMBER_AREA_FIND_COMMAND),
            },
            Node {
                parent: Some(35),
                name: "radius",
                argument: Argument::Integer { min: 1, max: 128 },
                tag: Some(CHORUSLING_AREA_FIND_COMMAND),
            },
            // Space Station native encounter; append-only nodes preserve all
            // existing command indices and the 4-species diagnostic grammar.
            Node {
                parent: None,
                name: "eye",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(38),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(39),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(40),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(41),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(WANDERING_EYE_SPAWN_COMMAND),
            },
            Node {
                parent: Some(38),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(43),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(44),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(45),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(WANDERING_EYE_FIND_COMMAND),
            },
            // Sixth native monster; keep all previous node indices fixed.
            Node {
                parent: None,
                name: "fungus",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(47),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(48),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(49),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(50),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(WARPED_FUNGUSSUS_SPAWN_COMMAND),
            },
            Node {
                parent: Some(47),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(52),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(53),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(54),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(WARPED_FUNGUSSUS_FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "fractured",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(56),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(57),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(58),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(59),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FRACTURED_SPAWN_COMMAND),
            },
            Node {
                parent: Some(56),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(61),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(62),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(63),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FRACTURED_FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "flameborn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(65),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(66),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(67),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(68),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FLAMEBORN_WARRIOR_SPAWN_COMMAND),
            },
            Node {
                parent: Some(65),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(70),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(71),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(72),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FLAMEBORN_WARRIOR_FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "apostle",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(74),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(75),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(76),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(77),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FRACTURED_APOSTLE_SPAWN_COMMAND),
            },
            Node {
                parent: Some(74),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(79),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(80),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(81),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FRACTURED_APOSTLE_FIND_COMMAND),
            },
            // Ninth native encounter. Append-only indices preserve every
            // established operator command and existing test fixture.
            Node {
                parent: None,
                name: "dune",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(83),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(84),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(85),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(86),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(DUNE_SENTINEL_SPAWN_COMMAND),
            },
            Node {
                parent: Some(83),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(88),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(89),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(90),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(DUNE_SENTINEL_FIND_COMMAND),
            },
            // Collapsed Kingdom Haunted Guard; append all nodes so existing
            // scripted operator probes keep their stable indices.
            Node {
                parent: None,
                name: "guard",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(92),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(93),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(94),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(95),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(HAUNTED_GUARD_SPAWN_COMMAND),
            },
            Node {
                parent: Some(92),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(97),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(98),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(99),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(HAUNTED_GUARD_FIND_COMMAND),
            },
            Node {
                parent: None,
                name: "knight",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(101),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(102),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(103),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(104),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(HAUNTED_KNIGHT_SPAWN_COMMAND),
            },
            Node {
                parent: Some(101),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(106),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(107),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(108),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(HAUNTED_KNIGHT_FIND_COMMAND),
            },
            // Flameborn Guard has no source spawn egg; keep operator probes
            // available without inventing a new player-facing item.
            Node {
                parent: None,
                name: "flameborn-guard",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(110),
                name: "spawn",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(111),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(112),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(113),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FLAMEBORN_GUARD_SPAWN_COMMAND),
            },
            Node {
                parent: Some(110),
                name: "find",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(115),
                name: "x",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: None,
            },
            Node {
                parent: Some(116),
                name: "y",
                argument: Argument::Integer { min: -64, max: 512 },
                tag: None,
            },
            Node {
                parent: Some(117),
                name: "z",
                argument: Argument::Integer {
                    min: -30_000_000,
                    max: 30_000_000,
                },
                tag: Some(FLAMEBORN_GUARD_FIND_COMMAND),
            },
        ],
    )?;
    Ok(())
}

pub fn command(tag: u64, command: Command<'_>) -> i32 {
    let (Some(commands), Some(content), Some(mobs), Some(entities), Some(ai)) = (
        COMMANDS.get(),
        CONTENT.get(),
        MOBS.get(),
        ENTITIES.get(),
        MOB_AI.get(),
    ) else {
        return 0;
    };
    let (Some(x), Some(y), Some(z), Some(world)) = (
        commands.integer(&command, "x"),
        commands.integer(&command, "y"),
        commands.integer(&command, "z"),
        content.command_world(&command),
    ) else {
        return 0;
    };
    let at = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
    match tag {
        SPAWN_COMMAND
        | AMBUSHER_SPAWN_COMMAND
        | BOMBER_SPAWN_COMMAND
        | CHORUSLING_SPAWN_COMMAND
        | WANDERING_EYE_SPAWN_COMMAND
        | WARPED_FUNGUSSUS_SPAWN_COMMAND
        | FRACTURED_SPAWN_COMMAND
        | FLAMEBORN_WARRIOR_SPAWN_COMMAND
        | FRACTURED_APOSTLE_SPAWN_COMMAND
        | DUNE_SENTINEL_SPAWN_COMMAND
        | HAUNTED_GUARD_SPAWN_COMMAND
        | HAUNTED_KNIGHT_SPAWN_COMMAND
        | FLAMEBORN_GUARD_SPAWN_COMMAND => {
            let (kind, label) = match tag {
                AMBUSHER_SPAWN_COMMAND => (AMBUSHER, "Ambusher"),
                BOMBER_SPAWN_COMMAND => (wilds::BOMBER, "Bomber"),
                CHORUSLING_SPAWN_COMMAND => (wilds::CHORUSLING, "Chorusling"),
                WANDERING_EYE_SPAWN_COMMAND => (wandering_eye::ID, "Wandering Eye"),
                WARPED_FUNGUSSUS_SPAWN_COMMAND => (warped_fungussus::ID, "Warped Fungussus"),
                FRACTURED_SPAWN_COMMAND => (fractured::ID, "Fractured"),
                FLAMEBORN_WARRIOR_SPAWN_COMMAND => (flameborn_warrior::ID, "Flameborn Warrior"),
                FRACTURED_APOSTLE_SPAWN_COMMAND => (fractured_apostle::ID, "Fractured Apostle"),
                DUNE_SENTINEL_SPAWN_COMMAND => (dune_sentinel::ID, "Dune Sentinel"),
                HAUNTED_GUARD_SPAWN_COMMAND => (haunted_guard::ID, "Haunted Guard"),
                HAUNTED_KNIGHT_SPAWN_COMMAND => (haunted_knight::ID, "Haunted Knight"),
                FLAMEBORN_GUARD_SPAWN_COMMAND => (flameborn_guard::ID, "Flameborn Guard"),
                _ => (SPIKY_BUG, "Spiky Bug"),
            };
            let Some(id) = mobs.spawn(world, kind, at) else {
                command.reply("Legendary native encounter spawn failed (destination must be loaded and valid)");
                return 0;
            };
            entities.with_entity(world, id, |mob| {
                mobs.make_persistent(mob);
            });
            command.reply(&format!("{label} spawned: id={id}, kind={kind}"));
            1
        }
        FIND_COMMAND
        | AMBUSHER_FIND_COMMAND
        | BOMBER_FIND_COMMAND
        | CHORUSLING_FIND_COMMAND
        | BOMBER_AREA_FIND_COMMAND
        | CHORUSLING_AREA_FIND_COMMAND
        | WANDERING_EYE_FIND_COMMAND
        | WARPED_FUNGUSSUS_FIND_COMMAND
        | FRACTURED_FIND_COMMAND
        | FLAMEBORN_WARRIOR_FIND_COMMAND
        | FRACTURED_APOSTLE_FIND_COMMAND
        | DUNE_SENTINEL_FIND_COMMAND
        | HAUNTED_GUARD_FIND_COMMAND
        | HAUNTED_KNIGHT_FIND_COMMAND
        | FLAMEBORN_GUARD_FIND_COMMAND => {
            let (kind, label) = match tag {
                AMBUSHER_FIND_COMMAND => (AMBUSHER, "Ambusher"),
                BOMBER_FIND_COMMAND | BOMBER_AREA_FIND_COMMAND => (wilds::BOMBER, "Bomber"),
                CHORUSLING_FIND_COMMAND | CHORUSLING_AREA_FIND_COMMAND => {
                    (wilds::CHORUSLING, "Chorusling")
                }
                WANDERING_EYE_FIND_COMMAND => (wandering_eye::ID, "Wandering Eye"),
                WARPED_FUNGUSSUS_FIND_COMMAND => (warped_fungussus::ID, "Warped Fungussus"),
                FRACTURED_FIND_COMMAND => (fractured::ID, "Fractured"),
                FLAMEBORN_WARRIOR_FIND_COMMAND => (flameborn_warrior::ID, "Flameborn Warrior"),
                FRACTURED_APOSTLE_FIND_COMMAND => (fractured_apostle::ID, "Fractured Apostle"),
                DUNE_SENTINEL_FIND_COMMAND => (dune_sentinel::ID, "Dune Sentinel"),
                HAUNTED_GUARD_FIND_COMMAND => (haunted_guard::ID, "Haunted Guard"),
                HAUNTED_KNIGHT_FIND_COMMAND => (haunted_knight::ID, "Haunted Knight"),
                FLAMEBORN_GUARD_FIND_COMMAND => (flameborn_guard::ID, "Flameborn Guard"),
                _ => (SPIKY_BUG, "Spiky Bug"),
            };
            let radius = if tag == BOMBER_AREA_FIND_COMMAND || tag == CHORUSLING_AREA_FIND_COMMAND {
                f64::from(
                    commands
                        .integer(&command, "radius")
                        .unwrap_or(12)
                        .clamp(1, 128),
                )
            } else {
                12.0
            };
            let min = at.map(|coordinate| coordinate - radius);
            let max = at.map(|coordinate| coordinate + radius);
            let mut found = Vec::new();
            for id in entities.entities_matching(
                world,
                min,
                max,
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                if let Some(record) = entities.with_entity(world, id, |entity| {
                    (mobs.kind(entity) == Some(kind)).then(|| {
                        let (health, max) = mobs.health(entity).unwrap_or((0.0, 0.0));
                        let probe = if kind == SPIKY_BUG || kind == AMBUSHER {
                            with_chase(world, entity, |chase| (chase.target_ticks, chase.candidates, chase.valid))
                        } else {
                            (0, 0, 0)
                        };
                        format!("id={id} health={health:.1}/{max:.1} target={:?} state={:?} target_ticks={} candidates={} valid={}",
                            ai.target(entity), mobs.state(entity), probe.0, probe.1, probe.2)
                    })
                }).flatten() {
                    found.push(record);
                }
            }
            found.sort();
            command.reply(&format!(
                "{label} found {}: {}",
                found.len(),
                found.join("; ")
            ));
            found.len() as i32
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_attack_reach_and_timing() {
        assert_eq!(REACH_SQUARED, 3.5 * 2.5);
        assert_eq!(ATTACK_DELAY * 2, 16);
        assert_eq!(MELEE_DAMAGE, 3.0);
        assert!(distance_squared([0.0; 3], [2.0, 0.0, 2.0]) <= REACH_SQUARED);
        assert!(distance_squared([0.0; 3], [3.0, 0.0, 3.0]) > REACH_SQUARED);
    }

    #[test]
    fn spiky_attack_exact_intervals_and_restored_windup() {
        let mut state = Chase::spiky_from_state(&[]);
        let mut strikes = Vec::new();
        for tick in 1..=50 {
            if state.advance_spiky_attack(true) {
                strikes.push(tick);
            }
            // Simulate unloading and restoring every tick. Target IDs are
            // deliberately excluded from the durable six-byte state.
            state.target = Some(42);
            state = Chase::spiky_from_state(&state.spiky_saved_state());
            assert_eq!(state.target, None);
        }
        assert_eq!(strikes, vec![9, 25, 41]);
        assert!(!state.advance_spiky_attack(false));
        assert_eq!(state.countdown, 16);
        assert_eq!(Chase::spiky_from_state(b"LMSB\x01\xff").countdown, 8);
        for _ in 0..16 {
            assert!(!state.advance_spiky_attack(true));
        }
        assert!(state.advance_spiky_attack(true));
    }

    #[test]
    fn ambusher_source_arc_height_reach_and_attack_cooldown() {
        assert_eq!(AMBUSHER_START_REACH_SQUARED, 12.25);
        assert_eq!(AMBUSHER_DAMAGE, 8.0);
        assert!(ambusher_can_hit([0.0; 3], [0.0, 0.0, 3.0], 0.0));
        assert!(!ambusher_can_hit([0.0; 3], [0.0, 0.0, -3.0], 0.0));
        assert!(!ambusher_can_hit([0.0; 3], [0.0, 4.0, 3.0], 0.0));
        assert!(!ambusher_can_hit([0.0; 3], [0.0, 0.0, 5.0], 0.0));
    }

    #[test]
    fn ambusher_animation_strikes_exactly_once_at_frame_eight() {
        let mut state = Chase::default();
        let mut strikes = Vec::new();
        for tick in 1..=90 {
            if advance_ambusher_attack(&mut state, true) {
                strikes.push(tick);
            }
        }
        assert_eq!(strikes, vec![8, 23, 38, 53, 68, 83]);
    }

    #[test]
    fn ambusher_cannot_restart_attack_during_recovery_or_without_target_in_reach() {
        let mut state = Chase::default();
        for _ in 0..15 {
            advance_ambusher_attack(&mut state, true);
        }
        state.ambusher_recovery = AMBUSHER_LEGACY_RECOVERY;
        for _ in 0..48 {
            assert!(!advance_ambusher_attack(&mut state, true));
        }
        assert_eq!(state.ambusher_attack_frame, 0);
        assert_eq!(state.ambusher_recovery, 0);
        assert!(!advance_ambusher_attack(&mut state, false));
        assert!(!advance_ambusher_attack(&mut state, true));
        assert_eq!(state.ambusher_attack_frame, 1);
    }

    #[test]
    fn ambusher_cooldown_roundtrips_without_persisting_transient_target_ids() {
        let chase = Chase {
            target: Some(491),
            retaliation_tick: Some(1234),
            retaliation_target: Some(491),
            ambusher_attack_frame: 9,
            ambusher_recovery: 36,
            target_ticks: 400,
            ..Chase::default()
        };
        let bytes = chase.saved_state();
        assert_eq!(bytes.len(), 7);
        let loaded = Chase::from_state(&bytes);
        assert_eq!(loaded.ambusher_attack_frame, 9);
        assert_eq!(loaded.ambusher_recovery, 36);
        assert_eq!(loaded.target, None);
        assert_eq!(loaded.retaliation_tick, None);
        assert_eq!(loaded.retaliation_target, None);
        assert_eq!(loaded.target_ticks, 0);
        assert_eq!(
            Chase::from_state(b"unknown").saved_state(),
            Chase::default().saved_state()
        );
        assert_eq!(
            Chase::from_state(b"LMCH\x01\x20\xff").ambusher_attack_frame,
            0
        );
    }

    #[test]
    fn restored_ambusher_animation_survives_new_target_identity() {
        let mut ongoing = Chase {
            ambusher_attack_frame: 6,
            ambusher_recovery: 40,
            target: Some(900),
            ..Chase::default()
        };
        let mut restored = Chase::from_state(&ongoing.saved_state());
        assert_eq!(restored.target, None);
        restored.follow_target(23);
        assert_eq!(restored.ambusher_attack_frame, 6);
        assert_eq!(restored.ambusher_recovery, 40);
        assert!(!advance_ambusher_attack(&mut restored, true));
        assert!(advance_ambusher_attack(&mut restored, true));
        // The source retains its animation when the target changes; impact
        // uses the current target, never the old runtime entity ID.
        ongoing.follow_target(900);
        assert_eq!(ongoing.ambusher_attack_frame, 6);
        ongoing.follow_target(901);
        assert_eq!(ongoing.ambusher_attack_frame, 6);
        assert_eq!(ongoing.ambusher_recovery, 40);
    }

    #[test]
    fn dimension_isolation_survives_expiration_of_unloaded_encounters() {
        let mut cache = ChaseCache::default();
        cache.entries.insert(
            ("minecraft:overworld", 42),
            ChaseEntry {
                state: Chase::default(),
                last_seen: 0,
                uuid: Some([1; 16]),
            },
        );
        cache.entries.insert(
            ("minecraft:the_nether", 42),
            ChaseEntry {
                state: Chase::default(),
                last_seen: CHASE_IDLE_TICKS - 1,
                uuid: Some([2; 16]),
            },
        );
        cache.cleanup(CHASE_IDLE_TICKS);
        assert!(!cache.entries.contains_key(&("minecraft:overworld", 42)));
        assert!(cache.entries.contains_key(&("minecraft:the_nether", 42)));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.next_cleanup, CHASE_IDLE_TICKS + CHASE_CLEANUP_TICKS);
        // Repeated callbacks during the same cleanup window do no extra scans.
        cache.cleanup(CHASE_IDLE_TICKS + 1);
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn ambusher_sweep_hits_only_current_target_and_skips_bystanders() {
        assert!(ambusher_selected_hit(
            [0.0; 3],
            0.0,
            101,
            (101, [0.0, 0.0, 2.0])
        ));
        assert!(!ambusher_selected_hit(
            [0.0; 3],
            0.0,
            101,
            (102, [1.5, 0.0, 2.5])
        ));
        assert!(!ambusher_selected_hit(
            [0.0; 3],
            0.0,
            103,
            (103, [0.0, 0.0, -2.0])
        ));
        assert!(!ambusher_selected_hit(
            [0.0; 3],
            0.0,
            104,
            (104, [0.0, 4.0, 1.0])
        ));
        assert!(!ambusher_selected_hit(
            [0.0; 3],
            0.0,
            105,
            (105, [0.0, 0.0, 4.1])
        ));
    }
}
