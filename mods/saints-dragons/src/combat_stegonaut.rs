//! StegonautGroundCombatBehaviour, StegonautTargetingBehaviour and the tame buff aura.
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{Entity, EntityChange, SET_BODY_YAW, SET_MOTION, SET_YAW},
    mob_ai::{Goal, goal_control, goal_phase},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, abilities, eggs, flight, hunger, taming};

const KIND: &str = "saintsdragons:stegonaut";
const DATA: &str = "saintsdragons:stegonaut_combat";
pub const TARGET: u64 = 140;
pub const FIGHT: u64 = 141;
pub const AURA: u64 = 142;
pub const PACK: u64 = 143;
mod pack;
pub(crate) use pack::follow as pack_follow;
const FOLLOW: f64 = 32.0;
const CADENCE: i32 = 26;
const SIT_DATA: &str = "saintsdragons:stegonaut_sit";
const SIT_TICKS: u8 = 38;

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct SitTransition {
    progress: u8,
    remaining: u8,
    down: bool,
}

impl SitTransition {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(SIT_DATA)
            .and_then(|data| fastnbt::from_bytes(&data).ok())
            .unwrap_or_default()
    }

    fn tick(&mut self, ordered: bool, mounted: bool, sleeping: Option<&str>) {
        if mounted {
            *self = Self::default();
            return;
        }
        if let Some(clip) = sleeping {
            // The sleep component owns its animations while the dragon is asleep.
            match clip {
                "sit_down" => self.progress = (self.progress + 1).min(SIT_TICKS),
                "sit_up" => self.progress = self.progress.saturating_sub(1),
                _ => self.progress = SIT_TICKS,
            }
            self.remaining = 0;
            return;
        }
        self.remaining = self.remaining.saturating_sub(1);
        if ordered {
            if (self.progress == 0 || (self.remaining > 0 && !self.down))
                && !(self.remaining > 0 && self.down)
            {
                self.down = true;
                self.remaining = SIT_TICKS;
            }
            self.progress = (self.progress + 1).min(SIT_TICKS);
        } else if self.progress > 0 {
            if (self.progress == SIT_TICKS || (self.remaining > 0 && self.down))
                && !(self.remaining > 0 && !self.down)
            {
                self.down = false;
                self.remaining = SIT_TICKS;
            }
            self.progress -= 1;
        }
    }

    fn clip(self, ordered: bool) -> Option<&'static str> {
        if self.remaining > 0 {
            Some(if self.down { "sit_down" } else { "sit_up" })
        } else {
            ordered.then_some("sit")
        }
    }
}

pub(crate) fn sitting_transition(mob: Entity<'_>) -> bool {
    SitTransition::load(mob).remaining > 0
}

pub(crate) fn clear_sit(mob: Entity<'_>) {
    if let Ok(bytes) = fastnbt::to_bytes(&SitTransition::default()) {
        mob.set_data(SIT_DATA, &bytes);
    }
}

pub(crate) fn sit_tick(mob: Entity<'_>) -> Option<&'static str> {
    let mut sit = SitTransition::load(mob);
    let before = sit;
    let ordered = taming::order_name(mob) == "stay";
    let mounted = MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let sleeping = crate::roost::sleep_clip(mob.id());
    sit.tick(ordered, mounted, sleeping);
    if sit != before
        && let Ok(bytes) = fastnbt::to_bytes(&sit)
    {
        mob.set_data(SIT_DATA, &bytes);
    }
    sit.clip(ordered)
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct State {
    attack: i32,
    age: i32,
    mounted_rider: Option<i32>,
    cooldown: i32,
    bite_cooldown: i32,
    chin_cooldown: i32,
    last_hurt: Option<i32>,
    player_poll: i32,
    raid_poll: i32,
    parent: Option<[i32; 4]>,
    poll: i32,
}

impl State {
    fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }
    fn save(self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(&self) {
            mob.set_data(DATA, &bytes);
        }
    }
}

pub fn debug_snapshot(mob: Entity<'_>) -> serde_json::Value {
    let s = State::load(mob);
    let r = RiderState::load(mob);
    serde_json::json!({
        "ability":match s.attack { 1=>Some("bite"),2=>Some("chin_slam"),_=>None },
        "age":s.age,"riderAbility":r.clip(),
        "cooldowns":{"bite":s.bite_cooldown,"chin_slam":s.chin_cooldown,"rider_melee":r.melee,"eating":r.eating_cd,"slam":r.slam_cd,"flex":r.flex_cd},
        "cadence":s.cooldown,"decision":s.poll
    })
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (FIGHT, 1, goal_control::MOVE | goal_control::LOOK),
        (AURA, 0, 0),
        (PACK, 2, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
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

fn stegonaut(entity: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.kind(entity)) == Some(KIND)
}

fn enemy(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    abilities::enemy(world, mob, target)
        && !stegonaut(target)
        && !taming::owner(mob).is_some_and(|owner| taming::owner(target) == Some(owner))
}

fn can_fight(mob: Entity<'_>) -> bool {
    crate::senses::free(mob) && !sitting_transition(mob)
}

fn player_target_allowed(tamed: bool, aggressive: bool, attacker: bool, current: bool) -> bool {
    tamed || aggressive || attacker || current
}

fn follow_range(mob: Entity<'_>) -> f64 {
    mob.attribute_value("minecraft:follow_range")
        .unwrap_or(FOLLOW)
        .max(16.0)
}

fn retention_range(mob: Entity<'_>) -> f64 {
    if crate::senses::ground_target_priority(mob) == 3 {
        72.0
    } else {
        follow_range(mob)
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    flight::offset(a, b)
        .iter()
        .map(|v| v * v)
        .sum::<f64>()
        .sqrt()
}

// Both the protectable-baby and pack-assist queries enumerate every nearby
// Stegonaut before applying the existing caller's eligibility rules.
// The qualified scope is the two targeting calls in this parent module.
fn nearby_candidates(
    min: [f64; 3],
    max: [f64; 3],
    radius: f64,
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    query(
        min.map(|v| v - radius),
        max.map(|v| v + radius),
        source,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
}

// The child pack module retains its original bounded query until separately
// reviewed for its leader, capacity and follow-suppression behavior.
fn nearby(world: World<'_>, mob: Entity<'_>, radius: f64) -> Vec<i32> {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return Vec::new();
    };
    entities.entities_in(
        world,
        body.min.map(|v| v - radius),
        body.max.map(|v| v + radius),
        mob.id(),
    )
}

fn complete_nearby(world: World<'_>, mob: Entity<'_>, radius: f64) -> Vec<i32> {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return Vec::new();
    };
    nearby_candidates(
        body.min,
        body.max,
        radius,
        mob.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
    )
}

fn usable(world: World<'_>, mob: Entity<'_>, id: i32, range: f64) -> bool {
    let (Some(entities), Some(view)) = (ENTITIES.get(), mob.view()) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            enemy(world, mob, target)
                && (!target
                    .view()
                    .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_PLAYER != 0)
                    || player_target_allowed(
                        taming::is_tamed(mob),
                        crate::dragon_config::aggressive_wild(KIND),
                        MOB_AI
                            .get()
                            .and_then(|ai| ai.last_hurt_by(mob))
                            .is_some_and(|(attacker, _)| attacker == id),
                        MOB_AI.get().and_then(|ai| ai.target(mob)) == Some(id),
                    ))
                && target
                    .view()
                    .is_some_and(|v| distance(v.position, view.position) <= range)
        })
        .unwrap_or(false)
}

/// Migrate the old Stegonaut-only parent field into the common assigned-parent link.
pub(crate) fn take_legacy_parent(mob: Entity<'_>) -> Option<[u8; 16]> {
    let mut state = State::load(mob);
    let words = state.parent.take()?;
    let mut bytes = [0; 16];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    state.save(mob);
    Some(bytes)
}

