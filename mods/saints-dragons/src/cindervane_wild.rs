//! Wild social behavior from CindervaneBrain.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::IntArray;
use moddedmc_api::{
    abi::{NavigationQuery, Vec3},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::goal_phase,
    tick_count,
};

use crate::{
    CINDERVANE, CONTENT, ENTITIES, MOB_AI, MOBS, TAGS, appearance::Appearance, eggs, flight,
    pack_flight, taming,
};

pub const SOCIAL: u64 = 40;
pub const DRINK: u64 = 41;
pub(crate) const PARENT: &str = "saintsdragons:parent";
pub(crate) const PACK: &str = "saintsdragons:pack";
pub(crate) const PACK_RADIUS: f64 = 48.0;
const PACK_CAPACITY: usize = 4;

#[derive(Clone, Copy, Default, PartialEq)]
struct Follow {
    next_search: u64,
    target: Option<i32>,
    protecting: bool,
    baby: bool,
}

impl Follow {
    // Java uses independent parent and pack behaviours. An age transition must
    // never carry the other behaviour's target or search cooldown into this one.
    fn search_due(&mut self, now: u64, baby: bool) -> bool {
        if self.baby != baby {
            self.baby = baby;
            self.target = None;
            self.next_search = 0;
        }
        now >= self.next_search
    }
}

