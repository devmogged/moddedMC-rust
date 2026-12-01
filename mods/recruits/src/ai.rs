//! Native recruit AI goals, shared by all 12 registered recruit classes.
//! Ownership and orders are saved per mob; runtime goal memory is transient.
//! Attack filtering excludes player, owner, all friendly recruits and passive
//! mobs. The original NeoForge target selector and formation code are far
//! larger; host capabilities are described in INTEGRATION.md.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::{Goal, MobAi, goal_control, goal_phase},
    tick_count,
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    model::{Aggression, Class, Order, Recruit},
};

const FOLLOW: u64 = 1;
const GUARD_TARGET: u64 = 2;
const FIGHT: u64 = 3;
const WANDER: u64 = 4;

// RecruitWanderGoal restricts ground wandering to 20 blocks from goal start.
const PATROL_DISTANCE: f64 = 20.0;
// Java compares squared distance directly to 9 and 7.
const FOLLOW_START_SQUARED: f64 = 9.0;
const FOLLOW_STOP_SQUARED: f64 = 7.0;
const HOLD_DISTANCE: f64 = 1.5;
const TARGET_RANGE: f64 = 40.0;
const RANGED_MOVE_SQUARED: f64 = 3500.0;
const RANGED_DROP_SQUARED: f64 = 4500.0;
const RANGED_MIN_DISTANCE: f64 = 5.0;
const MAX_ATTACK_INTERVAL: u64 = 20;

static LAST_ATTACK: OnceLock<Mutex<HashMap<i32, u64>>> = OnceLock::new();
static DRAWS: OnceLock<Mutex<HashMap<i32, crate::ranged::Draw>>> = OnceLock::new();
static WANDER_MEMORY: OnceLock<Mutex<HashMap<i32, WanderMemory>>> = OnceLock::new();
static RETALIATION: OnceLock<Mutex<HashMap<i32, Retaliation>>> = OnceLock::new();

// Separate event cursors for owner hurt, self hurt and owner attack, matching
// the three upstream goal timestamps. History is transient, not saved orders.
#[derive(Clone, Copy, Default)]
struct Retaliation {
    seen: [Option<(i32, i64)>; 3],
}

impl Retaliation {
    fn pending(&self, channel: usize, event: (i32, i64), now: i64) -> bool {
        self.seen[channel] != Some(event)
            && event.1 >= 0
            && now
                .checked_sub(event.1)
                .is_some_and(|age| (0..=100).contains(&age))
    }

    fn pending_events(
        self,
        events: [Option<(i32, i64)>; 3],
        now: i64,
    ) -> impl Iterator<Item = (usize, (i32, i64))> {
        events
            .into_iter()
            .enumerate()
            .filter_map(move |(channel, event)| {
                let event = event?;
                self.pending(channel, event, now)
                    .then_some((channel, event))
            })
    }
}

struct WanderMemory {
    home: [f64; 3],
    next_move: u64,
}

impl WanderMemory {
    fn new(home: [f64; 3], now: u64) -> Self {
        Self {
            home,
            next_move: now,
        }
    }

    fn next_target(&mut self, current: [f64; 3], id: i32, now: u64) -> Option<[f64; 3]> {
        if now < self.next_move {
            return None;
        }
        let seed = (id as i64 as u64)
            .wrapping_mul(0x9E3779B97F4A7C15)
            .wrapping_add(now);
        // The source chooses a new ground destination every 200–249 ticks.
        self.next_move = now.saturating_add(200 + seed % 50);
        if !near(current, self.home, PATROL_DISTANCE) {
            return Some(self.home);
        }
        let offset = |step: u32| ((seed.rotate_left(step) % 21) as i32 - 10) as f64;
        let target = [current[0] + offset(17), current[1], current[2] + offset(33)];
        Some(if near(target, self.home, PATROL_DISTANCE) {
            target
        } else {
            self.home
        })
    }
}