/// Find the newest attacker of a juvenile assigned to this female.
fn baby_threat(world: World<'_>, mob: Entity<'_>) -> (bool, Option<i32>) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return (false, None);
    };
    if eggs::is_juvenile(mob) || !crate::appearance::Appearance::is_female(mob) {
        return (false, None);
    }
    let Some(mother) = mobs.uuid(mob) else {
        return (false, None);
    };
    let mut protecting = false;
    let mut newest: Option<(i32, i64)> = None;
    for id in complete_nearby(world, mob, 16.0) {
        let result = entities
            .with_entity(world, id, |baby| {
                (stegonaut(baby)
                    && eggs::is_juvenile(baby)
                    && baby.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                    && crate::family::mother(world, baby) == Some(mother))
                .then(|| crate::family::last_damager(world, baby))
            })
            .flatten();
        if let Some(threat) = result {
            protecting = true;
            if let Some((attacker, timestamp)) = threat
                && newest.is_none_or(|(_, old)| timestamp > old)
                && usable(world, mob, attacker, FOLLOW)
            {
                newest = Some((attacker, timestamp));
            }
        }
    }
    (protecting, newest.map(|(id, _)| id))
}

// The original chooses the first usable target, not just the first present
// one. It applies the pack-assist distance only after that selection.
fn first_usable_pack_target(
    target: Option<i32>,
    attacker: Option<i32>,
    mut valid: impl FnMut(i32) -> bool,
    in_range: impl FnOnce(i32) -> bool,
) -> Option<i32> {
    let selected = [target, attacker]
        .into_iter()
        .flatten()
        .find(|&id| valid(id))?;
    in_range(selected).then_some(selected)
}

/// Retaliation, owner defense, baby protection and compatible packmates' combat targets.
/// Recognized active raiders are the lowest-priority defensive target.
pub fn targeting(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    let mut state = State::load(mob);
    let old = state;
    if !can_fight(mob) {
        crate::senses::set_combat_target(ai, world, mob, None);
        if state != old {
            state.save(mob);
        }
        return false;
    }
    let (protecting, threat) = baby_threat(world, mob);
    if protecting {
        if let Some(id) = threat {
            crate::senses::choose_ground_target(world, mob, id, 0, true, state.attack != 0);
        } else if ai.target(mob).is_some() {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        if state != old {
            state.save(mob);
        }
        return false;
    }
    if let Some(id) = ai.target(mob)
        && !usable(world, mob, id, retention_range(mob))
    {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    let valid = |id| usable(world, mob, id, f64::INFINITY);
    let self_hurt = ai.last_hurt_by(mob);
    let mut chosen = None;
    if let Some(id) = crate::senses::owner_target(world, mob, true, valid) {
        chosen = Some((id, 1, true));
    }
    if chosen.is_none() {
        chosen = crate::senses::owner_attack(world, mob, valid).map(|id| (id, 2, true));
    }
    if chosen.is_none() && state.poll <= 0 {
        state.poll = 20 + crate::ai::random(20) as i32;
        if pack::participates(mob) {
            let leader = pack::leader(mob).and_then(|uuid| MOBS.get()?.by_uuid(world, &uuid));
            let candidates = leader.into_iter().chain(complete_nearby(world, mob, 48.0));
            for other_id in candidates {
                let pair = entities
                    .with_entity(world, other_id, |other| {
                        if !pack::participates(other) || other.id() == mob.id() {
                            return None;
                        }
                        Some((ai.target(other), ai.last_hurt_by(other).map(|(id, _)| id)))
                    })
                    .flatten();
                let Some((target, attacker)) = pair else {
                    continue;
                };
                let range = if Some(other_id) == leader {
                    f64::INFINITY
                } else {
                    36.0
                };
                let threat = first_usable_pack_target(target, attacker, valid, |id| {
                    usable(world, mob, id, range)
                });
                if let Some(id) = threat {
                    chosen = Some((id, 3, false));
                    break;
                }
            }
        }
    } else {
        state.poll -= 1;
    }
    if chosen.is_none()
        && let Some((id, stamp)) = self_hurt
        && state.last_hurt != Some(stamp)
        && valid(id)
    {
        state.last_hurt = Some(stamp);
        chosen = Some((id, 4, true));
    }
    if chosen.is_none() {
        if state.player_poll <= 0 {
            state.player_poll = 10;
            if !taming::is_tamed(mob) && crate::dragon_config::aggressive_wild(KIND) {
                chosen =
                    crate::senses::recognized_player(world, mob, valid).map(|id| (id, 5, false));
            }
        } else {
            state.player_poll -= 1;
        }
    }
    if chosen.is_none() {
        if state.raid_poll <= 0 {
            state.raid_poll = 10;
            chosen = crate::senses::recognized_raider(world, mob, valid).map(|id| (id, 6, false));
        } else {
            state.raid_poll -= 1;
        }
    }
    if let Some((id, priority, immediate)) = chosen {
        let immediate =
            immediate || (priority == 3 && priority < crate::senses::ground_target_priority(mob));
        crate::senses::choose_ground_target(world, mob, id, priority, immediate, state.attack != 0);
    }
    if state != old {
        state.save(mob);
    }
    false
}

fn attack_range(wet: bool) -> f64 {
    if wet { 6.0 } else { 3.4 }
}

fn attack_spec(attack: i32) -> (i32, f32, f64, f64, &'static str) {
    if attack == 1 {
        (
            21,
            crate::dragon_config::damage("stegonaut", "bite", 5.0),
            0.25,
            0.06,
            "bite",
        )
    } else {
        (
            17,
            crate::dragon_config::damage("stegonaut", "chin_slam", 8.0) + 4.0,
            0.3,
            0.14,
            "chin_slam",
        )
    }
}

fn choose_attack(bite_cooldown: i32, chin_cooldown: i32, roll: bool) -> i32 {
    match (bite_cooldown == 0, chin_cooldown == 0) {
        (true, true) => {
            if roll {
                1
            } else {
                2
            }
        }
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 0,
    }
}

fn finish_attack(state: &mut State) {
    match state.attack {
        1 => state.bite_cooldown = 16,
        2 => state.chin_cooldown = 18,
        _ => {}
    }
    state.attack = 0;
    state.age = 0;
    state.mounted_rider = None;
}

fn interrupt_mounted_melee(state: &mut State, rider: Option<i32>) -> bool {
    if state.attack != 0 && state.mounted_rider.is_some() && state.mounted_rider != rider {
        finish_attack(state);
        return true;
    }
    false
}

fn clear_sight(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let Some(from) = mob
        .view()
        .zip(mob.eye_height())
        .map(|(v, eye)| flight::add(v.position, [0.0, eye, 0.0]))
    else {
        return false;
    };
    let to = ENTITIES.get().and_then(|entities| {
        entities
            .with_entity(world, id, |target| {
                target
                    .view()
                    .zip(target.eye_height())
                    .map(|(v, eye)| flight::add(v.position, [0.0, eye, 0.0]))
            })
            .flatten()
    });
    to.is_some_and(|to| {
        world
            .raycast(from, to, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}

fn play(world: World<'_>, mob: Entity<'_>, attack: i32) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let sound = if cfg!(feature = "original-assets") {
            if attack == 1 {
                "saintsdragons:stegonaut_bite"
            } else {
                "saintsdragons:stegonaut_chin_slam"
            }
        } else {
            "minecraft:entity.ravager.attack"
        };
        let pitch = if eggs::is_juvenile(mob) { 1.6 } else { 1.0 };
        if cfg!(feature = "original-assets") {
            crate::audio::moving(world, mob, sound, 1.0, pitch);
        } else {
            effects.play_sound(world, view.position, sound, SOUND_NEUTRAL, 1.0, pitch);
        }
    }
}

pub fn clip(mob: Entity<'_>) -> Option<&'static str> {
    if let Some(clip) = RiderState::load(mob).clip() {
        return Some(clip);
    }
    let attack = State::load(mob).attack;
    (attack != 0).then(|| attack_spec(attack).4)
}

/// Mounted forward sweeps use attackability and alliance, not AI prey rules.
fn melee_target_allowed(
    mounted: bool,
    attackable: bool,
    allied: bool,
    ai_eligible: impl FnOnce() -> bool,
) -> bool {
    attackable && !allied && (mounted || ai_eligible())
}

/// Both Java AI abilities hit their current valid target at tick 13, with no second range check.
fn melee_target(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, mounted: bool) -> bool {
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING};
    target.id() != mob.id()
        && target.flags() & ENTITY_ALIVE != 0
        && target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        && melee_target_allowed(
            mounted,
            target.is_attackable() == Some(true),
            abilities::impact_ally(world, mob, target),
            || {
                MOBS.get().and_then(|mobs| mobs.kind(target)) != Some(crate::ivy::KIND)
                    && !eggs::is_juvenile(mob)
                    && enemy(world, mob, target)
            },
        )
}

fn hit(world: World<'_>, mob: Entity<'_>, id: i32, attack: i32, mounted: bool) {
    let (Some(ai), Some(entities), Some(view)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    entities.with_entity(world, id, |target| {
        if !melee_target(world, mob, target, mounted) {
            return;
        }
        let (_, damage, push, lift, _) = attack_spec(attack);
        let damage = damage * hunger::melee_multiplier(mob);
        if target
            .hurt_by(mob.id(), "minecraft:mob_attack", damage)
            .is_none()
        {
            ai.attack(world, mob, id, damage);
        }
        if let Some(target_view) = target.view() {
            let yaw = f64::from(view.yaw).to_radians();
            let pitch = f64::from(view.pitch).to_radians();
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion: flight::add(
                    target_view.motion,
                    [
                        -yaw.sin() * pitch.cos() * push,
                        lift,
                        yaw.cos() * pitch.cos() * push,
                    ],
                ),
                ..EntityChange::default()
            });
        }
    });
}

pub fn fight(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(entities), Some(view), Some(body)) =
        (MOB_AI.get(), ENTITIES.get(), mob.view(), mob.body())
    else {
        return false;
    };
    let mut state = State::load(mob);
    let target = ai
        .target(mob)
        .filter(|&id| usable(world, mob, id, retention_range(mob)));
    let active = can_fight(mob) && !crate::breed::wants_mate(world, mob) && target.is_some();
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => return active,
        goal_phase::STOP => {
            state.cooldown = 0;
            state.save(mob);
            ai.stop(mob);
        }
        goal_phase::TICK => {
            let old = state;
            state.cooldown = (state.cooldown - 1).max(0);
            if state.attack != 0 {
                ai.stop(mob);
            } else if RiderState::load(mob).action == 0
                && let Some(id) = target
            {
                let Some((at, other)) = entities
                    .with_entity(world, id, |e| Some((e.view()?, e.body()?)))
                    .flatten()
                else {
                    return false;
                };
                let wet = wet(world, mob);
                let radii = (body.max[0] - body.min[0] + other.max[0] - other.min[0]) * 0.5;
                let gap = distance(view.position, at.position) - radii;
                let delta = flight::offset(at.position, view.position);
                let yaw = delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0;
                ai.look_at(mob, [at.position[0], other.max[1], at.position[2]]);
                let turn = (yaw - view.yaw + 180.0).rem_euclid(360.0) - 180.0;
                let turned = view.yaw + turn.clamp(-12.0, 12.0);
                mob.change(&EntityChange {
                    mask: SET_YAW | SET_BODY_YAW,
                    yaw: turned,
                    body_yaw: turned,
                    ..EntityChange::default()
                });
                let (anchor, anchor_width) = crate::swim_route::ground_anchor(
                    world,
                    id,
                    at.position,
                    other.max[0] - other.min[0],
                );
                let movement_gap = distance(view.position, anchor)
                    - (body.max[0] - body.min[0] + anchor_width) * 0.5;
                if movement_gap > 3.4 {
                    if !crate::swim_route::chase(world, mob, view, anchor, 0.12)
                        && (!ai.navigating(mob) || moddedmc_api::tick_count().is_multiple_of(5))
                    {
                        ai.walk_to(mob, anchor, 1.25);
                    }
                } else {
                    ai.stop(mob);
                }
                if state.cooldown == 0 && gap <= attack_range(wet) && clear_sight(world, mob, id) {
                    state.attack = choose_attack(
                        state.bite_cooldown,
                        state.chin_cooldown,
                        crate::ai::random(2) == 0,
                    );
                    if state.attack != 0 {
                        state.age = 0;
                        state.cooldown = CADENCE;
                        play(world, mob, state.attack);
                        ai.stop(mob);
                    }
                }
            }
            if old != state {
                state.save(mob);
            }
        }
        _ => {}
    }
    false
}