static FOLLOW: LazyLock<Mutex<HashMap<i32, Follow>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn forget(id: i32) {
    FOLLOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    DRINKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub(crate) fn link(mob: Entity<'_>, key: &str) -> Option<[u8; 16]> {
    let data = fastnbt::from_bytes::<HashMap<String, IntArray>>(&mob.data(key)?).ok()?;
    let uuid = data.get("uuid")?;
    if uuid.len() != 4 {
        return None;
    }
    let mut bytes = [0; 16];
    for (dst, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(uuid.iter()) {
        dst.copy_from_slice(&value.to_be_bytes());
    }
    Some(bytes)
}

pub(crate) fn save_link(mob: Entity<'_>, key: &str, uuid: Option<[u8; 16]>) {
    if link(mob, key) == uuid {
        return;
    }
    let mut data = HashMap::new();
    if let Some(uuid) = uuid {
        data.insert(
            "uuid",
            IntArray::new(
                uuid.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|part| i32::from_be_bytes(*part))
                    .collect(),
            ),
        );
    }
    if let Ok(nbt) = fastnbt::to_bytes(&data) {
        mob.set_data(key, &nbt);
    }
}

fn adult(mob: Entity<'_>) -> bool {
    MOBS.get()
        .is_some_and(|mobs| mobs.kind(mob) == Some(CINDERVANE))
        && mob.flags() & ENTITY_ALIVE != 0
        && !eggs::is_juvenile(mob)
}

pub(crate) fn pack_member(mob: Entity<'_>) -> bool {
    adult(mob) && !taming::is_tamed(mob)
}

pub(crate) fn clear_ineligible_link(mob: Entity<'_>) {
    if !pack_member(mob) {
        save_link(mob, PACK, None);
    }
}

// CindervaneTargetingBehaviour searches the dragon's entire inflated body.
fn pack_threat_candidates(
    bounds: Option<([f64; 3], [f64; 3])>,
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let Some((min, max)) =
        bounds.and_then(|(min, max)| inflate_capacity_bounds(min, max, PACK_RADIUS))
    else {
        return Vec::new();
    };
    query(
        min,
        max,
        source,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
}

// The stored leader's usable threat takes precedence; only then search the
// complete nearby list, in the order returned by the existing entity API.
fn first_pack_threat(
    source: i32,
    leader: Option<i32>,
    query: impl FnOnce() -> Vec<i32>,
    mut threat: impl FnMut(i32) -> Option<i32>,
) -> Option<i32> {
    if let Some(leader) = leader.filter(|&id| id != source)
        && let Some(target) = threat(leader)
    {
        return Some(target);
    }
    query().into_iter().find_map(threat)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    flight::length_squared(flight::offset(a, b))
}

pub(crate) fn parent_minimum(a: f64, b: f64) -> f64 {
    (2.75_f64.max((a + b) * 0.5 + 1.5)).powi(2)
}

fn width(mob: Entity<'_>) -> f64 {
    mob.body().map_or(0.0, |body| body.max[0] - body.min[0])
}

/// DragonEntity.tickFamily checks for a lost parent before the adoption cooldown.
/// An unresolved UUID (including a dragon in a binder) is not a death notice.
fn select_parent(
    state: &mut Follow,
    now: u64,
    child: i32,
    assigned: Option<[u8; 16]>,
    resolve: impl FnOnce([u8; 16]) -> Option<(i32, Option<f32>)>,
    clear: impl FnOnce(),
    adopt: impl FnOnce() -> Option<i32>,
) -> Option<i32> {
    if let Some(uuid) = assigned {
        let (id, health) = resolve(uuid)?;
        // DragonSocialMemory.joinFamily also rejects self-links. The native
        // death animation exposes zero health only while the parent is loaded.
        if id != child && health != Some(0.0) {
            return Some(id);
        }
        clear();
    }
    if now < state.next_search {
        return None;
    }
    state.next_search = now + 60 + child.rem_euclid(20) as u64;
    adopt()
}

fn find_parent(world: World<'_>, mob: Entity<'_>, state: &mut Follow, now: u64) -> Option<i32> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    select_parent(
        state,
        now,
        mob.id(),
        crate::family::assigned_parent(mob),
        |uuid| {
            let id = mobs.by_uuid(world, &uuid)?;
            entities.with_entity(world, id, |parent| {
                (mobs.kind(parent) == Some(CINDERVANE) && mobs.uuid(parent) == Some(uuid))
                    .then(|| (id, mobs.health(parent).map(|(hp, _)| hp)))
            })?
        },
        || save_link(mob, PARENT, None),
        || mobs.by_uuid(world, &crate::family::mother(world, mob)?),
    )
}

#[derive(Clone, Copy)]
struct Member {
    id: i32,
    uuid: [u8; 16],
    leader: Option<[u8; 16]>,
    female: bool,
    health: f32,
}

fn member(mob: Entity<'_>) -> Option<Member> {
    let mobs = MOBS.get()?;
    if !pack_member(mob) {
        return None;
    }
    let (hp, max) = mobs.health(mob)?;
    Some(Member {
        id: mob.id(),
        uuid: mobs.uuid(mob)?,
        leader: link(mob, PACK),
        female: Appearance::is_female(mob),
        health: hp / max.max(1.0),
    })
}

fn better(candidate: Member, current: Member) -> bool {
    let priority = |m: Member| (m.health * 100.0).round() as i32;
    priority(candidate) > priority(current)
        || (priority(candidate) == priority(current)
            && if (candidate.health - current.health).abs() > 0.0001 {
                candidate.health > current.health
            } else {
                candidate.uuid < current.uuid
            })
}

fn inflate_capacity_bounds(
    min: [f64; 3],
    max: [f64; 3],
    radius: f64,
) -> Option<([f64; 3], [f64; 3])> {
    if !radius.is_finite()
        || radius < 0.0
        || min
            .into_iter()
            .zip(max)
            .any(|(lo, hi)| !lo.is_finite() || !hi.is_finite() || lo > hi)
    {
        return None;
    }
    let min = min.map(|v| v - radius);
    let max = max.map(|v| v + radius);
    min.into_iter()
        .chain(max)
        .all(f64::is_finite)
        .then_some((min, max))
}

// DragonPackFollowBehaviour.hasCapacity counts followers around the candidate,
// not around the dragon seeking a leader.
fn capacity(
    candidate: Member,
    me: Member,
    bounds: Option<([f64; 3], [f64; 3])>,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    mut sample: impl FnMut(i32) -> Option<Member>,
) -> bool {
    // Invalid raw host geometry otherwise looks like an empty candidate query.
    let Some((min, max)) =
        bounds.and_then(|(min, max)| inflate_capacity_bounds(min, max, PACK_RADIUS))
    else {
        return false;
    };
    let mut followers = 0;
    let mut rank = 0;
    for id in query(
        min,
        max,
        candidate.id,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        let Some(follower) = sample(id) else {
            continue;
        };
        if follower.uuid != candidate.uuid && follower.leader == Some(candidate.uuid) {
            followers += 1;
            // Lexicographic unsigned bytes match Java's unsigned UUID comparison.
            rank += usize::from(follower.uuid != me.uuid && follower.uuid < me.uuid);
        }
    }
    if me.leader == Some(candidate.uuid) {
        followers < PACK_CAPACITY || rank < PACK_CAPACITY - 1
    } else {
        followers < PACK_CAPACITY - 1
    }
}

// Initial leader discovery uses the seeking member's entire inflated body.
// The capacity check subsequently performs its own candidate-centred query.
fn leader_candidates(
    bounds: Option<([f64; 3], [f64; 3])>,
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    sample: impl FnMut(i32) -> Option<Member>,
) -> Vec<Member> {
    let Some((min, max)) =
        bounds.and_then(|(min, max)| inflate_capacity_bounds(min, max, PACK_RADIUS))
    else {
        return Vec::new();
    };
    query(
        min,
        max,
        source,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .filter_map(sample)
    .collect()
}

/// DragonPackFollowBehaviour.resolveLeader: male leaders, health priority, UUID tiebreak,
/// and at most three followers. Existing valid assignments take precedence.
fn find_leader(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let me = member(mob)?;
    let usable = |m: Member| {
        !m.female
            && m.leader.is_none_or(|uuid| uuid == m.uuid)
            && capacity(
                m,
                me,
                entities
                    .with_entity(world, m.id, |candidate| {
                        if MOBS.get()?.uuid(candidate)? != m.uuid {
                            return None;
                        }
                        candidate.body().map(|body| (body.min, body.max))
                    })
                    .flatten(),
                |min, max, except, exclude| {
                    entities.entities_matching(world, min, max, except, exclude)
                },
                |id| entities.with_entity(world, id, member).flatten(),
            )
    };
    let selected = me
        .leader
        .filter(|uuid| *uuid != me.uuid)
        .and_then(|uuid| MOBS.get()?.by_uuid(world, &uuid))
        .and_then(|id| entities.with_entity(world, id, member).flatten())
        .filter(|m| usable(*m))
        .or_else(|| {
            let others = leader_candidates(
                mob.body().map(|body| (body.min, body.max)),
                mob.id(),
                |min, max, except, exclude| {
                    entities.entities_matching(world, min, max, except, exclude)
                },
                |id| entities.with_entity(world, id, member).flatten(),
            );
            let mut best = (!me.female).then_some(me);
            for candidate in others.iter().copied().filter(|m| usable(*m)) {
                if best.is_none_or(|current| better(candidate, current)) {
                    best = Some(candidate);
                }
            }
            best.filter(|m| m.id != me.id)
        });
    save_link(mob, PACK, Some(selected.map_or(me.uuid, |m| m.uuid)));
    selected.map(|m| m.id)
}

/// CindervaneAutonomousFlightBehaviour.isGroundedPackFollower.
pub fn assigned_follower(mob: Entity<'_>) -> bool {
    pack_member(mob)
        && link(mob, PACK)
            .is_some_and(|leader| MOBS.get().and_then(|m| m.uuid(mob)) != Some(leader))
}

/// CindervanePackFollowBehaviour and DragonFollowParentBehaviour.
/// Ground paths stop explicitly at the released arrival thresholds.
pub fn social(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    let baby = eggs::is_juvenile(mob);
    clear_ineligible_link(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        pack_flight::stop(mob.id());
        return false;
    }
    if taming::is_tamed(mob)
        || ai.target(mob).is_some()
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || eggs::water_at(world, flight::cell(view.position))
        || flight::autonomous_landing(mob.id()).is_some()
    {
        return false;
    }
    if protecting(mob.id()) {
        if !view.on_ground && pack_flight::landing(mob.id()).is_some() {
            return match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => true,
                goal_phase::START | goal_phase::TICK => {
                    pack_flight::land(world, mob, view, None);
                    false
                }
                _ => false,
            };
        }
        return false;
    }
    let now = tick_count();
    let mut state = FOLLOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mob.id())
        .copied()
        .unwrap_or_default();
    // Java refreshes immediately when a previously cached leader becomes
    // unavailable, even if the normal refresh deadline has not elapsed.
    if !baby && let Some(target) = state.target {
        let valid = entities
            .with_entity(world, target, |other| {
                member(other).is_some_and(|m| {
                    Some(m.uuid) == link(mob, PACK)
                        && !m.female
                        && m.leader.is_none_or(|uuid| uuid == m.uuid)
                })
            })
            .unwrap_or(false);
        if !valid {
            state.target = None;
            state.next_search = 0;
        }
    }
    let mut resolve_parent = false;
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        let previous = state;
        let due = state.search_due(now, baby);
        if baby {
            state.target = find_parent(world, mob, &mut state, now);
            resolve_parent = phase == goal_phase::CAN_START || state.target != previous.target;
        } else if due {
            state.target = find_leader(world, mob);
            let delay = if state.target.is_none() { 20 } else { 60 };
            state.next_search = now + delay + crate::ai::random(11);
        }
        if state != previous {
            FOLLOW
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mob.id(), state);
        }
    }
    let target = state.target.and_then(|target| {
        entities
            .with_entity(world, target, |other| {
                if !adult(other) || (!baby && !pack_member(other)) {
                    return None;
                }
                let other_view = other.view()?;
                let body = other.body()?;
                if resolve_parent && !crate::family::parent_in_range(&mob.body()?, &body) {
                    return None;
                }
                let airborne = !baby
                    && !other_view.on_ground
                    && flight::autonomous_landing(other.id()) != Some(true)
                    && (flight::autonomous_landing(other.id()) == Some(false)
                        || (1..=4)
                            .all(|y| flight::clear_body(world, body, [0.0, -f64::from(y), 0.0])));
                Some((
                    pack_flight::Leader {
                        id: other.id(),
                        view: other_view,
                        height: body.max[1] - body.min[1],
                        airborne,
                    },
                    if baby {
                        parent_minimum(width(mob), width(other))
                    } else {
                        100.0
                    },
                ))
            })
            .flatten()
    });
    let following_air = !baby && pack_flight::landing(mob.id()).is_some();
    if !baby {
        let leader = target.map(|(leader, _)| leader);
        if let Some(leader) = leader.filter(|leader| {
            leader.airborne && distance(view.position, leader.view.position) <= PACK_RADIUS.powi(2)
        }) {
            return match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => {
                    !view.on_ground
                        || mob.body().is_some_and(|body| {
                            (1..=8)
                                .all(|y| flight::clear_body(world, body, [0.0, f64::from(y), 0.0]))
                        })
                }
                goal_phase::START | goal_phase::TICK => {
                    ai.stop(mob);
                    pack_flight::follow(world, mob, view, leader);
                    false
                }
                _ => false,
            };
        }
        if following_air && !view.on_ground {
            return match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => true,
                goal_phase::START | goal_phase::TICK => {
                    pack_flight::land(world, mob, view, leader);
                    false
                }
                _ => false,
            };
        }
        if following_air {
            pack_flight::stop(mob.id());
        }
    }
    let Some((leader, minimum)) = target else {
        return false;
    };
    if !baby && !leader.view.on_ground {
        return false;
    }
    let at = leader.view.position;
    let d = distance(view.position, at);
    let in_range = if baby {
        d >= minimum && (phase != goal_phase::CONTINUE || d <= 576.0)
    } else {
        d > minimum && d <= PACK_RADIUS.powi(2)
    };
    match phase {
        goal_phase::CAN_START => in_range && (baby || d > 400.0),
        goal_phase::CONTINUE => in_range,
        goal_phase::START | goal_phase::TICK => {
            ai.look_at(mob, at);
            if !in_range || (baby && d < minimum * 1.2) {
                ai.stop(mob);
            } else if phase == goal_phase::START || now.is_multiple_of(8) || !ai.navigating(mob) {
                ai.walk_to(mob, at, if baby { 1.15 } else { 1.0 });
            }
            false
        }
        _ => false,
    }
}