pub fn register(ai: MobAi, reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    for (key, priority, controls) in [
        (GUARD_TARGET, 1, goal_control::TARGET),
        (FIGHT, 2, goal_control::MOVE | goal_control::LOOK),
        (FOLLOW, 4, goal_control::MOVE),
        (WANDER, 8, goal_control::MOVE),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

pub fn clear(id: i32) {
    clear_draw(id);
    if let Some(map) = RETALIATION.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
    if let Some(map) = LAST_ATTACK.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
    if let Some(map) = WANDER_MEMORY.get() {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

fn clear_draw(id: i32) {
    if let Some(draws) = DRAWS.get() {
        draws
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

pub(crate) fn state(mob: Entity<'_>) -> Option<Recruit> {
    let mobs = MOBS.get()?;
    let class = Class::from_id(mobs.kind(mob)?)?;
    let bytes = mobs.state(mob)?;
    if bytes.is_empty() {
        let state = Recruit::new(class, mob.view()?.position);
        return mobs.set_state(mob, &state.encode()).then_some(state);
    }
    let state = Recruit::decode(&bytes)?;
    (state.class == class).then_some(state)
}

fn near(a: [f64; 3], b: [f64; 3], radius: f64) -> bool {
    distance_squared(a, b) <= radius * radius
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(left, right)| (left - right).powi(2))
        .sum::<f64>()
}

/// Spread a squad into a deterministic low-density ring around its leader.
/// This avoids all recruited villagers pathing toward one block when dozens
/// of owners issue the same Follow command at once. UUID makes the slot stable
/// across reboot without extra distributed global formation state.
fn formation_position(owner: [f64; 3], uuid: [u8; 16], group: Option<[u8; 16]>) -> [f64; 3] {
    let salt = group.map_or(0u16, |bytes| u16::from_be_bytes([bytes[14], bytes[15]]));
    let hash =
        u16::from_be_bytes([uuid[0], uuid[1]]) ^ u16::from_be_bytes([uuid[14], uuid[15]]) ^ salt;
    const OFFSETS: [(f64, f64); 16] = [
        (-2.5, -2.5),
        (0., -3.5),
        (2.5, -2.5),
        (3.5, 0.),
        (2.5, 2.5),
        (0., 3.5),
        (-2.5, 2.5),
        (-3.5, 0.),
        (-5., -5.),
        (0., -6.),
        (5., -5.),
        (6., 0.),
        (5., 5.),
        (0., 6.),
        (-5., 5.),
        (-6., 0.),
    ];
    let (dx, dz) = OFFSETS[usize::from(hash) % OFFSETS.len()];
    [owner[0] + dx, owner[1], owner[2] + dz]
}

fn owner_position(world: World<'_>, owner: [u8; 16]) -> Option<[f64; 3]> {
    let mobs = MOBS.get()?;
    let entities = ENTITIES.get()?;
    entities.with_entity(world, mobs.by_uuid(world, &owner)?, |e| {
        if e.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(e) == Some(3) {
            return None;
        }
        e.view().map(|view| view.position)
    })?
}

fn can_attack_recruit(state: &Recruit, other: &Recruit) -> bool {
    // RecruitEvents.canAttackRecruit protects the same owner and the same
    // explicit group. Keep the conservative foreign-unit raid-only policy
    // until faction diplomacy is available.
    state.aggression == Aggression::Raid
        && state.owner.is_some()
        && other.owner.is_some()
        && other.owner != state.owner
        && !state.group.is_some_and(|group| other.group == Some(group))
}

pub(crate) fn can_attack(state: &Recruit, world: World<'_>, id: i32) -> bool {
    if state.aggression == Aggression::Passive || state.owner.is_none() {
        return false;
    }
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    entities
        .with_entity(world, id, |enemy| {
            if enemy.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            if mobs
                .uuid(enemy)
                .is_some_and(|uuid| state.owner == Some(uuid))
            {
                return false;
            }
            if let Some(kind) = mobs.kind(enemy)
                && let Some(recruit) = Class::from_id(kind)
            {
                if let Some(other) = mobs.state(enemy).and_then(|bytes| Recruit::decode(&bytes))
                    && other.class == recruit
                {
                    return can_attack_recruit(state, &other);
                }
                // Unowned and broken-state recruits are never considered enemy.
                return false;
            }
            if enemy.type_id().contains("player") {
                // Generic player-vs-player faction/permission decisions require
                // host combat and party permissions, so NPCs cannot harm players.
                return false;
            }
            hostile(enemy.type_id())
        })
        .unwrap_or(false)
}

fn hostile(id: &str) -> bool {
    matches!(
        id.strip_prefix("minecraft:").unwrap_or(id),
        "zombie"
            | "husk"
            | "drowned"
            | "skeleton"
            | "stray"
            | "bogged"
            | "spider"
            | "cave_spider"
            | "pillager"
            | "vindicator"
            | "evoker"
            | "ravager"
            | "witch"
            | "phantom"
            | "endermite"
            | "silverfish"
            | "slime"
            | "magma_cube"
            | "blaze"
            | "breeze"
            | "piglin_brute"
            | "hoglin"
            | "zoglin"
            | "guardian"
            | "elder_guardian"
            | "shulker"
            | "warden"
            | "witherskeleton"
            | "wither_skeleton"
            | "ender_dragon"
            | "wither"
    )
}

fn within_engagement(state: &Recruit, distance_squared: f64) -> bool {
    if state.is_ranged_weapon() {
        distance_squared < RANGED_DROP_SQUARED
    } else {
        distance_squared <= state.class.profile().follow_range.powi(2)
    }
}

fn effective_melee_damage(state: &Recruit) -> f32 {
    (state.class.profile().damage + state.melee_weapon_bonus() + f32::from(state.level - 1) * 0.10)
        * state.attack_multiplier()
}

fn line_of_sight(world: World<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let delta = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let distance = delta.iter().map(|value| value * value).sum::<f64>().sqrt();
    let steps = (distance * 4.0).ceil() as usize;
    if steps <= 1 {
        return true;
    }
    let mut previous = None;
    for step in 1..steps {
        let fraction = step as f64 / steps as f64;
        let position = Pos {
            x: (from[0] + delta[0] * fraction).floor() as i32,
            y: (from[1] + delta[1] * fraction).floor() as i32,
            z: (from[2] + delta[2] * fraction).floor() as i32,
        };
        if previous == Some(position) {
            continue;
        }
        previous = Some(position);
        if world
            .collision_shape(position)
            .is_none_or(|shape| !shape.is_empty())
        {
            return false;
        }
    }
    true
}

fn effective_ranged_damage(state: &Recruit) -> f32 {
    (state.weapon_damage_bonus().max(4.0)
        + state.class.profile().damage
        + f32::from(state.level - 1) * 0.10)
        * state.attack_multiplier()
}

fn visible_target(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let Some(mut eyes) = mob.view().map(|view| view.position) else {
        return false;
    };
    eyes[1] += mob.eye_height().unwrap_or(1.62);
    ENTITIES.get().is_some_and(|entities| {
        entities
            .with_entity(world, id, |enemy| {
                let Some(mut target_eyes) = enemy.view().map(|view| view.position) else {
                    return false;
                };
                target_eyes[1] += enemy.eye_height().unwrap_or(1.62);
                line_of_sight(world, eyes, target_eyes)
            })
            .unwrap_or(false)
    })
}

fn target_scan_due(now: u64, id: i32, engaged: bool) -> bool {
    let interval = if engaged { 60 } else { 20 };
    (now % interval + id.rem_euclid(60) as u64).is_multiple_of(interval)
}

fn nearest_target(candidates: &mut [(i32, f64)], id: i32, now: u64) -> Option<i32> {
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let pool = candidates.len().min(10);
    // Mix the entity and scan tick to distribute choices across the closest ten.
    let mut seed = now ^ (id as i64 as u64).wrapping_mul(0x9E3779B97F4A7C15);
    seed = (seed ^ (seed >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    seed = (seed ^ (seed >> 27)).wrapping_mul(0x94D049BB133111EB);
    seed ^= seed >> 31;
    Some(candidates[(seed % pool as u64) as usize].0)
}

fn target_candidate(world: World<'_>, mob: Entity<'_>, state: &Recruit, now: u64) -> Option<i32> {
    let Some(entities) = ENTITIES.get() else {
        return None;
    };
    let center = mob.view()?.position;

    if state.aggression == Aggression::Passive || state.owner.is_none() {
        return None;
    }
    // Source AbstractRecruitEntity.shouldAttackOnNeutral includes monsters;
    // neutral is not passive, even outside the Protect order.
    // AbstractRecruitEntity searches its own inflated bounding box for
    // ordinary targets, including when ordered to protect.
    let min = center.map(|pos| pos - TARGET_RANGE);
    let max = center.map(|pos| pos + TARGET_RANGE);
    let mut candidates = entities
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter(|id| can_attack(state, world, *id))
        .filter_map(|id| {
            entities
                .with_entity(world, id, |e| e.view().map(|v| (id, v.position)))
                .flatten()
        })
        .filter(|(_, pos)| within_engagement(state, distance_squared(center, *pos)))
        .filter(|(id, _)| visible_target(world, mob, *id))
        .map(|(id, pos)| (id, distance_squared(center, pos)))
        .collect::<Vec<_>>();
    nearest_target(&mut candidates, mob.id(), now)
}

fn alert_class_matches(source: Class, recipient: Class) -> bool {
    // Java getEntitiesOfClass includes subclasses of the source's runtime class.
    source == recipient
        || matches!(
            (source, recipient),
            (Class::Shieldman, Class::Horseman)
                | (
                    Class::Bowman,
                    Class::Nomad
                        | Class::Messenger
                        | Class::Scout
                        | Class::PatrolLeader
                        | Class::Captain
                )
        )
}

fn can_receive_alert(source: &Recruit, ally: &Recruit) -> bool {
    source.owner.is_some()
        && source.owner == ally.owner
        && alert_class_matches(source.class, ally.class)
        && ally.aggression != Aggression::Passive
}

// RecruitHurtByTargetGoal.alertOthers searches the runtime class and subclasses, using
// follow range horizontally and 16 blocks vertically. Only idle recruits
// belonging to the same owner receive the alert. Keep the port's stricter
// engagement, visibility and friendly-target safeguards on the recipient.
fn alert_allies(
    world: World<'_>,
    mob: Entity<'_>,
    source: &Recruit,
    ai: MobAi,
    center: [f64; 3],
    target: i32,
    target_position: [f64; 3],
) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let range = source.class.profile().follow_range;
    let min = [center[0] - range, center[1] - 16., center[2] - range];
    let max = [
        center[0] + range + 1.,
        center[1] + 17.,
        center[2] + range + 1.,
    ];
    for id in entities.entities_in(world, min, max, mob.id()) {
        let _ = entities.with_entity(world, id, |ally| {
            if ally.flags() & ENTITY_ALIVE == 0 || ai.target(ally).is_some() {
                return;
            }
            let Some(class) = mobs.kind(ally).and_then(Class::from_id) else {
                return;
            };
            if !alert_class_matches(source.class, class) {
                return;
            }
            let Some(state) = mobs.state(ally).and_then(|bytes| Recruit::decode(&bytes)) else {
                return;
            };
            if state.class != class
                || !can_receive_alert(source, &state)
                || !ally.view().is_some_and(|view| {
                    within_engagement(&state, distance_squared(view.position, target_position))
                })
                || !can_attack(&state, world, target)
                || !visible_target(world, ally, target)
            {
                return;
            }
            if ai.set_target(world, ally, Some(target)) {
                clear_draw(id);
            }
        });
    }
}

fn retaliate(world: World<'_>, mob: Entity<'_>, state: &Recruit, ai: MobAi) -> bool {
    let (Some(mobs), Some(entities), Some(now), Some(center)) = (
        MOBS.get(),
        ENTITIES.get(),
        world.game_time(),
        mob.view().map(|v| v.position),
    ) else {
        return false;
    };
    let (owner_hurt, owner_attack) = state
        .owner
        .and_then(|owner| mobs.by_uuid(world, &owner))
        .and_then(|id| {
            entities.with_entity(world, id, |owner| {
                if owner.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(owner) == Some(3) {
                    return (None, None);
                }
                (mobs.last_hurt_by_mob(owner), mobs.last_hurt_mob(owner))
            })
        })
        .unwrap_or_default();
    let memory = RETALIATION.get_or_init(|| Mutex::new(HashMap::new()));
    let seen = memory
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mob.id())
        .copied()
        .unwrap_or_default();
    // Source priorities 2, 3 and 4: owner hurt, self hurt, owner attack.
    for (channel, event) in
        seen.pending_events([owner_hurt, mobs.last_hurt_by_mob(mob), owner_attack], now)
    {
        let target = event.0;
        if !can_attack(state, world, target) {
            continue;
        }
        let Some(position) = entities
            .with_entity(world, target, |enemy| enemy.view().map(|v| v.position))
            .flatten()
        else {
            continue;
        };
        if !within_engagement(state, distance_squared(center, position))
            || !visible_target(world, mob, target)
        {
            continue;
        }
        if ai.set_target(world, mob, Some(target)) {
            memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(mob.id())
                .or_default()
                .seen[channel] = Some(event);
            clear_draw(mob.id());
            if channel == 1 {
                alert_allies(world, mob, state, ai, center, target, position);
            }
            return true;
        }
    }
    false
}

fn guard(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    match phase {
        // Needs and natural healing also run before a recruit is hired.
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::STOP => {
            let _ = ai.set_target(world, mob, None);
            false
        }
        goal_phase::TICK => {
            let mut can_regenerate = state.can_regenerate();
            if tick_count().is_multiple_of(20)
                && let Some(mobs) = MOBS.get()
            {
                let mut next = state.clone();
                let morale_due = tick_count().is_multiple_of(1200);
                let healthy = morale_due
                    && mobs
                        .health(mob)
                        .is_some_and(|(health, maximum)| maximum > 0.0 && health >= maximum * 0.85);
                if next.needs_tick(morale_due, healthy) && mobs.set_state(mob, &next.encode()) {
                    can_regenerate = next.can_regenerate();
                }
            }
            if can_regenerate
                && let Some(mobs) = MOBS.get()
                && mobs
                    .health(mob)
                    .is_some_and(|(health, maximum)| health > 0.0 && health < maximum)
            {
                // AbstractRecruitEntity.tick heals 1/50 HP each loaded tick.
                let _ = mobs.heal(mob, 1.0 / 50.0);
            }
            if state.owner.is_none() || state.aggression == Aggression::Passive {
                if ai.target(mob).is_some() {
                    let _ = ai.set_target(world, mob, None);
                }
                return false;
            }
            let now = tick_count();
            let previous = ai.target(mob);
            let existing = previous.filter(|target| {
                if !can_attack(state, world, *target) {
                    return false;
                }
                let center = mob.view().map(|v| v.position);
                let enemy = ENTITIES.get().and_then(|entities| {
                    entities
                        .with_entity(world, *target, |e| e.view().map(|v| v.position))
                        .flatten()
                });
                center
                    .zip(enemy)
                    .is_some_and(|(a, b)| within_engagement(state, distance_squared(a, b)))
                    && (!(now % 10 + mob.id().rem_euclid(60) as u64).is_multiple_of(10)
                        || visible_target(world, mob, *target))
            });
            if existing != previous {
                let _ = ai.set_target(world, mob, None);
                clear_draw(mob.id());
            }
            // The release staggers scans by ID, slowing live-target scans to
            // every 60 ticks. An empty scan leaves a still-valid target alone.
            if target_scan_due(now, mob.id(), existing.is_some()) {
                if existing.is_none() && retaliate(world, mob, state, *ai) {
                    return false;
                }
                let next = target_candidate(world, mob, state, now);
                if let Some(next) = next
                    && Some(next) != existing
                    && ai.set_target(world, mob, Some(next))
                {
                    clear_draw(mob.id());
                }
            }
            false
        }
        _ => false,
    }
}

fn follow(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let Some(owner) = state.owner else {
        return false;
    };
    if state.order != Order::Follow && state.order != Order::Protect {
        return false;
    }
    let Some(owner_pos) = owner_position(world, owner) else {
        return false;
    };
    // Follow the owner directly; squad formation offsets are only useful
    // for the separate protect order.
    let target = if state.order == Order::Protect {
        MOBS.get()
            .and_then(|mobs| mobs.uuid(mob))
            .map_or(owner_pos, |uuid| {
                formation_position(owner_pos, uuid, state.group)
            })
    } else {
        owner_pos
    };
    let Some(view) = mob.view() else {
        return false;
    };
    match phase {
        goal_phase::CAN_START => {
            let threshold =
                FOLLOW_START_SQUARED + if ai.target(mob).is_some() { 50.0 } else { 0.0 };
            distance_squared(view.position, target) >= threshold
        }
        goal_phase::CONTINUE => {
            distance_squared(view.position, target) > FOLLOW_STOP_SQUARED && ai.navigating(mob)
        }
        goal_phase::START => {
            ai.look_at(mob, owner_pos);
            let _ = ai.walk_to(mob, target, 1.05);
            false
        }
        goal_phase::TICK => {
            if tick_count().is_multiple_of(10) {
                ai.look_at(mob, owner_pos);
                let _ = ai.walk_to(mob, target, 1.05);
            }
            false
        }
        _ => false,
    }
}

fn fight(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_draw(mob.id());
        ai.stop(mob);
        return false;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    if !can_attack(state, world, target) {
        return false;
    }
    let Some(pos) = mob.view().map(|v| v.position) else {
        return false;
    };
    let enemy_pos = ENTITIES.get().and_then(|entities| {
        entities
            .with_entity(world, target, |e| {
                e.view()
                    .map(|v| (v.position, e.eye_height().unwrap_or(1.62)))
            })
            .flatten()
    });
    let Some((enemy, enemy_eye)) = enemy_pos else {
        return false;
    };
    let distance_squared = distance_squared(pos, enemy);
    let distance = distance_squared.sqrt();
    let ranged = state.is_ranged_weapon() && distance >= RANGED_MIN_DISTANCE;
    let attack_distance = 2.5;
    if !within_engagement(state, distance_squared) {
        let _ = ai.set_target(world, mob, None);
        clear_draw(mob.id());
        return false;
    }
    let mut eyes = pos;
    eyes[1] += mob.eye_height().unwrap_or(1.62);
    let mut target_eyes = enemy;
    target_eyes[1] += enemy_eye;
    // Source bow, crossbow and melee goals drop occluded targets instead of
    // chasing them or dealing melee damage through solid blocks.
    if !line_of_sight(world, eyes, target_eyes) {
        clear_draw(mob.id());
        let _ = ai.set_target(world, mob, None);
        if phase == goal_phase::TICK {
            ai.stop(mob);
        }
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::TICK => {
            ai.look_at(mob, enemy);
            if ranged {
                if distance_squared < RANGED_MOVE_SQUARED
                    || matches!(state.order, Order::Hold | Order::HoldHere)
                {
                    ai.stop(mob);
                } else {
                    let _ = ai.walk_to(mob, enemy, 1.15);
                }
                let now = tick_count();
                let ready = {
                    let draws = DRAWS.get_or_init(|| Mutex::new(HashMap::new()));
                    let mut draws = draws.lock().unwrap_or_else(PoisonError::into_inner);
                    draws
                        .entry(mob.id())
                        .or_insert_with(|| crate::ranged::Draw::new(target, state.class, now))
                        .ready(target, state.class, now, distance)
                };
                if ready {
                    crate::ranged::fire(world, mob, target, state, effective_ranged_damage(state));
                }
            } else if distance > attack_distance {
                clear_draw(mob.id());
                let _ = ai.walk_to(mob, enemy, if distance > 8. { 1.2 } else { 1.0 });
            } else {
                clear_draw(mob.id());
                ai.stop(mob);
                let last = LAST_ATTACK.get_or_init(|| Mutex::new(HashMap::new()));
                let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
                let now = tick_count();
                if last
                    .get(&mob.id())
                    .is_none_or(|previous| now.saturating_sub(*previous) >= MAX_ATTACK_INTERVAL)
                {
                    last.insert(mob.id(), now);
                    drop(last);
                    let amount = effective_melee_damage(state);
                    if ai.attack(world, mob, target, amount)
                        && let Some(mobs) = MOBS.get()
                    {
                        let killed = ENTITIES
                            .get()
                            .and_then(|entities| {
                                entities.with_entity(world, target, |enemy| {
                                    (enemy.flags() & ENTITY_ALIVE == 0).then(|| enemy.type_id())
                                })
                            })
                            .flatten();
                        let mut next = state.clone();
                        // Java's melee kill callback runs inside doHurtTarget,
                        // before the separate attack XP check.
                        let mut heals = 0;
                        if let Some(kind) = killed {
                            heals += u8::from(next.reward_kill(kind));
                        }
                        heals += u8::from(next.reward_hit(false));
                        crate::units::wear_mainhand(&mut next);
                        if mobs.set_state(mob, &next.encode()) && heals > 0 {
                            let _ = mobs.heal(mob, f32::from(heals) * 10.0);
                        }
                    }
                }
            }
            false
        }
        _ => false,
    }
}

fn wander(phase: u32, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        if let Some(memory) = WANDER_MEMORY.get() {
            memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&mob.id());
        }
        ai.stop(mob);
        return false;
    }
    if !matches!(
        state.order,
        Order::Wander | Order::Hold | Order::HoldHere | Order::Return
    ) {
        return false;
    }
    let Some(current) = mob.view().map(|view| view.position) else {
        return false;
    };
    if state.order == Order::Wander {
        return match phase {
            goal_phase::CAN_START => tick_count().is_multiple_of(20),
            goal_phase::CONTINUE => true,
            goal_phase::START | goal_phase::TICK => {
                let now = tick_count();
                let target = {
                    let memory = WANDER_MEMORY.get_or_init(|| Mutex::new(HashMap::new()));
                    let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                    // Wander has its own transient origin, not the saved hold/return anchor.
                    memory
                        .entry(mob.id())
                        .or_insert_with(|| WanderMemory::new(current, now))
                        .next_target(current, mob.id(), now)
                };
                if let Some(target) = target {
                    let _ = ai.walk_to(mob, target, 0.85);
                }
                false
            }
            _ => false,
        };
    }
    let home = state.anchor;
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            state.order == Order::Return
                || !near(current, home, HOLD_DISTANCE)
                || (phase == goal_phase::CONTINUE && ai.navigating(mob))
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some(memory) = WANDER_MEMORY.get() {
                memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&mob.id());
            }
            if !near(current, home, HOLD_DISTANCE) {
                if phase == goal_phase::START || tick_count().is_multiple_of(10) {
                    let _ = ai.walk_to(mob, home, 1.0);
                }
                return false;
            }
            if state.order == Order::Return
                && let Some(mobs) = MOBS.get()
            {
                let mut next = state.clone();
                // Keep the saved anchor when return completes.
                next.order = Order::Hold;
                let _ = mobs.set_state(mob, &next.encode());
            }
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(state) = state(mob) else {
        return false;
    };
    if tick_count().is_multiple_of(20) {
        let _ = crate::units::sync_equipment_attributes(mob, &state);
    }
    match key {
        GUARD_TARGET => guard(phase, world, mob, &state),
        FIGHT => fight(phase, world, mob, &state),
        FOLLOW => follow(phase, world, mob, &state),
        WANDER => wander(phase, mob, &state),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggression_never_flags_passive_villagers_or_players_as_hostile() {
        for benign in [
            "minecraft:villager",
            "minecraft:player",
            "minecraft:wolf",
            "minecraft:iron_golem",
            "minecraft:allay",
            "minecraft:piglin",
            "minecraft:creeper",
            "minecraft:ghast",
            "minecraft:enderman",
            "minecraft:zombified_piglin",
            "minecraft:armorstand",
        ] {
            assert!(!hostile(benign), "{benign}");
            assert!(
                !hostile(benign.strip_prefix("minecraft:").unwrap()),
                "{benign}"
            );
        }
        for hostile_name in [
            "minecraft:zombie",
            "minecraft:pillager",
            "minecraft:warden",
            "minecraft:shulker",
        ] {
            assert!(hostile(hostile_name), "{hostile_name}");
            assert!(
                hostile(hostile_name.strip_prefix("minecraft:").unwrap()),
                "{hostile_name}"
            );
        }
        assert!(!hostile("other:zombie"));
        assert!(!hostile("corpse:corpse"));
    }

    #[test]
    fn raids_never_damage_same_owner_or_same_group_recruits() {
        let mut shooter = Recruit::new(Class::Bowman, [0., 64., 0.]);
        assert!(shooter.hire([1; 16], [0., 64., 0.]));
        shooter.aggression = Aggression::Raid;
        shooter.group = Some([3; 16]);
        let mut other = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(!can_attack_recruit(&shooter, &other));
        other.owner = shooter.owner;
        other.group = Some([4; 16]);
        assert!(!can_attack_recruit(&shooter, &other));
        other.owner = Some([2; 16]);
        other.group = shooter.group;
        assert!(!can_attack_recruit(&shooter, &other));
        other.group = Some([4; 16]);
        assert!(can_attack_recruit(&shooter, &other));
        shooter.aggression = Aggression::Passive;
        assert!(!can_attack_recruit(&shooter, &other));
    }

    #[test]
    fn goal_ranges_remain_finite_and_do_not_leak_across_dimensions() {
        assert!(near([0., 64., 0.], [4., 64., 0.], 4.));
        assert!(!near([0., 64., 0.], [4.1, 64., 0.], 4.));
        assert!(!near([0., 64., 0.], [0., 100., 0.], 32.));
        assert_eq!(
            distance_squared([0., 64., 0.], [3., 64., 0.]),
            FOLLOW_START_SQUARED
        );
        assert!(distance_squared([0., 64., 0.], [2.5, 64., 0.]) < FOLLOW_STOP_SQUARED);
        let archer = Recruit::new(Class::Bowman, [0., 64., 0.]);
        assert!(within_engagement(&archer, 40.0_f64.powi(2)));
        assert!(within_engagement(&archer, 4499.));
        assert!(!within_engagement(&archer, 4500.));
        let melee = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(within_engagement(&melee, 32.0_f64.powi(2)));
        assert!(!within_engagement(&melee, 33.0_f64.powi(2)));
    }

    #[test]
    fn retaliation_consumes_each_fresh_event_independently() {
        let mut memory = Retaliation::default();
        let hit = (42, 1000);
        assert!(memory.pending(0, hit, 1000));
        assert!(memory.pending(0, hit, 1100));
        assert!(!memory.pending(0, hit, 1101));
        assert!(!memory.pending(0, hit, 999));
        assert!(!memory.pending(0, (42, -1), 0));
        memory.seen[0] = Some(hit);
        assert!(!memory.pending(0, hit, 1001));
        assert!(memory.pending(1, hit, 1001));
        assert!(memory.pending(2, hit, 1001));
        assert!(memory.pending(0, (42, 1001), 1001));
    }

    #[test]
    fn retaliation_prefers_owner_hurt_over_newer_self_hurt_and_owner_attack() {
        let mut memory = Retaliation::default();
        let events = [Some((41, 1000)), Some((42, 1001)), Some((43, 1002))];
        assert_eq!(
            memory.pending_events(events, 1002).next(),
            Some((0, (41, 1000)))
        );
        assert_eq!(
            memory
                .pending_events(events, 1002)
                .find(|(_, event)| event.0 != 41),
            Some((1, (42, 1001)))
        );
        memory.seen[0] = events[0];
        assert_eq!(
            memory.pending_events(events, 1002).next(),
            Some((1, (42, 1001)))
        );
        assert_eq!(
            memory.pending_events(events, 1102).next(),
            Some((2, (43, 1002)))
        );
    }

    #[test]
    fn self_hurt_alerts_require_compatible_owned_class_and_nonpassive_recipient() {
        let mut source = Recruit::new(Class::Recruit, [0., 64., 0.]);
        let mut ally = source.clone();
        assert!(!can_receive_alert(&source, &ally));
        source.owner = Some([1; 16]);
        assert!(!can_receive_alert(&source, &ally));
        ally.owner = source.owner;
        ally.aggression = Aggression::Neutral;
        assert!(can_receive_alert(&source, &ally));
        ally.group = Some([5; 16]);
        assert!(can_receive_alert(&source, &ally));
        ally.aggression = Aggression::Passive;
        assert!(!can_receive_alert(&source, &ally));
        ally.aggression = Aggression::Neutral;
        ally.class = Class::Bowman;
        assert!(!can_receive_alert(&source, &ally));
        ally.class = source.class;
        ally.owner = Some([2; 16]);
        assert!(!can_receive_alert(&source, &ally));
        assert!(alert_class_matches(Class::Bowman, Class::Nomad));
        assert!(alert_class_matches(Class::Bowman, Class::PatrolLeader));
        assert!(alert_class_matches(Class::Shieldman, Class::Horseman));
        assert!(!alert_class_matches(Class::Nomad, Class::Bowman));
        assert!(!alert_class_matches(Class::Horseman, Class::Shieldman));
        assert!(!alert_class_matches(Class::Bowman, Class::Crossbowman));
    }

    #[test]
    fn target_scans_are_staggered_and_slow_down_while_engaged() {
        for id in -60..60 {
            assert_eq!(
                (0..60)
                    .filter(|&now| target_scan_due(now, id, false))
                    .count(),
                3
            );
            assert_eq!(
                (0..60)
                    .filter(|&now| target_scan_due(now, id, true))
                    .count(),
                1
            );
        }
        assert!(target_scan_due(19, 1, false));
        assert!(!target_scan_due(19, 1, true));
        assert!(target_scan_due(59, 1, true));
    }

    #[test]
    fn target_choices_stay_in_the_nearest_ten_and_vary_across_scans() {
        let mut candidates = (1..=15)
            .rev()
            .map(|id| (id, f64::from(id)))
            .collect::<Vec<_>>();
        let mut choices = std::collections::BTreeSet::new();
        for now in (0..6000).step_by(60) {
            let choice = nearest_target(&mut candidates, 42, now).unwrap();
            assert!((1..=10).contains(&choice));
            choices.insert(choice);
        }
        assert!(choices.len() > 1);
        assert_eq!(nearest_target(&mut [], 42, 0), None);
        assert_eq!(nearest_target(&mut [(7, 2.0)], 42, 0), Some(7));
    }

    #[test]
    fn wandering_starts_at_current_position_and_keeps_its_own_leash_and_cadence() {
        let home = [100.5, 64.0, 100.5];
        let mut memory = WanderMemory::new(home, 20);
        let first = memory.next_target(home, 123, 20).unwrap();
        assert!(near(first, home, PATROL_DISTANCE));
        assert!((220..270).contains(&memory.next_move));
        assert!(memory.next_target(first, 123, 219).is_none());

        let outside = [121.5, 64.0, 100.5];
        let due = memory.next_move;
        assert_eq!(memory.next_target(outside, 123, due), Some(home));
        let edge = [119.5, 64.0, 100.5];
        for _ in 0..50 {
            let due = memory.next_move;
            let next = memory.next_target(edge, 123, due).unwrap();
            assert!(near(next, home, PATROL_DISTANCE));
        }
    }

    #[test]
    fn stock_carrier_fallback_weapon_damage_is_positive_and_tied_to_morale() {
        for class in crate::model::CLASSES {
            let mut soldier = Recruit::new(class, [0.0, 64.0, 0.0]);
            let normal = effective_melee_damage(&soldier);
            assert!(normal > 0.0 && normal.is_finite());
            soldier.morale = 10 * crate::model::NEED_SCALE;
            assert!(effective_melee_damage(&soldier) < normal);
            soldier.level = 20;
            assert!(effective_melee_damage(&soldier) > 0.0);
        }
    }

    #[test]
    fn squad_formation_offsets_are_stable_and_within_a_fixed_ring() {
        let home = [123.5, 72.0, -560.5];
        for id in 0..255u8 {
            let mut uuid = [0u8; 16];
            uuid[0] = id;
            uuid[14] = id.wrapping_mul(13);
            let target = formation_position(home, uuid, Some([7; 16]));
            assert_eq!(target, formation_position(home, uuid, Some([7; 16])));
            assert!(near(home, target, 9.));
            assert_eq!(target[1], home[1]);
        }
    }
}