const RIDER_DATA: &str = "saintsdragons:stegonaut_rider";
const EATING: i32 = 3;
const SHOOT: i32 = 4;
const CANCEL: i32 = 5;
const SLAM: i32 = 6;
const SLAM2: i32 = 7;
const FLEX: i32 = 8;

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct RiderState {
    action: i32,
    age: i32,
    melee: i32,
    eating_cd: i32,
    slam_cd: i32,
    slam_lock: u8,
    flex_cd: i32,
    released: bool,
    chain: bool,
    accelerating: bool,
    ground_state: u8,
    jump_held: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    jump_charge_started: Option<i64>,
    jump_tracking: Option<JumpAnimation>,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
struct JumpAnimation {
    launch_wait: u8,
    airborne: u8,
    falling: u8,
    landed: u8,
}

impl JumpAnimation {
    fn tick(&mut self, grounded: bool, vertical: f64) -> bool {
        if self.landed > 0 {
            self.landed -= 1;
            return self.landed > 0;
        }
        if !grounded {
            self.airborne = self.airborne.saturating_add(1);
            if vertical <= 0.0 {
                self.falling = self.falling.saturating_add(1);
            }
        } else if self.airborne >= 2 {
            self.landed = 9; // 0.4167 seconds in the release landing clip.
        } else if self.airborne != 0 {
            return false;
        } else {
            self.launch_wait += 1;
        }
        self.launch_wait <= 8
    }

    fn clip(&self) -> Option<&'static str> {
        if self.landed > 0 {
            Some("jump_landed")
        } else if self.falling <= 3 {
            Some("jump")
        } else {
            None
        }
    }
}

impl RiderState {
    fn released_jump(
        &mut self,
        held: bool,
        eligible: bool,
        packet: Option<i32>,
        time: i64,
    ) -> Option<i32> {
        let pressed = held && !self.jump_held;
        self.jump_held = held;
        if !eligible {
            self.jump_charge_started = None;
            return None;
        }
        if let Some(power) = packet {
            self.jump_charge_started = None;
            return Some(power);
        }
        // Like Atroxiia, estimate the vanilla charge for the ravager carrier.
        if pressed {
            self.jump_charge_started = Some(time);
        }
        if held {
            return None;
        }
        let started = self.jump_charge_started.take()?;
        let ticks = time.saturating_sub(started).saturating_sub(1).max(0);
        Some(if ticks < 10 {
            (ticks * 10) as i32
        } else {
            (80 + 20 / (ticks - 9)) as i32
        })
    }