pub fn protecting(id: i32) -> bool {
    FOLLOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .is_some_and(|state| state.protecting)
}

/// CindervaneTargetingBehaviour: a female protects her assigned babies; other wild adults
/// assist nearby packmates. Poll on staggered ticks so crowds do not search every tick.
pub fn defend(world: World<'_>, mob: Entity<'_>) -> Option<(bool, Option<i32>)> {
    let (entities, mobs, ai, view) = (ENTITIES.get()?, MOBS.get()?, MOB_AI.get()?, mob.view()?);
    if !pack_member(mob) {
        if let Some(state) = FOLLOW
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&mob.id())
        {
            state.protecting = false;
        }
        return None;
    }
    if !(tick_count() + mob.id() as u64).is_multiple_of(10) {
        return None;
    }
    let usable = |id, range: f64| {
        entities
            .with_entity(world, id, |other| {
                crate::abilities::enemy(world, mob, other)
                    && mobs.kind(other) != Some(CINDERVANE)
                    && other
                        .view()
                        .is_some_and(|v| distance(view.position, v.position) <= range.powi(2))
            })
            .unwrap_or(false)
    };
    let threat = crate::family::defend(world, mob);
    FOLLOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(mob.id())
        .or_default()
        .protecting = threat.is_some();
    if let Some(threat) = threat {
        return Some((true, threat));
    }
    let leader = link(mob, PACK).and_then(|uuid| mobs.by_uuid(world, &uuid));
    let threat_from = |id| {
        let pair = entities.with_entity(world, id, |other| {
            pack_member(other).then(|| (ai.target(other), ai.last_hurt_by(other).map(|(id, _)| id)))
        });
        let (target, attacker) = pair.flatten()?;
        [target, attacker]
            .into_iter()
            .flatten()
            .find(|id| usable(*id, 72.0))
    };
    Some((
        false,
        first_pack_threat(
            mob.id(),
            leader,
            || {
                pack_threat_candidates(
                    mob.body().map(|body| (body.min, body.max)),
                    mob.id(),
                    |min, max, except, exclude| {
                        entities.entities_matching(world, min, max, except, exclude)
                    },
                )
            },
            threat_from,
        ),
    ))
}

#[derive(Clone, Copy)]
struct DrinkSite {
    water: moddedmc_api::Pos,
    stance: [f64; 3],
}

#[derive(Clone, Copy, Default)]
struct DrinkState {
    next: u64,
    site: Option<DrinkSite>,
    route_target: Option<[f64; 3]>,
    deadline: u64,
    align: Option<u64>,
    drinking: bool,
}

static DRINKS: LazyLock<Mutex<HashMap<i32, DrinkState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn drinking(id: i32) -> bool {
    DRINKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .is_some_and(|state| state.drinking)
}

fn dry(world: World<'_>, at: [f64; 3]) -> bool {
    let pos = flight::cell(at);
    let support = moddedmc_api::Pos {
        y: pos.y - 1,
        ..pos
    };
    if world.fluid_id(pos).as_deref() != Some("minecraft:empty")
        || world.fluid_id(support).as_deref() != Some("minecraft:empty")
        || !world.face_sturdy(support, 1)
    {
        return false;
    }
    let (Some(content), Some(tags)) = (CONTENT.get(), TAGS.get()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[support], &mut state)
        && content.describe_state(state[0]).is_some_and(|state| {
            let id = state.split('[').next().unwrap_or(&state);
            !tags.contains("block", "minecraft:leaves", id)
        })
}