    fn load(mob: Entity<'_>) -> Self {
        mob.data(RIDER_DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(RIDER_DATA, &bytes);
        }
    }
    fn clip(&self) -> Option<&'static str> {
        if let Some(clip) = self.jump_tracking.as_ref().and_then(JumpAnimation::clip) {
            return Some(clip);
        }
        match self.action {
            1 | 2 => Some(attack_spec(self.action).4),
            EATING if self.age >= 29 => Some("ground_eating_hold"),
            EATING => Some("ground_eating"),
            SHOOT => Some("ground_eating_shoot"),
            CANCEL => Some("ground_eating_cancel"),
            SLAM => Some("ground_slam"),
            SLAM2 => Some("ground_slam2"),
            FLEX => Some("flex"),
            _ => None,
        }
    }
    fn begin(&mut self, action: i32) {
        self.action = action;
        self.age = 0;
        self.released = false;
        self.chain = false;
        if matches!(action, SLAM | SLAM2) {
            self.slam_lock = 3;
        }
    }
    fn release_eating(&mut self) {
        self.begin(if self.age >= 29 { SHOOT } else { CANCEL });
    }
    fn finish(&mut self) {
        match self.action {
            EATING | SHOOT | CANCEL => self.eating_cd = 30,
            SLAM | SLAM2 => self.slam_cd = 60,
            _ => {}
        }
        self.begin(0);
    }

    fn chain_slam(&self) -> bool {
        !self.released || self.chain
    }

    fn slam_locked(&self) -> bool {
        self.slam_lock != 0 || matches!(self.action, SLAM | SLAM2)
    }

    fn advance_slam(&mut self) -> SlamEvent {
        self.slam_lock = 3;
        self.age += 1;
        match (self.action, self.age) {
            (SLAM, 18) => SlamEvent::HitFirst,
            (SLAM, 23..) if self.chain_slam() => {
                self.begin(SLAM2);
                SlamEvent::BeginSecond
            }
            (SLAM, 23..) => {
                self.finish();
                SlamEvent::None
            }
            (SLAM2, 25..) => {
                self.finish();
                SlamEvent::HitSecond
            }
            _ => SlamEvent::None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SlamEvent {
    None,
    HitFirst,
    BeginSecond,
    HitSecond,
}

fn look(yaw: f32, pitch: f32) -> [f64; 3] {
    let y = f64::from(yaw).to_radians();
    let p = f64::from(pitch).to_radians();
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn scale(a: [f64; 3], n: f64) -> [f64; 3] {
    a.map(|v| v * n)
}

fn normalized(a: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let len = flight::length_squared(a).sqrt();
    if len < 1e-4 {
        fallback
    } else {
        scale(a, 1.0 / len)
    }
}

pub(crate) fn wet(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.water_contact()
        .map(|(water, _, _)| water)
        .unwrap_or_else(|| {
            mob.view().is_some_and(|v| {
                world
                    .fluid_id(flight::cell(v.position))
                    .is_some_and(|id| id.ends_with("water"))
            })
        })
}

fn rider_sound(world: World<'_>, mob: Entity<'_>, name: &str, volume: f32) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        let id = if cfg!(feature = "original-assets") {
            format!("saintsdragons:stegonaut_{name}")
        } else {
            "minecraft:entity.ravager.roar".into()
        };
        let pitch = if eggs::is_juvenile(mob) { 1.6 } else { 1.0 };
        if cfg!(feature = "original-assets") && name.starts_with("ground_eating") {
            crate::audio::moving(world, mob, &id, volume, pitch);
        } else {
            let (position, source) = if matches!(name, "slam" | "slam2") {
                let p = view.position.map(|v| v.floor() + 0.5);
                (p, 5) // SoundSource.HOSTILE
            } else {
                (view.position, SOUND_NEUTRAL)
            };
            effects.play_sound(world, position, &id, source, volume, pitch);
        }
    }
}

/// Stegonaut's release binding uses attack, G/H hold and X mode selection.
pub fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    use moddedmc_api::player_actions::{ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED};
    if !taming::is_owner(mob, player)
        || eggs::is_juvenile(mob)
        || mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0
        || !MOBS
            .get()
            .is_some_and(|m| m.passengers(mob).first() == Some(&player.id()))
    {
        return;
    }
    let mut s = RiderState::load(mob);
    let old = s.clone();
    let key = action.strip_prefix("saintsdragons:").unwrap_or(action);
    if key == "accelerate" {
        s.accelerating = phase == ACTION_PRESSED || phase == ACTION_HELD;
    } else if key == "ability_tertiary" && phase == ACTION_RELEASED && s.action == EATING {
        s.release_eating();
    } else if key == "ability_secondary" && s.action == SLAM {
        if phase == ACTION_RELEASED {
            s.released = true;
        }
        if phase == ACTION_PRESSED {
            s.chain = true;
        }
    } else if phase == ACTION_PRESSED
        && s.action == 0
        && !s.slam_locked()
        && State::load(mob).attack == 0
    {
        match key {
            "toggle_melee" => s.melee = 1 - s.melee,
            "moddedmc:mounted_attack" => {
                let mut combat = State::load(mob);
                let attack = if s.melee == 0 { 1 } else { 2 };
                if (attack == 1 && combat.bite_cooldown == 0)
                    || (attack == 2 && combat.chin_cooldown == 0)
                {
                    combat.attack = attack;
                    combat.age = 0;
                    combat.mounted_rider = Some(player.id());
                    combat.save(mob);
                    play(world, mob, attack);
                }
            }
            "ability_tertiary" if s.eating_cd == 0 && !wet(world, mob) => {
                s.begin(EATING);
                rider_sound(world, mob, "ground_eating", 1.0);
            }
            "ability_secondary" if s.slam_cd == 0 && !wet(world, mob) => {
                s.begin(SLAM);
                rider_sound(world, mob, "slam", 1.35);
            }
            "flex"
                if s.flex_cd == 0
                    && !wet(world, mob)
                    && mob.view().is_some_and(|v| v.on_ground)
                    && crate::roost::sleep_clip(mob.id()).is_none()
                    && !sitting_transition(mob)
                    && taming::order_name(mob) != "stay" =>
            {
                s.begin(FLEX);
                s.flex_cd = 160;
                if let Some(ai) = MOB_AI.get() {
                    ai.stop(mob);
                }
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0; 3],
                    ..EntityChange::default()
                });
                crate::audio::stegonaut_flex(world, mob);
            }
            _ => {}
        }
    }
    if s != old {
        s.save(mob);
    }
}

/// Ground-only movement from StegonautRiderController.
pub fn ride(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) {
    use moddedmc_api::{
        entities::SET_HEAD_YAW,
        mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    };
    let (Some(mobs), Some(view), Some(r), Some(body)) =
        (MOBS.get(), mob.view(), rider.view(), rider.body())
    else {
        return;
    };
    let mut s = RiderState::load(mob);
    let old = s.clone();
    let keys = mobs.player_input(rider).unwrap_or(0);
    let jumping = keys & PLAYER_INPUT_JUMP != 0;
    let in_water = wet(world, mob);
    // Pumpkin sets on_ground on downward vertical collision, including entity
    // collisions. It already covers Java's onGround() || verticalCollisionBelow.
    let grounded = view.on_ground;
    if in_water
        || s.jump_tracking
            .as_mut()
            .is_some_and(|jump| !jump.tick(grounded, view.motion[1]))
    {
        s.jump_tracking = None;
    }
    let locked = s.slam_locked() || s.action == FLEX;
    let accelerating = s.accelerating || keys & PLAYER_INPUT_SPRINT != 0;
    let speed = if accelerating { 0.25 } else { 0.1 }
        * hunger::speed_multiplier(taming::happiness(mob).unwrap_or(100));
    let turn = (r.yaw - view.yaw + 180.0).rem_euclid(360.0) - 180.0;
    let yaw = if locked {
        view.yaw
    } else {
        view.yaw + turn * 0.28
    };
    let f = look(yaw, 0.0);
    let right = [f[2], 0.0, -f[0]];
    let [strafe, forward] = ground_input(body.input[0], body.input[2], locked);
    s.ground_state = rider_ground_state(body.input[0], body.input[2], locked, accelerating);
    let speed = speed * 2.15;
    let mut motion = flight::add(scale(f, forward * speed), scale(right, strafe * speed));
    motion[1] = view.motion[1];
    let can_jump = !locked
        && s.action == 0
        && grounded
        && !in_water
        && !eggs::is_juvenile(mob)
        && taming::order_name(mob) != "stay"
        && State::load(mob).attack == 0;
    let power = s.released_jump(
        jumping,
        can_jump,
        mobs.take_riding_jump(mob, rider),
        moddedmc_api::tick_count() as i64,
    );
    if locked {
        motion = [0.0; 3];
    } else if let Some(power) = power {
        motion = jump_motion(motion, f, forward, power, 1.0, 0.0);
        s.jump_tracking = Some(JumpAnimation::default());
    }
    mob.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
    mob.set_pitch(0.0);
    mob.reset_fall_distance();
    rider.reset_fall_distance();
    if let Some(ai) = MOB_AI.get() {
        crate::senses::set_combat_target(ai, world, mob, None);
    }
    if s != old {
        s.save(mob);
    }
}