fn source(world: World<'_>, pos: moddedmc_api::Pos) -> bool {
    let above = moddedmc_api::Pos {
        y: pos.y + 1,
        ..pos
    };
    world.fluid_id(pos).as_deref() == Some("minecraft:water")
        && world.fluid_id(above).as_deref() == Some("minecraft:empty")
        && world
            .collision_shape(above)
            .is_some_and(|shape| shape.is_empty())
}

fn water_surface(pos: moddedmc_api::Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.0,
        f64::from(pos.z) + 0.5,
    ]
}

fn drink_profile(kind: &str) -> (f64, i32, u64) {
    match kind {
        "saintsdragons:ignivorus" => (7.5, 20, 140),
        "saintsdragons:raevyx" => (5.5, 12, 100),
        _ => (4.5, 12, 80),
    }
}

fn in_reach(at: [f64; 3], water: [f64; 3], reach: f64) -> bool {
    (at[0] - water[0]).hypot(at[2] - water[2]) <= reach && (at[1] - water[1]).abs() <= 2.5
}

/// DragonDrinkBehaviour.findSites: search loaded source water and keep a bounded
/// set of dry stances before asking the native navigator to preview a route.
fn drink_sites(world: World<'_>, mob: Entity<'_>, reach: f64, radius: i32) -> Vec<DrinkSite> {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return Vec::new();
    };
    let origin = flight::cell(view.position);
    let downward = 4.max((body.max[1] - body.min[1]).ceil() as i32 + 2);
    let stance_distance = if reach > 4.5 { reach.floor() as i32 } else { 3 };
    let diagonal = if reach > 4.5 {
        (reach / std::f64::consts::SQRT_2).floor() as i32
    } else {
        2
    };
    let already_dry = dry(world, view.position);
    let mut sites = Vec::new();
    for r in 0_i32..=radius {
        for dx in -r..=r {
            for dz in -r..=r {
                if dx.abs().max(dz.abs()) != r || dx * dx + dz * dz > radius * radius {
                    continue;
                }
                for dy in (-downward..=4).rev() {
                    let water = moddedmc_api::Pos {
                        x: origin.x + dx,
                        y: origin.y + dy,
                        z: origin.z + dz,
                    };
                    if !source(world, water) {
                        continue;
                    }
                    let surface = water_surface(water);
                    if already_dry && in_reach(view.position, surface, reach) {
                        return vec![DrinkSite {
                            water,
                            stance: view.position,
                        }];
                    }
                    for (x, z) in [
                        (stance_distance, 0),
                        (-stance_distance, 0),
                        (0, stance_distance),
                        (0, -stance_distance),
                        (diagonal, diagonal),
                        (diagonal, -diagonal),
                        (-diagonal, diagonal),
                        (-diagonal, -diagonal),
                    ] {
                        for y in -2..=2 {
                            let stance = [
                                surface[0] + f64::from(x),
                                surface[1] + f64::from(y),
                                surface[2] + f64::from(z),
                            ];
                            if in_reach(stance, surface, reach)
                                && dry(world, stance)
                                && flight::clear_body(
                                    world,
                                    body,
                                    flight::offset(stance, view.position),
                                )
                            {
                                sites.push(DrinkSite { water, stance });
                                if sites.len() == 12 {
                                    return sites;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    sites
}

fn reachable_drink_site(
    sites: impl IntoIterator<Item = DrinkSite>,
    current: [f64; 3],
    mut route_endpoint: impl FnMut(DrinkSite) -> Option<[f64; 3]>,
) -> Option<(DrinkSite, Option<[f64; 3]>)> {
    sites.into_iter().find_map(|mut site| {
        if site.stance == current {
            return Some((site, None));
        }
        let target = site.stance;
        site.stance = route_endpoint(site)?;
        Some((site, Some(target)))
    })
}

fn drink_path(target: [f64; 3]) -> NavigationQuery {
    NavigationQuery {
        target: Vec3(target),
        max_nodes: 64,
        avoid_water: true,
    }
}

/// DragonDrinkBehaviour: approach at .65, align 15 ticks, play the 80-tick drinking clip,
/// then wait 1200–2400 ticks (100 on failure).
pub fn drink(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(view)) = (MOB_AI.get(), MOBS.get(), mob.view()) else {
        return false;
    };
    let now = tick_count();
    let kind = mobs.kind(mob).unwrap_or_default();
    let ignivorus = kind == "saintsdragons:ignivorus";
    let raevyx = kind == "saintsdragons:raevyx";
    let (reach, radius, duration) = drink_profile(kind);
    let mut state = DRINKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mob.id())
        .copied()
        .unwrap_or_default();
    let eligible = (if ignivorus || raevyx {
        mob.flags() & ENTITY_ALIVE != 0
            && !eggs::is_juvenile(mob)
            && !crate::stun::ignivorus_stunned(mob)
            && !crate::stun::raevyx_stunned(mob)
            && !(if ignivorus {
                crate::combat_ignivorus::rescue_blocked(mob)
            } else {
                crate::combat_raevyx::rescue_blocked(mob)
            })
            && crate::roost::sleep_clip(mob.id()).is_none()
            && (!taming::is_tamed(mob) || taming::order_name(mob) == "wander")
    } else {
        pack_member(mob)
    }) && ai.target(mob).is_none()
        && mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && !flight::active(mob.id())
        && !eggs::water_at(world, flight::cell(view.position));
    let result = match phase {
        goal_phase::CAN_START if eligible && view.on_ground && now >= state.next => {
            let selected = reachable_drink_site(
                drink_sites(world, mob, reach, radius),
                view.position,
                |site| {
                    let route = ai.navigation_route(mob, drink_path(site.stance))?;
                    let endpoint = route.endpoint.0;
                    (dry(world, endpoint) && in_reach(endpoint, water_surface(site.water), reach))
                        .then_some(endpoint)
                },
            );
            state.site = selected.map(|(site, _)| site);
            state.route_target = selected.and_then(|(_, target)| target);
            state.next = now + 100;
            state.site.is_some()
        }
        goal_phase::CONTINUE => {
            eligible
                && state.site.is_some_and(|site| source(world, site.water))
                && now < state.deadline
        }
        goal_phase::START => {
            state.deadline = now + 240;
            state.align = None;
            ai.stop(mob);
            if let (Some(site), Some(target)) = (state.site, state.route_target)
                && (!dry(world, site.stance)
                    || !source(world, site.water)
                    || !ai.follow_navigation_route(mob, drink_path(target), site.stance, 0.65))
            {
                state.deadline = now;
            }
            false
        }
        goal_phase::TICK => {
            if let Some(site) = state.site.filter(|_| now < state.deadline) {
                let water = water_surface(site.water);
                if view.on_ground
                    && dry(world, view.position)
                    && in_reach(view.position, water, reach)
                {
                    ai.stop(mob);
                    ai.look_at(mob, water);
                    let yaw = (water[2] - view.position[2])
                        .atan2(water[0] - view.position[0])
                        .to_degrees() as f32
                        - 90.0;
                    let delta = (yaw - view.yaw + 180.0).rem_euclid(360.0) - 180.0;
                    let turned = view.yaw + delta.clamp(-10.0, 10.0);
                    mob.change(&moddedmc_api::entities::EntityChange {
                        mask: moddedmc_api::entities::SET_YAW
                            | moddedmc_api::entities::SET_BODY_YAW
                            | moddedmc_api::entities::SET_HEAD_YAW,
                        yaw: turned,
                        body_yaw: turned,
                        head_yaw: turned,
                        ..Default::default()
                    });
                    let align = *state.align.get_or_insert(now + 15);
                    if now >= align && !state.drinking {
                        state.drinking = true;
                        state.deadline = now + duration;
                        state.next = state.deadline + 1200 + crate::ai::random(1201);
                    }
                } else if state.align.is_some() {
                    state.deadline = now;
                    state.next = now + 100;
                } else if !ai.navigating(mob) {
                    state.deadline = now;
                }
            }
            false
        }
        goal_phase::STOP => {
            if !state.drinking || now < state.deadline {
                state.next = now + 100;
            }
            state.drinking = false;
            state.site = None;
            ai.stop(mob);
            false
        }
        _ => false,
    };
    if phase != goal_phase::CONTINUE {
        DRINKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mob.id(), state);
    }
    result
}

#[cfg(test)]
mod parent_search_tests {
    use super::{Follow, select_parent};
    use crate::family::parent_in_range;
    use moddedmc_api::entities::EntityBody;

    #[test]
    fn assigned_parent_never_competes_with_nearby_females() {
        let uuid = [7; 16];
        for ids in [(100..=700).collect::<Vec<_>>(), (100..=700).rev().collect()] {
            for health in [Some(42.0), None] {
                let selected = select_parent(
                    &mut Follow::default(),
                    10,
                    42,
                    Some(uuid),
                    |key| {
                        assert_eq!(key, uuid);
                        ids.iter()
                            .copied()
                            .find(|&id| id == 700)
                            .map(|id| (id, health))
                    },
                    || panic!("live or unknown health must preserve the assignment"),
                    || panic!("only unassigned juveniles search for a female"),
                );
                assert_eq!(selected, Some(700));
            }
        }
    }

    #[test]
    fn unloaded_parent_can_return_before_the_next_adoption_check() {
        let mut state = Follow::default();
        for (now, loaded) in [(10, None), (11, Some(700))] {
            let selected = select_parent(
                &mut state,
                now,
                42,
                Some([7; 16]),
                |_| loaded.map(|id| (id, Some(42.0))),
                || panic!("unloading is not a death"),
                || panic!("must not replace the missing parent or erase it on an empty search"),
            );
            assert_eq!(selected, loaded);
            assert_eq!(state.next_search, 0);
        }
    }

    #[test]
    fn death_and_self_links_allow_adoption_but_do_not_reset_its_cooldown() {
        for (parent, health) in [(700, Some(0.0)), (42, Some(20.0))] {
            let mut state = Follow::default();
            let mut cleared = false;
            let selected = select_parent(
                &mut state,
                10,
                42,
                Some([7; 16]),
                |_| Some((parent, health)),
                || cleared = true,
                || Some(699),
            );
            assert!(cleared);
            assert_eq!(selected, Some(699));
            assert_eq!(state.next_search, 72);
            let mut cleared = false;
            assert_eq!(
                select_parent(
                    &mut state,
                    71,
                    42,
                    Some([9; 16]),
                    |_| Some((699, Some(0.0))),
                    || cleared = true,
                    || panic!("adopted too early"),
                ),
                None
            );
            assert!(cleared);
            assert_eq!(
                select_parent(
                    &mut state,
                    72,
                    42,
                    None,
                    |_| panic!("no assigned UUID"),
                    || panic!("no assignment to clear"),
                    || Some(701),
                ),
                Some(701)
            );
        }
    }

    #[test]
    fn distant_adult_cannot_start_following_until_its_body_intersects() {
        let baby = EntityBody {
            min: [-0.5, 0.0, -0.5],
            max: [0.5, 2.0, 0.5],
            ..Default::default()
        };
        for (axis, low, high) in [(0, -20.5, 20.5), (1, -8.0, 10.0), (2, -20.5, 20.5)] {
            let mut adult = baby;
            adult.min[axis] = high;
            adult.max[axis] = high + 2.0;
            assert!(!parent_in_range(&baby, &adult));
            adult.min[axis] -= 0.01;
            assert!(parent_in_range(&baby, &adult));
            adult.min[axis] = low - 2.0;
            adult.max[axis] = low;
            assert!(!parent_in_range(&baby, &adult));
            adult.max[axis] += 0.01;
            assert!(parent_in_range(&baby, &adult));
        }
    }
}

#[cfg(test)]
mod pack_capacity_tests {
    use super::{Member, capacity, inflate_capacity_bounds, leader_candidates};

    fn test_member(id: i32, key: u8, leader: Option<[u8; 16]>) -> Member {
        Member {
            id,
            uuid: [key; 16],
            leader,
            female: false,
            health: 1.0,
        }
    }

    #[test]
    fn capacity_counts_all_followers_in_the_candidate_box() {
        let candidate = test_member(42, 250, None);
        let me = test_member(43, 128, None);
        let bounds = Some(([47.5, 80.0, -0.5], [48.5, 83.0, 0.5]));
        // Three linked followers at x=80 are outside the member's old x<=48
        // search, and appear after 297 unrelated mock-returned candidates.
        let x = |id| if id >= 1297 { 80.0 } else { 0.0 };
        for (last, expected) in [(1299, false), (1298, true)] {
            assert_eq!(
                capacity(
                    candidate,
                    me,
                    bounds,
                    |min, max, except, exclude| {
                        assert_eq!(min, [-0.5, 32.0, -48.5]);
                        assert_eq!(max, [96.5, 131.0, 48.5]);
                        assert_eq!(except, candidate.id);
                        assert_eq!(
                            exclude,
                            moddedmc_api::abi::ENTITY_NON_LIVING
                                | moddedmc_api::abi::ENTITY_IS_PLAYER
                        );
                        (1000..=last)
                            .filter(|&id| x(id) >= min[0] && x(id) <= max[0])
                            .collect()
                    },
                    |id| {
                        if id >= 1297 {
                            let key = u8::try_from(id - 1296).unwrap();
                            Some(test_member(id, key, Some(candidate.uuid)))
                        } else {
                            None
                        }
                    },
                ),
                expected
            );
        }
    }

    #[test]
    fn assigned_member_uses_total_capacity_then_unsigned_rank() {
        let candidate = test_member(42, 250, None);
        let me = test_member(43, 128, Some(candidate.uuid));
        let allowed = |ids| {
            capacity(
                candidate,
                me,
                Some(([-1.0; 3], [1.0; 3])),
                |_, _, _, _| ids,
                |id| {
                    let key = match id {
                        1 => 1,
                        2 => 2,
                        3 => 127,
                        4 => 129,
                        43 => return Some(me),
                        42 => return Some(candidate),
                        _ => return None,
                    };
                    Some(test_member(id, key, Some(candidate.uuid)))
                },
            )
        };
        // An assigned member outside the candidate box retains a link at
        // exactly three local followers, even when all their UUIDs rank lower.
        assert!(allowed(vec![1, 2, 3]));
        assert!(!allowed(vec![1, 2, 3, 4]));
        // Include the member when intersecting, but never in its own rank.
        assert!(allowed(vec![1, 2, 43, 4]));
        assert!(!allowed(vec![1, 2, 3, 43]));
        assert!(allowed(vec![1, 2, 43, 42]));
    }

    #[test]
    fn absent_candidate_body_cannot_admit_a_new_or_assigned_follower() {
        let candidate = test_member(42, 250, None);
        for leader in [None, Some(candidate.uuid)] {
            let me = test_member(43, 128, leader);
            assert!(!capacity(
                candidate,
                me,
                None,
                |_, _, _, _| panic!("no candidate body"),
                |_| panic!("no candidate query"),
            ));
        }
    }

    #[test]
    fn malformed_or_overflowing_candidate_bounds_fail_closed() {
        let candidate = test_member(42, 250, None);
        let me = test_member(43, 128, None);
        for bounds in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(!capacity(
                candidate,
                me,
                Some(bounds),
                |_, _, _, _| panic!("invalid candidate body"),
                |_| panic!("no candidate query"),
            ));
        }
        // The production radius is 48; exercise the shared arithmetic guard
        // with a finite radius large enough to overflow expanded bounds.
        let extremes = ([-f64::MAX, 0.0, 0.0], [f64::MAX, 1.0, 1.0]);
        assert!(inflate_capacity_bounds(extremes.0, extremes.1, f64::MAX).is_none());
        assert!(inflate_capacity_bounds([0.0; 3], [1.0; 3], -1.0).is_none());
    }

    #[test]
    fn initial_leader_discovery_preserves_complete_candidate_order() {
        // Two qualifying candidates after 298 unrelated IDs lie outside the old
        // x<=48 point box, but within the member's actual inflated body.
        let ids: Vec<_> = (1000..1298).chain([1299, 1298]).collect();
        let x = |id| if id >= 1298 { 49.0 } else { 0.0 };
        let actual = leader_candidates(
            Some(([-1.0, 70.0, -1.0], [2.0, 73.0, 1.0])),
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [-49.0, 22.0, -49.0]);
                assert_eq!(max, [50.0, 121.0, 49.0]);
                assert_eq!(except, 42);
                assert_eq!(
                    exclude,
                    moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                );
                ids.into_iter()
                    .filter(|&id| x(id) >= min[0] && x(id) <= max[0])
                    .collect()
            },
            |id| (id >= 1298).then(|| test_member(id, u8::try_from(id - 1297).unwrap(), None)),
        );
        assert_eq!(
            actual.iter().map(|member| member.id).collect::<Vec<_>>(),
            vec![1299, 1298]
        );
    }

    #[test]
    fn initial_leader_discovery_does_not_query_missing_or_invalid_bounds() {
        for bounds in [
            None,
            Some(([f64::NAN, 0.0, 0.0], [1.0; 3])),
            Some(([0.0, 2.0, 0.0], [1.0; 3])),
        ] {
            assert!(
                leader_candidates(
                    bounds,
                    42,
                    |_, _, _, _| panic!("no valid member body"),
                    |_| panic!("no candidate query"),
                )
                .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod pack_threat_tests {
    use super::{first_pack_threat, pack_threat_candidates};

    #[test]
    fn pack_threat_fallback_keeps_the_complete_body_and_candidate_order() {
        let ids: Vec<_> = (1000..1298).chain([1299, 1298]).collect();
        let x = |id| if id >= 1298 { 49.0 } else { 0.0 };
        let mut seen = Vec::new();
        let target = first_pack_threat(
            42,
            Some(99),
            || {
                pack_threat_candidates(
                    Some(([-1.0, 70.0, -1.0], [2.0, 73.0, 1.0])),
                    42,
                    |min, max, except, exclude| {
                        assert_eq!(min, [-49.0, 22.0, -49.0]);
                        assert_eq!(max, [50.0, 121.0, 49.0]);
                        assert_eq!(except, 42);
                        assert_eq!(
                            exclude,
                            moddedmc_api::abi::ENTITY_NON_LIVING
                                | moddedmc_api::abi::ENTITY_IS_PLAYER
                        );
                        ids.into_iter()
                            .filter(|&id| x(id) >= min[0] && x(id) <= max[0])
                            .collect()
                    },
                )
            },
            |id| {
                seen.push(id);
                match id {
                    1299 => Some(88),
                    1298 => Some(89),
                    _ => None,
                }
            },
        );
        assert_eq!(target, Some(88));
        let expected: Vec<_> = std::iter::once(99)
            .chain(1000..1298)
            .chain([1299])
            .collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn stored_leader_short_circuits_fallback_and_self_is_not_a_leader() {
        assert_eq!(
            first_pack_threat(
                42,
                Some(99),
                || panic!("stored leader already has a usable threat"),
                |id| {
                    assert_eq!(id, 99);
                    Some(88)
                },
            ),
            Some(88)
        );
        assert_eq!(
            first_pack_threat(
                42,
                Some(42),
                || vec![99],
                |id| {
                    assert_eq!(id, 99);
                    Some(88)
                }
            ),
            Some(88)
        );
    }

    #[test]
    fn missing_or_malformed_pack_threat_body_does_not_query() {
        for bounds in [
            None,
            Some(([f64::NAN, 0.0, 0.0], [1.0; 3])),
            Some(([0.0, 2.0, 0.0], [1.0; 3])),
        ] {
            let candidates =
                pack_threat_candidates(bounds, 42, |_, _, _, _| panic!("invalid body"));
            assert!(candidates.is_empty());
        }
    }
}