fn rider_ground_state(strafe: f64, forward: f64, locked: bool, accelerating: bool) -> u8 {
    let deadzone = |value: f64| if value.abs() > 0.02 { value.abs() } else { 0.0 };
    if locked || deadzone(strafe) + deadzone(forward) <= 0.05 {
        0
    } else if accelerating {
        2
    } else {
        1
    }
}

fn ground_animation(state: u8) -> &'static str {
    match state {
        2 => "run",
        1 => "walk",
        _ => "idle",
    }
}

pub(crate) fn ground_clip(mob: Entity<'_>, moving: bool) -> &'static str {
    let mounted = MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
    let state = if mounted {
        RiderState::load(mob).ground_state
    } else if moving {
        if MOB_AI.get().is_some_and(|ai| ai.target(mob).is_some()) {
            2
        } else {
            1
        }
    } else {
        0
    };
    ground_animation(state)
}

fn ground_input(strafe: f64, forward: f64, locked: bool) -> [f64; 2] {
    if locked {
        return [0.0; 2];
    }
    let strafe = (strafe * 0.5).clamp(-1.0, 1.0);
    let forward = (forward * if forward < 0.0 { 0.45 } else { 0.9 }).clamp(-1.0, 1.0);
    let magnitude = strafe.hypot(forward).max(1.0);
    [strafe / magnitude, forward / magnitude]
}

// RideableGroundDragon.executeRiderJump and StegonautStatProfile.
fn jump_motion(
    mut motion: [f64; 3],
    facing: [f64; 3],
    forward: f64,
    power: i32,
    block_jump_factor: f64,
    jump_boost: f64,
) -> [f64; 3] {
    let charge = if power >= 90 {
        1.0
    } else {
        f64::from(0.4_f32 + 0.4_f32 * power.max(0) as f32 / 90.0)
    };
    if forward > 0.0 {
        motion = flight::add(motion, scale(facing, 0.7 * charge));
    }
    motion[1] = 0.75 * charge * block_jump_factor + jump_boost;
    motion
}

/// DragonMeleeGeometry's mounted sweep uses the rider's view, dragon dimensions
/// and closest point of each target box rather than the autonomous AI target.
fn sweep_spec(attack: i32) -> (f64, f64, f64, f64) {
    if attack == 1 {
        (4.0, 4.0, 80.0, 4.0 * 0.35)
    } else {
        (5.0, 4.5, 95.0, 5.0 * 0.4)
    }
}

fn sweep_horizontal(aim: [f64; 3], yaw: f32) -> [f64; 3] {
    let horizontal = [aim[0], 0.0, aim[2]];
    if flight::length_squared(horizontal) < 1e-6 {
        look(yaw, 0.0)
    } else {
        normalized(horizontal, look(yaw, 0.0))
    }
}

fn sweep_distance(attack: i32, aim: [f64; 3], delta: [f64; 3]) -> Option<f64> {
    let (range, inflate, angle, close) = sweep_spec(attack);
    let dist = flight::length_squared(delta).sqrt();
    let dot: f64 = normalized(delta, aim)
        .iter()
        .zip(aim)
        .map(|(a, b)| a * b)
        .sum();
    (dist <= range + inflate
        && (dist <= close
            || (dot > 0.0 && (dot >= angle.to_radians().cos() || dist < range * 0.35))))
        .then_some(dist)
}

// DragonMeleeGeometry enumerates every living entity in the forward sweep.
fn mounted_sweep_candidates(
    min: [f64; 3],
    max: [f64; 3],
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    query(min, max, source, moddedmc_api::abi::ENTITY_NON_LIVING)
}

fn rider_melee(world: World<'_>, mob: Entity<'_>, aim: [f64; 3], attack: i32) {
    let (Some(entities), Some(v), Some(b)) = (ENTITIES.get(), mob.view(), mob.body()) else {
        return;
    };
    let (range, inflate, _, _) = sweep_spec(attack);
    let horizontal = sweep_horizontal(aim, v.yaw);
    let origin = flight::add(
        [
            v.position[0],
            v.position[1] + (b.max[1] - b.min[1]) * 0.52,
            v.position[2],
        ],
        scale(horizontal, (b.max[0] - b.min[0]) * 0.35),
    );
    let end = flight::add(origin, scale(aim, range));
    let min = std::array::from_fn(|i| origin[i].min(end[i]) - inflate);
    let max = std::array::from_fn(|i| origin[i].max(end[i]) + inflate);
    let mut targets = Vec::new();
    for id in mounted_sweep_candidates(min, max, mob.id(), |lo, hi, except, exclude| {
        entities.entities_matching(world, lo, hi, except, exclude)
    }) {
        let dist = entities
            .with_entity(world, id, |target| {
                if !melee_target(world, mob, target, true) {
                    return None;
                }
                let tb = target.body()?;
                let nearest = std::array::from_fn(|i| origin[i].clamp(tb.min[i], tb.max[i]));
                sweep_distance(attack, aim, flight::offset(nearest, origin))
            })
            .flatten();
        if let Some(dist) = dist {
            targets.push((dist, id));
        }
    }
    targets.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, id) in targets {
        hit(world, mob, id, attack, true);
    }
}

fn slam_impulse(delta: [f64; 3], facing: [f64; 3], push: f64, lift: f64) -> [f64; 3] {
    let horizontal = [delta[0], 0.0, delta[2]];
    let direction = if flight::length_squared(horizontal) < 1e-4 {
        normalized(facing, [0.0, 0.0, 1.0])
    } else {
        normalized(horizontal, facing)
    };
    [direction[0] * push, lift, direction[2] * push]
}

fn slam_target(world: World<'_>, mob: Entity<'_>, rider: Option<i32>, target: Entity<'_>) -> bool {
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING};
    target.id() != mob.id()
        && rider != Some(target.id())
        && target.flags() & ENTITY_ALIVE != 0
        && target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        && target.is_attackable().unwrap_or(true)
        && !abilities::impact_ally(world, mob, target)
}

fn slam_pillars(position: [f64; 3], yaw: f32) -> [([f64; 3], [f64; 3]); 16] {
    let f = look(yaw, 0.0);
    let right = [-f[2], 0.0, f[0]];
    let directions = [f, scale(f, -1.0), right, scale(right, -1.0)];
    std::array::from_fn(|i| {
        let dir = directions[i % 4];
        let mut at = flight::add(position, scale(dir, 4.5 * (i / 4 + 1) as f64));
        at[1] = (position[1] - 0.05).floor() + 1.0;
        (at, dir)
    })
}

fn slam(world: World<'_>, mob: Entity<'_>, second: bool) {
    if let Some(effects) = EFFECTS.get() {
        crate::config::screen_shake(
            effects,
            world,
            mob.id(),
            24.0,
            if second { 1.35 } else { 0.75 },
            if second { 10 } else { 6 },
            0.18,
        );
    }
    let (Some(entities), Some(v), Some(b)) = (ENTITIES.get(), mob.view(), mob.body()) else {
        return;
    };
    let (radius, height, damage, push, lift) = if second {
        (
            20.0,
            6.0,
            crate::dragon_config::damage("stegonaut", "ground_slam2", 25.0),
            crate::dragon_config::extra("stegonaut", "ground_slam2_knockback", 1.8),
            0.5,
        )
    } else {
        (
            10.0,
            3.0,
            crate::dragon_config::damage("stegonaut", "ground_slam", 20.0),
            crate::dragon_config::extra("stegonaut", "ground_slam_knockback", 1.35),
            0.38,
        )
    };
    let ext = [radius, height, radius];
    let min = std::array::from_fn(|i| b.min[i] - ext[i]);
    let max = std::array::from_fn(|i| b.max[i] + ext[i]);
    let rider = MOBS.get().and_then(|m| m.passengers(mob).first().copied());
    let damage = damage * hunger::melee_multiplier(mob);
    let facing = look(v.yaw, v.pitch);
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |target| {
            if slam_target(world, mob, rider, target)
                && let Some(t) = target.view()
                && distance(v.position, t.position) <= radius
            {
                target.hurt_by(mob.id(), "minecraft:mob_attack", damage);
                let impulse =
                    slam_impulse(flight::offset(t.position, v.position), facing, push, lift);
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: flight::add(t.motion, impulse),
                    ..Default::default()
                });
            }
        });
    }
    if second {
        let damage = crate::dragon_config::damage("stegonaut", "ground_slam_pillar", 10.0)
            * hunger::melee_multiplier(mob);
        let knockback =
            crate::dragon_config::extra("stegonaut", "ground_slam_pillar_knockback", 0.9);
        for (position, dir) in slam_pillars(v.position, v.yaw) {
            crate::pillars::amethyst(world, mob, position, dir, damage, knockback);
        }
        crate::vfx::volitans_impact_ground(world, [v.position[0], b.min[1], v.position[2]], v.yaw);
    }
    crate::particles::stegonaut_slam(world, v.position, b.min[1], second);
}

fn eating_aim(
    rider: Option<[f64; 3]>,
    target: Option<([f64; 3], [f64; 3])>,
    origin: [f64; 3],
    facing: [f64; 3],
) -> [f64; 3] {
    if let Some(rider) = rider.filter(|v| flight::length_squared(*v) > 1e-6) {
        return normalized(rider, facing);
    }
    if let Some((eye, motion)) = target {
        let direction = flight::offset(flight::add(eye, scale(motion, 0.55)), origin);
        if flight::length_squared(direction) > 1e-6 {
            return normalized(direction, facing);
        }
    }
    normalized(facing, [0.0, 0.0, 1.0])
}

fn shoot_chunk(world: World<'_>, mob: Entity<'_>, rider: Option<[f64; 3]>) {
    let (Some(v), Some(b)) = (mob.view(), mob.body()) else {
        return;
    };
    let origin = flight::add(v.position, [0.0, (b.max[1] - b.min[1]) * 0.8, 0.0]);
    let target = MOB_AI.get().and_then(|ai| ai.target(mob)).and_then(|id| {
        ENTITIES
            .get()?
            .with_entity(world, id, |target| {
                let view = target.view()?;
                Some((
                    flight::add(view.position, [0.0, target.eye_height()?, 0.0]),
                    view.motion,
                ))
            })
            .flatten()
    });
    let aim = eating_aim(rider, target, origin, look(v.yaw, v.pitch));
    crate::effect_actors::ground_chunk::launch(world, mob, origin, aim);
}

fn eating_tick(world: World<'_>, mob: Entity<'_>, s: &mut RiderState, aim: Option<[f64; 3]>) {
    if mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 || wet(world, mob) {
        s.finish();
        return;
    }
    s.age += 1;
    match s.action {
        CANCEL => {
            rider_sound(world, mob, "ground_eating_cancel", 1.0);
            s.finish();
        }
        SHOOT => {
            if s.age == 1 {
                rider_sound(world, mob, "ground_eating_shoot", 1.0);
            }
            if s.age >= 18 {
                shoot_chunk(world, mob, aim);
                s.finish();
            }
        }
        _ => {}
    }
}

fn rider_tick(world: World<'_>, mob: Entity<'_>) {
    let mut s = RiderState::load(mob);
    let old = s.clone();
    s.eating_cd = (s.eating_cd - 1).max(0);
    s.slam_cd = (s.slam_cd - 1).max(0);
    s.slam_lock = s.slam_lock.saturating_sub(1);
    s.flex_cd = (s.flex_cd - 1).max(0);
    let rider_aim = MOBS
        .get()
        .and_then(|mobs| mobs.passengers(mob).first().copied())
        .and_then(|id| {
            ENTITIES
                .get()?
                .with_entity(world, id, |r| {
                    if !taming::is_owner(mob, r) {
                        return None;
                    }
                    r.view().map(|v| look(v.yaw, v.pitch))
                })
                .flatten()
        });
    if rider_aim.is_none() {
        // RideableDragonBase.removePassenger ends the active ability and clears the lock.
        if s.action != 0 {
            s.finish();
        }
        s.slam_lock = 0;
        s.accelerating = false;
        s.ground_state = 0;
        s.jump_held = false;
        s.jump_charge_started = None;
        s.jump_tracking = None;
    } else if matches!(s.action, EATING | SHOOT | CANCEL) {
        eating_tick(world, mob, &mut s, rider_aim);
    } else if matches!(s.action, SLAM | SLAM2) {
        if mob.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
            s.finish();
        } else {
            match s.advance_slam() {
                SlamEvent::HitFirst => slam(world, mob, false),
                SlamEvent::BeginSecond => rider_sound(world, mob, "slam2", 1.75),
                SlamEvent::HitSecond => slam(world, mob, true),
                SlamEvent::None => {}
            }
        }
    } else if let Some(aim) = rider_aim {
        let previous_age = s.age;
        s.age += i32::from(s.action != 0);
        match s.action {
            1 | 2 => {
                if melee_hit_tick(previous_age) {
                    rider_melee(world, mob, aim, s.action);
                }
                if s.age >= attack_spec(s.action).0 {
                    let mut combat = State::load(mob);
                    combat.attack = s.action;
                    finish_attack(&mut combat);
                    combat.save(mob);
                    s.finish();
                }
            }
            FLEX if s.age >= 100 => s.finish(),
            _ => {}
        }
    }
    if s != old {
        s.save(mob);
    }
}

/// The inherited combat manager advances melee even when its movement goal stops.
fn melee_hit_tick(age: i32) -> bool {
    age == 13
}

fn melee_tick(world: World<'_>, mob: Entity<'_>) {
    let mut state = State::load(mob);
    let old = state;
    state.bite_cooldown = (state.bite_cooldown - 1).max(0);
    state.chin_cooldown = (state.chin_cooldown - 1).max(0);
    if state.attack == 0 {
        if state != old {
            state.save(mob);
        }
        return;
    }
    let rider = MOBS
        .get()
        .and_then(|mobs| mobs.passengers(mob).first().copied());
    // RideableDragonBase force-ends the active ability when its rider leaves.
    if interrupt_mounted_melee(&mut state, rider) {
        state.save(mob);
        return;
    }
    if melee_hit_tick(state.age) {
        let aim = rider.and_then(|id| {
            ENTITIES
                .get()?
                .with_entity(world, id, |r| r.view().map(|v| look(v.yaw, v.pitch)))
                .flatten()
        });
        if let Some(aim) = aim {
            rider_melee(world, mob, aim, state.attack);
        } else if let Some(id) = MOB_AI.get().and_then(|ai| ai.target(mob)) {
            hit(world, mob, id, state.attack, false);
        }
    }
    state.age += 1;
    if state.age >= attack_spec(state.attack).0 {
        finish_attack(&mut state);
    }
    state.save(mob);
}

type Uuid = [u8; 16];
type AuraKey = (&'static str, Uuid);
const BUFF_RANGE: f64 = 8.0;
const BUFF_INTERVAL: u8 = 20;
const BUFF_DURATION: i32 = 40;

// Java's aura queries visit every entity in the inflated source box.
fn aura_nearby(world: World<'_>, source: Entity<'_>, radius: f64) -> Vec<i32> {
    use moddedmc_api::entities::{ENTITY_HANGING, ENTITY_PUSH_IGNORED};
    let (Some(entities), Some(body)) = (ENTITIES.get(), source.body()) else {
        return Vec::new();
    };
    entities.entities_matching(
        world,
        body.min.map(|v| v - radius),
        body.max.map(|v| v + radius),
        source.id(),
        ENTITY_HANGING | ENTITY_PUSH_IGNORED,
    )
}

#[derive(Default)]
struct AuraState {
    ticks: u8,
    targets: HashSet<Uuid>,
}

impl AuraState {
    fn tick(&mut self) -> bool {
        self.ticks += 1;
        if self.ticks < BUFF_INTERVAL {
            return false;
        }
        self.ticks = 0;
        true
    }
}

type AuraTargets = HashMap<AuraKey, AuraState>;
static AURA_TARGETS: std::sync::LazyLock<Mutex<AuraTargets>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_AURA_TARGETS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PORTABLE_TARGETS: std::sync::LazyLock<Mutex<HashMap<&'static str, HashSet<Uuid>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_PORTABLE_TARGETS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn replace_targets(key: AuraKey, current: HashSet<Uuid>) -> Vec<Uuid> {
    let mut tracked = AURA_TARGETS.lock().unwrap_or_else(PoisonError::into_inner);
    HAS_AURA_TARGETS.store(true, std::sync::atomic::Ordering::Relaxed);
    let state = tracked.entry(key).or_default();
    let previous = std::mem::replace(&mut state.targets, current);
    previous.difference(&state.targets).copied().collect()
}

fn clear_aura(world: World<'_>, key: AuraKey) {
    let previous = {
        let mut tracked = AURA_TARGETS.lock().unwrap_or_else(PoisonError::into_inner);
        let previous = tracked.remove(&key);
        if tracked.is_empty() {
            HAS_AURA_TARGETS.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        previous
    };
    if let Some(state) = previous {
        remove_buffs(world, state.targets);
    }
}

fn clear_missing(world: World<'_>, key: AuraKey, current: HashSet<Uuid>) {
    let missing = replace_targets(key, current);
    remove_buffs(world, missing);
}

fn remove_buffs(world: World<'_>, missing: impl IntoIterator<Item = Uuid>) {
    if let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) {
        for uuid in missing {
            if let Some(id) = mobs.by_uuid(world, &uuid) {
                entities.with_entity(world, id, |target| {
                    target.remove_effect("minecraft:resistance");
                    target.remove_effect("minecraft:absorption");
                });
            }
        }
    }
}

const BINDER: &str = "saintsdragons:stegonaut_binder";

pub(crate) fn bound_binder(nbt: &[u8]) -> bool {
    use fastnbt::Value;
    let Ok(stack) = fastnbt::from_bytes::<HashMap<String, Value>>(nbt) else {
        return false;
    };
    // Recheck the ID in the snapshot in case the slot changed since the ID query.
    if stack.get("id") != Some(&Value::String(BINDER.into())) {
        return false;
    }
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(custom)) = components.get("minecraft:custom_data") else {
        return false;
    };
    custom.get("IsBound") == Some(&Value::Byte(1))
        && matches!(custom.get("BoundDragonUUID"), Some(Value::IntArray(uuid)) if uuid.len() == 4)
}

fn has_bound_binder(player: Entity<'_>) -> bool {
    (0..=40).any(|slot| {
        player.player_inventory_item(slot).as_deref() == Some(BINDER)
            && player
                .player_inventory_stack(slot)
                .is_some_and(|nbt| bound_binder(&nbt))
    })
}

fn player_loaded(world: World<'_>, uuid: Uuid) -> bool {
    use moddedmc_api::entities::ENTITY_PLAYER;
    MOBS.get()
        .and_then(|mobs| mobs.by_uuid(world, &uuid))
        .is_some_and(|id| {
            ENTITIES.get().is_some_and(|entities| {
                entities
                    .with_entity(world, id, |entity| {
                        entity.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0)
                    })
                    .unwrap_or(false)
            })
        })
}

#[derive(Clone, Copy)]
enum AuraTarget {
    Player,
    Dragon,
    Stegonaut,
    Ownable,
}

fn eligible_buff(
    kind: AuraTarget,
    portable: bool,
    same_owner: bool,
    owner_trusts_target: bool,
    target_trusts_owner: bool,
) -> bool {
    match kind {
        AuraTarget::Player => portable || same_owner || owner_trusts_target,
        AuraTarget::Dragon => same_owner,
        AuraTarget::Stegonaut => same_owner || target_trusts_owner,
        AuraTarget::Ownable => same_owner || (!portable && owner_trusts_target),
    }
}

fn buff_target(world: World<'_>, target: Entity<'_>, owner: Uuid, portable: bool) -> bool {
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER};
    let (Some(mobs), Some(view)) = (MOBS.get(), target.view()) else {
        return false;
    };
    if target.flags() & ENTITY_ALIVE == 0 || view.kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0 {
        return false;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        return mobs.uuid(target).is_some_and(|uuid| {
            eligible_buff(
                AuraTarget::Player,
                portable,
                owner == uuid,
                crate::allies::trusts_uuid(world, owner, uuid),
                false,
            )
        });
    }
    let kind = mobs.kind(target);
    let (category, other) = match kind {
        Some(KIND) => (AuraTarget::Stegonaut, taming::owner(target)),
        Some(kind) if crate::combat::is_dragon(kind) => (AuraTarget::Dragon, taming::owner(target)),
        Some(crate::ivy::KIND) => (AuraTarget::Ownable, taming::owner(target)),
        _ => (AuraTarget::Ownable, mobs.pet_owner(target)),
    };
    other.is_some_and(|other| {
        eligible_buff(
            category,
            portable,
            other == owner,
            crate::allies::trusts_uuid(world, owner, other),
            crate::allies::trusts_uuid(world, other, owner),
        ) && (!matches!(category, AuraTarget::Ownable) || player_loaded(world, other))
    })
}

fn apply_buffs(target: Entity<'_>, show_icon: bool) {
    if let Some(effects) = EFFECTS.get() {
        for effect in ["minecraft:resistance", "minecraft:absorption"] {
            effects.add_effect_with_flags(
                target,
                effect,
                BUFF_DURATION,
                0,
                false,
                false,
                show_icon,
            );
        }
    }
}

/// StegonautBuffAbility.updateAllPortableBuffs: players and recruited Ivy with a bound binder
/// share one target set per dimension. Refresh every 20 ticks and remove lost targets.
pub fn portable_aura(world: World<'_>, time: u64) {
    use moddedmc_api::entities::ENTITY_ALIVE;
    if !time.is_multiple_of(u64::from(BUFF_INTERVAL)) {
        return;
    }
    let (Some(dimension), Some(mobs), Some(entities)) =
        (world.dimension_id(), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    if !crate::config::gameplay("stegonautBuffsEnabled") {
        if !HAS_PORTABLE_TARGETS.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let previous = {
            let mut tracked = PORTABLE_TARGETS
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let previous = tracked.remove(dimension).unwrap_or_default();
            if tracked.is_empty() {
                HAS_PORTABLE_TARGETS.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            previous
        };
        remove_buffs(world, previous);
        return;
    }
    let players = entities.players(world);
    if players.is_empty() {
        if !HAS_PORTABLE_TARGETS.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let previous = {
            let mut tracked = PORTABLE_TARGETS
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let previous = tracked.remove(dimension);
            if tracked.is_empty() {
                HAS_PORTABLE_TARGETS.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            previous
        };
        if let Some(previous) = previous {
            remove_buffs(world, previous);
        }
        return;
    }
    let mut current = HashSet::new();
    for id in players {
        entities.with_entity(world, id, |player| {
            let Some(owner) = mobs.uuid(player) else {
                return;
            };
            let mut apply = |target: Entity<'_>| {
                if buff_target(world, target, owner, true)
                    && let Some(uuid) = mobs.uuid(target)
                {
                    apply_buffs(target, false);
                    current.insert(uuid);
                }
            };
            if player.flags() & ENTITY_ALIVE != 0 && has_bound_binder(player) {
                apply(player);
                for target in aura_nearby(world, player, BUFF_RANGE) {
                    entities.with_entity(world, target, &mut apply);
                }
            }
            for id in aura_nearby(world, player, BUFF_RANGE * 2.0) {
                entities.with_entity(world, id, |ivy| {
                    if ivy.flags() & ENTITY_ALIVE != 0
                        && mobs.kind(ivy) == Some(crate::ivy::KIND)
                        && taming::owner(ivy) == Some(owner)
                        && crate::ivy::has_bound_binder(world, ivy)
                    {
                        apply(ivy);
                        for target in aura_nearby(world, ivy, BUFF_RANGE) {
                            entities.with_entity(world, target, &mut apply);
                        }
                    }
                });
            }
        });
    }
    if current.is_empty() && !HAS_PORTABLE_TARGETS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let previous = {
        let mut tracked = PORTABLE_TARGETS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let previous = tracked.remove(dimension).unwrap_or_default();
        let missing = previous.difference(&current).copied().collect::<Vec<_>>();
        if !current.is_empty() {
            tracked.insert(dimension, current);
            HAS_PORTABLE_TARGETS.store(true, std::sync::atomic::Ordering::Relaxed);
        } else if tracked.is_empty() {
            HAS_PORTABLE_TARGETS.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        missing
    };
    remove_buffs(world, previous);
}

/// StegonautBuffAbility.clearAuraTargets on removal, including capture by a binder.
/// shortcut: without a removal callback, detect a missing source on the next world tick.
pub fn sweep_aura(world: World<'_>) {
    if !HAS_AURA_TARGETS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(dimension), Some(mobs), Some(entities)) =
        (world.dimension_id(), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    let keys: Vec<_> = AURA_TARGETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .keys()
        .filter(|(dim, _)| *dim == dimension)
        .copied()
        .collect();
    for key in keys {
        let active = mobs.by_uuid(world, &key.1).is_some_and(|id| {
            entities
                .with_entity(world, id, |mob| {
                    stegonaut(mob)
                        && taming::is_tamed(mob)
                        && mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                })
                .unwrap_or(false)
        });
        if !active || !crate::config::gameplay("stegonautBuffsEnabled") {
            clear_aura(world, key);
        }
    }
}

/// StegonautBuffAbility: every 20 ticks, renew resistance I and absorption I for 40 ticks.
/// Remove both effects from targets which leave this dragon's aura, as in Java.
pub fn aura(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    melee_tick(world, mob);
    rider_tick(world, mob);
    pack::clear_tame_link(mob);
    let (Some(mobs), Some(entities), Some(dimension)) =
        (MOBS.get(), ENTITIES.get(), world.dimension_id())
    else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    let key = (dimension, uuid);
    let Some(owner) = taming::owner(mob).filter(|_| {
        crate::config::gameplay("stegonautBuffsEnabled")
            && mob.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
    }) else {
        clear_aura(world, key);
        return false;
    };
    let refresh = AURA_TARGETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key)
        .or_default()
        .tick();
    if !refresh {
        return false;
    }
    let mut current = HashSet::new();
    if player_loaded(world, owner) {
        for id in aura_nearby(world, mob, BUFF_RANGE) {
            entities.with_entity(world, id, |target| {
                if buff_target(world, target, owner, false)
                    && let Some(target_uuid) = mobs.uuid(target)
                {
                    apply_buffs(target, true);
                    current.insert(target_uuid);
                }
            });
        }
    }
    clear_missing(world, key, current);
    false
}

#[cfg(test)]
mod mounted_sweep_query_tests {
    use super::mounted_sweep_candidates;

    #[test]
    fn mounted_sweep_preserves_bounds_self_and_all_returned_candidates() {
        let min = [-7.25, 61.0, 2.0];
        let max = [5.5, 71.75, 12.0];
        let ids: Vec<_> = (1000..1300).collect();
        let actual = mounted_sweep_candidates(min, max, 42, |lo, hi, except, exclude| {
            assert_eq!(lo, min);
            assert_eq!(hi, max);
            assert_eq!(except, 42);
            assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
            ids.clone()
        });
        assert_eq!(actual, ids);
    }
}

#[cfg(test)]
mod nearby_query_tests {
    use super::nearby_candidates;

    #[test]
    fn baby_and_pack_queries_keep_exact_bounds_and_complete_candidate_order() {
        let ids: Vec<_> = (1000..1300).rev().collect();
        for (radius, want_min, want_max) in [
            (16.0, [-17.0, 54.0, -17.0], [18.0, 89.0, 17.0]),
            (48.0, [-49.0, 22.0, -49.0], [50.0, 121.0, 49.0]),
        ] {
            let actual = nearby_candidates(
                [-1.0, 70.0, -1.0],
                [2.0, 73.0, 1.0],
                radius,
                42,
                |min, max, except, exclude| {
                    assert_eq!(min, want_min);
                    assert_eq!(max, want_max);
                    assert_eq!(except, 42);
                    assert_eq!(
                        exclude,
                        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                    );
                    ids.clone()
                },
            );
            assert_eq!(actual, ids);
        }
    }
}

#[cfg(test)]
mod pack_target_tests {
    use super::first_usable_pack_target;

    #[test]
    fn unusable_current_target_falls_back_to_the_attacker() {
        let mut checked = Vec::new();
        let chosen = first_usable_pack_target(
            Some(10),
            Some(20),
            |id| {
                checked.push(id);
                id == 20
            },
            |id| {
                assert_eq!(id, 20);
                true
            },
        );
        assert_eq!(chosen, Some(20));
        assert_eq!(checked, vec![10, 20]);
    }

    #[test]
    fn first_usable_target_wins_before_the_range_recheck() {
        for in_range in [true, false] {
            let chosen = first_usable_pack_target(
                Some(10),
                Some(20),
                |id| {
                    assert_eq!(id, 10);
                    true
                },
                |id| {
                    assert_eq!(id, 10);
                    in_range
                },
            );
            // A generally valid target outside the assist range rejects this
            // packmate; the original does not try the second target then.
            assert_eq!(chosen, in_range.then_some(10));
        }
    }

    #[test]
    fn absent_or_unusable_targets_do_not_run_a_range_check() {
        let never_pick = |_: i32| -> bool { panic!("no target") };
        let never_range = |_: i32| -> bool { panic!("no range") };
        assert_eq!(
            first_usable_pack_target(None, None, never_pick, never_range),
            None
        );
        assert_eq!(
            first_usable_pack_target(Some(10), Some(20), |_| false, never_range),
            None
        );
        assert_eq!(
            first_usable_pack_target(None, Some(20), |_| true, |_| true),
            Some(20)
        );
    }
}
