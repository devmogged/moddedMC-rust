//! Nulljaw's ordinary pack assignment and combat formation leader selection.
use crate::{
    ENTITIES, MOB_AI, MOBS,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    Pos,
    content::World,
    entities::{
        ENTITY_ALIVE, Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

pub const GOAL: u64 = 642;
pub const WANDER: u64 = 643;
pub const TEMPT: u64 = 645;
const KIND: &str = "saintsdragons:nulljaw";
type Uuid = [u8; 16];
#[derive(Clone, Copy)]
struct Member {
    id: i32,
    uuid: Uuid,
    leader: Option<Uuid>,
    health: f32,
    can_lead: bool,
}
#[derive(Default)]
struct Assignment {
    uuid: Uuid,
    leader: Option<Uuid>,
    next: u64,
    touched: u64,
}
static ASSIGNMENTS: LazyLock<Mutex<HashMap<i32, Assignment>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// The release stores packLeaderUuid on the living Java instance, not in its
// saved NBT. A restored native actor therefore starts with a new assignment.
// Check the UUID as well so a reused numeric actor ID cannot inherit a pack.
fn assignment(states: &HashMap<i32, Assignment>, id: i32, uuid: Uuid) -> Option<&Assignment> {
    states.get(&id).filter(|a| a.uuid == uuid)
}

fn assignment_mut(states: &mut HashMap<i32, Assignment>, id: i32, uuid: Uuid) -> &mut Assignment {
    let state = states.entry(id).or_insert_with(|| Assignment {
        uuid,
        ..Default::default()
    });
    if state.uuid != uuid {
        *state = Assignment {
            uuid,
            ..Default::default()
        };
    }
    state
}
type Point = [f64; 3];
#[derive(Default)]
struct Wander {
    target: Option<Point>,
    retry: u64,
    touched: u64,
}
static WANDERS: LazyLock<Mutex<HashMap<i32, Wander>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
#[derive(Clone, Copy)]
struct Tempt {
    player: Uuid,
    target: Option<Point>,
    refresh: u64,
}
static TEMPTS: LazyLock<Mutex<HashMap<i32, Tempt>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Default)]
struct OwnerFollow {
    target: Option<Point>,
    refresh: u64,
    catch_up: bool,
}

impl OwnerFollow {
    fn select(&mut self, target: Point, catch_up: bool, now: u64) -> (Point, bool) {
        if self
            .target
            .is_none_or(|last| length_squared(offset(last, target)) > 9.0)
            || now >= self.refresh
        {
            self.target = Some(target);
            self.catch_up = catch_up;
            self.refresh = now + if catch_up { 3 } else { 5 };
        }
        (self.target.unwrap_or(target), self.catch_up)
    }
}

static OWNER_FOLLOWS: LazyLock<Mutex<HashMap<i32, OwnerFollow>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Default)]
struct PackFollow {
    leader: Option<i32>,
    target: Option<Point>,
    modifier: f64,
    refresh: u64,
}

impl PackFollow {
    fn select(&mut self, leader: i32, target: Point, modifier: f64, now: u64) -> (Point, f64) {
        if self.leader != Some(leader)
            || self
                .target
                .is_none_or(|last| length_squared(offset(last, target)) > 9.0)
            || (modifier - self.modifier).abs() > 0.15
            || now >= self.refresh
        {
            self.leader = Some(leader);
            self.target = Some(target);
            self.modifier = modifier;
            self.refresh = now
                + if modifier >= 1.4 {
                    3
                } else if modifier >= 1.0 {
                    5
                } else {
                    7
                };
        }
        (self.target.unwrap_or(target), self.modifier)
    }
}

static PACK_FOLLOWS: LazyLock<Mutex<HashMap<i32, PackFollow>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn forget(id: i32) {
    ASSIGNMENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    PACK_FOLLOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    OWNER_FOLLOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    TEMPTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    WANDERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

fn participating(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|m| m.kind(mob)) == Some(KIND)
        && mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && !crate::taming::is_tamed(mob)
        && crate::taming::order_name(mob) != "stay"
}
fn member(mob: Entity<'_>) -> Option<Member> {
    let m = MOBS.get()?;
    let uuid = m.uuid(mob)?;
    let (hp, max) = m.health(mob)?;
    let female = crate::appearance::Appearance::is_female(mob);
    Some(Member {
        id: mob.id(),
        uuid,
        leader: assignment(
            &ASSIGNMENTS.lock().unwrap_or_else(PoisonError::into_inner),
            mob.id(),
            uuid,
        )
        .and_then(|a| a.leader),
        health: hp / max.max(1.0),
        can_lead: participating(mob) && !female,
    })
}

fn nearby(world: World<'_>, mob: Entity<'_>) -> Vec<Member> {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return Vec::new();
    };
    entities
        .entities_matching(
            world,
            body.min.map(|x| x - 28.0),
            body.max.map(|x| x + 28.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING
                | moddedmc_api::entities::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |e| participating(e).then(|| member(e)).flatten())
                .flatten()
        })
        .collect()
}
fn priority(m: Member) -> i32 {
    (m.health * 100.0).round() as i32
}
fn better(a: Member, b: Member) -> bool {
    priority(a) > priority(b)
        || (priority(a) == priority(b)
            && if (a.health - b.health).abs() > 0.0001 {
                a.health > b.health
            } else {
                a.uuid < b.uuid
            })
}
fn capacity(others: &[Member], me: Member, candidate: Member) -> bool {
    let followers = || {
        others
            .iter()
            .filter(|m| m.uuid != candidate.uuid && m.leader == Some(candidate.uuid))
    };
    if me.leader == Some(candidate.uuid) {
        followers().count() <= 3 || followers().filter(|m| m.uuid < me.uuid).count() < 3
    } else {
        followers().count() < 3
    }
}
fn select(
    me: Member,
    others: &[Member],
    mut has_capacity: impl FnMut(Member) -> bool,
) -> Option<Member> {
    if let Some(m) = others
        .iter()
        .copied()
        .find(|m| Some(m.uuid) == me.leader && m.can_lead && has_capacity(*m))
    {
        return Some(m);
    }
    let mut best = me.can_lead.then_some(me);
    for m in others.iter().copied().filter(|m| m.can_lead) {
        if best.is_none_or(|b| better(m, b)) && has_capacity(m) {
            best = Some(m);
        }
    }
    best.filter(|m| m.id != me.id)
}

fn resolve(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let me = member(mob)?;
    let now = tick_count();
    let cached = {
        let mut states = ASSIGNMENTS.lock().unwrap_or_else(PoisonError::into_inner);
        if now.is_multiple_of(100) {
            states.retain(|_, a| now.saturating_sub(a.touched) <= 200);
        }
        let a = assignment_mut(&mut states, me.id, me.uuid);
        a.touched = now;
        (a.next > now).then_some(a.leader)
    };
    if let Some(leader) = cached {
        let uuid = leader?;
        if uuid == me.uuid {
            return None;
        }
        if let Some(id) = MOBS.get()?.by_uuid(world, &uuid)
            && ENTITIES
                .get()?
                .with_entity(world, id, |e| member(e).is_some_and(|m| m.can_lead))
                == Some(true)
        {
            return Some(id);
        }
    }
    let mut others = nearby(world, mob);
    let entities = ENTITIES.get()?;
    if let Some(uuid) = me.leader.filter(|uuid| *uuid != me.uuid)
        && !others.iter().any(|m| m.uuid == uuid)
        && let Some(id) = MOBS.get()?.by_uuid(world, &uuid)
        && let Some(candidate) = entities.with_entity(world, id, member).flatten()
    {
        others.push(candidate);
    }
    let selected = select(me, &others, |candidate| {
        entities.with_entity(world, candidate.id, |leader| {
            capacity(&nearby(world, leader), me, candidate)
        }) == Some(true)
    });
    ASSIGNMENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            me.id,
            Assignment {
                uuid: me.uuid,
                leader: Some(selected.map_or(me.uuid, |m| m.uuid)),
                next: now + (if selected.is_some() { 60 } else { 20 }) + crate::ai::random(11),
                touched: now,
            },
        );
    selected.map(|m| m.id)
}

/// Java groups responders by UUID first, then chooses each squad's most-referenced,
/// eligible and highest health-priority member. Equal scores use unsigned UUID order.
pub fn combat_leader(world: World<'_>, squad: &[([u8; 16], i32)]) -> i32 {
    let Some(entities) = ENTITIES.get() else {
        return squad[0].1;
    };
    let members: Vec<_> = squad
        .iter()
        .filter_map(|&(_, id)| entities.with_entity(world, id, member).flatten())
        .collect();
    choose_combat(&members).map_or(squad[0].1, |m| m.id)
}
fn choose_combat(members: &[Member]) -> Option<Member> {
    let followers = |uuid| members.iter().filter(|m| m.leader == Some(uuid)).count();
    members.iter().copied().max_by(|a, b| {
        followers(a.uuid)
            .cmp(&followers(b.uuid))
            .then(a.can_lead.cmp(&b.can_lead))
            .then(priority(*a).cmp(&priority(*b)))
            .then(b.uuid.cmp(&a.uuid))
    })
}

fn valid_pack_target(flags: u32, game_mode: Option<i32>) -> bool {
    flags & ENTITY_ALIVE != 0 && !matches!(game_mode, Some(1 | 3))
}

fn assigned_baby(
    same_kind: bool,
    juvenile: bool,
    alive: bool,
    parent: impl FnOnce() -> Option<Uuid>,
    member: Uuid,
) -> bool {
    same_kind && juvenile && alive && parent() == Some(member)
}

// A complete body census is needed before deciding there are no assigned babies.
fn assigned_baby_candidates(
    min: [f64; 3],
    max: [f64; 3],
    member_id: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    assigned: impl FnMut(i32) -> bool,
) -> bool {
    let radius = 16.0;
    if min.into_iter().zip(max).any(|(lo, hi)| {
        !lo.is_finite()
            || !hi.is_finite()
            || lo > hi
            || !(lo - radius).is_finite()
            || !(hi + radius).is_finite()
    }) {
        return false;
    }
    query(
        min.map(|v| v - radius),
        max.map(|v| v + radius),
        member_id,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .any(assigned)
}

fn has_assigned_babies(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(entities), Some(mobs), Some(body)) = (ENTITIES.get(), MOBS.get(), mob.body()) else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    assigned_baby_candidates(
        body.min,
        body.max,
        mob.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
        |id| {
            entities.with_entity(world, id, |baby| {
                assigned_baby(
                    mobs.kind(baby) == Some(KIND),
                    crate::eggs::is_juvenile(baby),
                    baby.flags() & ENTITY_ALIVE != 0,
                    || crate::family::assigned_parent(baby),
                    uuid,
                )
            }) == Some(true)
        },
    )
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(v), Some(entities)) =
        (MOB_AI.get(), MOBS.get(), mob.view(), ENTITIES.get())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        PACK_FOLLOWS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&mob.id());
        crate::flight_route::forget(mob.id());
        ai.stop(mob);
        return false;
    }
    if !participating(mob) {
        ASSIGNMENTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&mob.id());
        return false;
    }
    if ai.target(mob).is_some_and(|id| {
        entities.with_entity(world, id, |e| {
            valid_pack_target(e.flags(), mobs.game_mode(e))
        }) == Some(true)
    }) || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || crate::breed::in_love(mob)
        || has_assigned_babies(world, mob)
    {
        return false;
    }
    let Some(leader) = resolve(world, mob) else {
        return false;
    };
    let Some((lv, height, eyes)) = entities
        .with_entity(world, leader, |e| {
            Some((
                e.view()?,
                e.body().map_or(1.0, |b| b.max[1] - b.min[1]),
                e.eye_height().unwrap_or(1.0),
            ))
        })
        .flatten()
    else {
        return false;
    };
    let distance = length_squared(offset(lv.position, v.position));
    match phase {
        goal_phase::CAN_START => distance > 18.0 * 18.0,
        goal_phase::CONTINUE => distance > 9.0 * 9.0,
        goal_phase::START => {
            PACK_FOLLOWS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&mob.id());
            false
        }
        goal_phase::TICK => {
            let Some(body) = mob.body() else { return false };
            let uuid = mobs.uuid(mob).unwrap_or_default();
            let hash = uuid
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| i32::from_be_bytes(*b))
                .fold(0, |a, b| a ^ b);
            let slot = hash.rem_euclid(3);
            let lateral = if slot == 0 {
                -3.0
            } else if slot == 1 {
                3.0
            } else {
                0.0
            };
            let trailing = if slot == 2 { 5.0 } else { 3.5 };
            let hover = if slot == 2 { 1.5 } else { 2.0 };
            let (sin, cos) = f64::from(lv.yaw).to_radians().sin_cos();
            let (pitch_sin, pitch_cos) = f64::from(lv.pitch).to_radians().sin_cos();
            let target = add(
                lv.position,
                [
                    sin * pitch_cos * trailing - cos * lateral,
                    height + hover + pitch_sin * trailing,
                    -cos * pitch_cos * trailing - sin * lateral,
                ],
            );
            let gap = length_squared(offset(target, v.position));
            if gap <= 1.0 {
                PACK_FOLLOWS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&mob.id());
                crate::flight_route::forget(mob.id());
                ai.stop(mob);
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0; 3],
                    ..Default::default()
                });
                return false;
            }
            let base = flight_speed(mob);
            let modifier = (base * 1.05).max(1.0) * if gap > 324.0 { 1.35 } else { 1.0 };
            let (target, modifier) = PACK_FOLLOWS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(mob.id())
                .or_default()
                .select(leader, target, modifier, tick_count());
            let waypoint = crate::flight_route::waypoint(world, mob, v.position, target, false);
            let d = offset(waypoint, v.position);
            let speed = base * modifier;
            let norm = length_squared(d).sqrt().max(speed);
            let motion = if norm > 0.0 {
                d.map(|x| x / norm * speed)
            } else {
                [0.0; 3]
            };
            let motion = if crate::flight_route::motion_clear(world, mob, body, v.position, motion)
            {
                motion
            } else {
                crate::flight_route::blocked(mob.id());
                [0.0; 3]
            };
            let yaw = d[2].atan2(d[0]).to_degrees() as f32 - 90.0;
            ai.stop(mob);
            mob.reset_fall_distance();
            mob.change(&EntityChange {
                mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                motion,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                ..Default::default()
            });
            ai.look_at(mob, add(lv.position, [0.0, eyes, 0.0]));
            false
        }
        _ => false,
    }
}

// The Java intent multiplier is applied to the flying-speed attribute; the
// native carrier needs an explicit velocity rather than a ground walk target.
fn flight_speed(mob: Entity<'_>) -> f64 {
    mob.attribute_value("minecraft:flying_speed")
        .unwrap_or(0.42)
}

fn tempting(player: Entity<'_>) -> bool {
    player
        .view()
        .is_some_and(|v| v.kind & moddedmc_api::abi::ENTITY_PLAYER != 0)
        && player.flags() & ENTITY_ALIVE != 0
        && MOBS.get().is_some_and(|m| m.game_mode(player) != Some(3))
        && [player.player_selected_slot(), Some(40)]
            .into_iter()
            .flatten()
            .any(|slot| {
                player.player_inventory_item(slot).is_some_and(|item| {
                    crate::TAGS.get().is_some_and(|tags| {
                        tags.contains("item", "saintsdragons:foods/nulljaw", &item)
                    })
                })
            })
}

// Temptation searches every player intersecting the expanded body, including
// those after the first native query page.
fn tempting_candidates(
    min: [f64; 3],
    max: [f64; 3],
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let radius = 32.0;
    if min.into_iter().zip(max).any(|(lo, hi)| {
        !lo.is_finite()
            || !hi.is_finite()
            || lo > hi
            || !(lo - radius).is_finite()
            || !(hi + radius).is_finite()
    }) {
        return Vec::new();
    }
    query(
        min.map(|v| v - radius),
        max.map(|v| v + radius),
        source,
        moddedmc_api::abi::ENTITY_NON_LIVING,
    )
}

fn tempting_player(world: World<'_>, mob: Entity<'_>) -> Option<Uuid> {
    let (entities, mobs, view, body) = (ENTITIES.get()?, MOBS.get()?, mob.view()?, mob.body()?);
    tempting_candidates(body.min, body.max, mob.id(), |min, max, except, exclude| {
        entities.entities_matching(world, min, max, except, exclude)
    })
    .into_iter()
    .filter_map(|id| {
        entities
            .with_entity(world, id, |p| {
                if !tempting(p) {
                    return None;
                }
                Some((
                    mobs.uuid(p)?,
                    length_squared(offset(p.view()?.position, view.position)),
                ))
            })
            .flatten()
    })
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map(|(player, _)| player)
}

pub fn tempt(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(view), Some(body)) = (
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        mob.view(),
        mob.body(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        TEMPTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&mob.id());
        crate::flight_route::forget(mob.id());
        ai.stop(mob);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
        return false;
    }
    if mob.flags() & ENTITY_ALIVE == 0
        || crate::taming::order_name(mob) == "stay"
        || crate::breed::in_love(mob)
        || mob.vehicle().is_some()
        || !mobs.passengers(mob).is_empty()
        || ai.target(mob).is_some()
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if let Some(player) = tempting_player(world, mob) {
            TEMPTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    mob.id(),
                    Tempt {
                        player,
                        target: None,
                        refresh: 0,
                    },
                );
            return true;
        }
        return false;
    }
    let Some(mut state) = TEMPTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mob.id())
        .copied()
    else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &state.player) else {
        return false;
    };
    let Some((position, height)) = entities
        .with_entity(world, id, |p| {
            if !tempting(p) {
                return None;
            }
            let b = p.body()?;
            Some((p.view()?.position, b.max[1] - b.min[1]))
        })
        .flatten()
    else {
        return false;
    };
    let gap = length_squared(offset(position, view.position));
    match phase {
        goal_phase::CONTINUE => gap <= 34.0 * 34.0,
        goal_phase::START => {
            ai.stop(mob);
            mobs.set_no_gravity(mob, true);
            false
        }
        goal_phase::TICK => {
            ai.look_at(mob, position);
            if gap <= 25.0 {
                state.target = None;
                state.refresh = 0;
                crate::flight_route::forget(mob.id());
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0; 3],
                    ..Default::default()
                });
            } else {
                let now = tick_count();
                if now >= state.refresh {
                    state.target = Some(add(position, [0.0, height * 0.6, 0.0]));
                    state.refresh = now + 5;
                }
                if let Some(target) = state.target {
                    let waypoint =
                        crate::flight_route::waypoint(world, mob, view.position, target, false);
                    let delta = offset(waypoint, view.position);
                    let speed = flight_speed(mob);
                    let motion = delta.map(|x| x * speed / length_squared(delta).sqrt().max(speed));
                    if crate::flight_route::motion_clear(world, mob, body, view.position, motion) {
                        mob.change(&EntityChange {
                            mask: SET_MOTION,
                            motion,
                            ..Default::default()
                        });
                    } else {
                        crate::flight_route::blocked(mob.id());
                    }
                }
            }
            TEMPTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mob.id(), state);
            false
        }
        _ => false,
    }
}

pub fn follow_owner(phase: u32, world: World<'_>, mob: Entity<'_>, owner: Uuid) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(v)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        OWNER_FOLLOWS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&mob.id());
        crate::flight_route::forget(mob.id());
        ai.stop(mob);
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
        return false;
    }
    if crate::taming::order_name(mob) != "follow"
        || crate::breed::in_love(mob)
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || live_wander_target(
            ai.target(mob)
                .and_then(|id| entities.with_entity(world, id, |target| target.flags())),
        )
    {
        return false;
    }
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return false;
    };
    if entities.with_entity(world, id, |e| e.flags() & ENTITY_ALIVE != 0) != Some(true) {
        return false;
    }
    let mut anchor = id;
    for _ in 0..16 {
        let Some(parent) = entities
            .with_entity(world, anchor, |e| e.vehicle())
            .flatten()
        else {
            break;
        };
        anchor = parent;
    }
    let Some((av, height, eye)) = entities
        .with_entity(world, anchor, |e| {
            Some((
                e.view()?,
                e.body().map_or(1.8, |b| b.max[1] - b.min[1]),
                e.eye_height().unwrap_or(1.62),
            ))
        })
        .flatten()
    else {
        return false;
    };
    let baby = crate::eggs::is_juvenile(mob);
    let start: f64 = if baby {
        10.0
    } else if anchor != id {
        12.0
    } else {
        20.0
    };
    let distance = length_squared(offset(av.position, v.position));
    match phase {
        goal_phase::CAN_START => distance > start * start,
        goal_phase::CONTINUE => distance > 64.0,
        goal_phase::START => {
            OWNER_FOLLOWS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(mob.id(), OwnerFollow::default());
            ai.stop(mob);
            mobs.set_no_gravity(mob, true);
            false
        }
        goal_phase::TICK => {
            let Some(body) = mob.body() else { return false };
            let (sin, cos) = f64::from(av.yaw).to_radians().sin_cos();
            let pitch = f64::from(av.pitch).to_radians().cos();
            let target = add(
                av.position,
                [
                    sin * pitch * 3.0,
                    height * if anchor == id { 1.0 } else { 0.5 }
                        + 2.5
                        + (f64::from(mob.age().unwrap_or_default()) * 0.2).sin() * 0.3,
                    -cos * pitch * 3.0,
                ],
            );
            let gap = length_squared(offset(target, v.position));
            if gap <= 1.0 {
                ai.stop(mob);
                crate::flight_route::forget(mob.id());
                OWNER_FOLLOWS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&mob.id());
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0; 3],
                    ..Default::default()
                });
                return false;
            }
            let catchup: f64 = if baby { 10.0 } else { 18.0 };
            let (target, catch_up) = OWNER_FOLLOWS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(mob.id())
                .or_default()
                .select(target, gap > catchup * catchup, tick_count());
            let waypoint = crate::flight_route::waypoint(world, mob, v.position, target, false);
            let d = offset(waypoint, v.position);
            let speed = flight_speed(mob) * if catch_up { 1.35 } else { 1.0 };
            let mut motion = if speed > 0.0 {
                d.map(|x| x * speed / length_squared(d).sqrt().max(speed))
            } else {
                [0.0; 3]
            };
            ai.look_at(
                mob,
                owner_look_target(av.position, height, eye, anchor != id),
            );
            if !crate::flight_route::motion_clear(world, mob, body, v.position, motion) {
                crate::flight_route::blocked(mob.id());
                motion = [0.0; 3];
            }
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
            false
        }
        _ => false,
    }
}

// DragonOwnerFollowTarget.visualTarget: eyes for an unmounted owner, the
// root vehicle's bounding-box center when mounted.
fn owner_look_target(mut position: Point, height: f64, eyes: f64, mounted: bool) -> Point {
    position[1] += if mounted { height * 0.5 } else { eyes };
    position
}

// Nulljaw.maintainGroundClearance uses body contact, not only the fluid at
// the feet. Preserve the conservative cell check for older hosts.
fn clearance_dry(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    contact.map_or_else(fallback, |(water, eyes, lava)| !water && !eyes && !lava)
}

pub fn hover(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(v)) = (MOBS.get(), mob.view()) else {
        return;
    };
    mobs.set_no_gravity(mob, true);
    mob.reset_fall_distance();
    if mob.flags() & ENTITY_ALIVE != 0
        && v.on_ground
        && v.motion[1] < 0.08
        && clearance_dry(mob.water_contact(), || {
            world.fluid_id(cell(v.position)).as_deref() == Some("minecraft:empty")
        })
    {
        let mut motion = v.motion;
        motion[1] = 0.08;
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

fn wander_allowed(world: World<'_>, mob: Entity<'_>, at: Point) -> bool {
    let (Some(mobs), Some(ai), Some(entities)) = (MOBS.get(), MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    if mob.flags() & ENTITY_ALIVE == 0
        || crate::taming::order_name(mob) == "stay"
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || live_wander_target(
            ai.target(mob)
                .and_then(|id| entities.with_entity(world, id, |e| e.flags())),
        )
        || crate::breed::in_love(mob)
        || (tick_count().is_multiple_of(4) && tempting_player(world, mob).is_some())
    {
        return false;
    }
    if crate::taming::order_name(mob) == "follow"
        && let Some(owner) = crate::taming::owner(mob).and_then(|uuid| mobs.by_uuid(world, &uuid))
        && entities.with_entity(world, owner, |e| {
            e.view()
                .is_some_and(|v| length_squared(offset(v.position, at)) > 64.0)
        }) == Some(true)
    {
        return false;
    }
    let leader = mobs.uuid(mob).and_then(|uuid| {
        assignment(
            &ASSIGNMENTS.lock().unwrap_or_else(PoisonError::into_inner),
            mob.id(),
            uuid,
        )
        .and_then(|a| a.leader)
        .filter(|leader| *leader != uuid)
    });
    !leader
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .is_some_and(|id| {
            entities.with_entity(world, id, |e| {
                e.view()
                    .is_some_and(|v| length_squared(offset(v.position, at)) > 81.0)
            }) == Some(true)
        })
}

// Nulljaw.canFloatWander checks a live target, not an expired target reference.
fn live_wander_target(flags: Option<u32>) -> bool {
    flags.is_some_and(|flags| flags & ENTITY_ALIVE != 0)
}

// RandomPos.generateRandomPos: ten samples, first wins ties, bottom center.
fn scored_position(mut sample: impl FnMut() -> Option<(Pos, bool)>) -> Option<Point> {
    let mut best = None;
    let mut score = -1;
    for _ in 0..10 {
        if let Some((pos, dry_air)) = sample() {
            let value = if dry_air { 10 } else { 0 };
            if value > score {
                score = value;
                best = Some([
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y),
                    f64::from(pos.z) + 0.5,
                ]);
            }
        }
    }
    best
}

fn wander_direction(
    at: Point,
    direction: [f64; 2],
    hover: bool,
    mut random: impl FnMut(u64) -> u64,
) -> Option<Pos> {
    let unit = |value: u64| value as f64 / (1_u64 << 24) as f64;
    let angle = direction[1].atan2(direction[0]) - f64::from(std::f32::consts::FRAC_PI_2)
        + (2.0 * unit(random(1 << 24)) - 1.0) * f64::from(std::f32::consts::FRAC_PI_2);
    let radius = (random(1 << 53) as f64 / (1_u64 << 53) as f64).sqrt()
        * 16.0
        * f64::from(std::f32::consts::SQRT_2);
    let (x, z) = (-radius * angle.sin(), radius * angle.cos());
    if x.abs() > 16.0 || z.abs() > 16.0 {
        return None;
    }
    let y = if hover {
        random(17) as i32 - 8
    } else {
        random(13) as i32 - 10
    };
    Some(cell(add(at, [x.floor(), f64::from(y), z.floor()])))
}

fn wander_target(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    yaw: f32,
    pitch: f32,
) -> Option<Point> {
    let body = mob.body()?;
    let bounds = moddedmc_api::worldgen_lookup::require()
        .ok()?
        .height_bounds(world)?;
    let content = crate::CONTENT.get()?;
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let dry_air = |pos| {
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        world.read(&[pos], &mut state)
            && air.contains(&Some(state[0]))
            && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
    };
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let pitch_cos = f64::from(pitch).to_radians().cos();
    let view = [-sin * pitch_cos, cos * pitch_cos];
    let search = |hover| {
        let direction = if hover {
            view
        } else {
            [at[0] + view[0], at[2] + view[1]]
        };
        scored_position(|| {
            let mut pos = wander_direction(at, direction, hover, crate::ai::random)?;
            if pos.y < bounds.0 || pos.y >= bounds.1 {
                return None;
            }
            if hover {
                // Nulljaw's flying navigation accepts only loaded, dry air.
                // Thus HoverRandomPos's move-up-from-solid branch is unreachable.
                if !dry_air(pos) {
                    return None;
                }
                let _height = 4 + crate::ai::random(3);
            } else {
                while world.block_solid(pos)? {
                    pos.y += 1;
                    if pos.y >= bounds.1 {
                        return None;
                    }
                }
            }
            // GoalUtils.hasMalus rejects both blocked and penalized candidates.
            // Older hosts retain the dry-air and collision checks.
            if mob.path_malus(pos).is_some_and(|malus| malus != 0.0) {
                return None;
            }
            Some((pos, dry_air(pos)))
        })
    };
    for _ in 0..8 {
        if let Some(target) = search(true).or_else(|| search(false))
            && world.fluid_id(cell(target)).as_deref() == Some("minecraft:empty")
            && crate::flight_route::box_clear(world, mob, body, at, offset(target, at))
        {
            return Some(target);
        }
    }
    None
}

pub fn wander(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(v)) = (MOB_AI.get(), mob.view()) else {
        return false;
    };
    let now = tick_count();
    let mut states = WANDERS.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_multiple_of(200) {
        states.retain(|_, state| now.saturating_sub(state.touched) < 400);
    }
    let state = states.entry(mob.id()).or_default();
    state.touched = now;
    match phase {
        goal_phase::CAN_START => {
            if now < state.retry || !wander_allowed(world, mob, v.position) {
                return false;
            }
            state.target = wander_target(world, mob, v.position, v.yaw, v.pitch);
            state.target.is_some()
        }
        goal_phase::START => {
            ai.stop(mob);
            false
        }
        goal_phase::CONTINUE => {
            wander_allowed(world, mob, v.position)
                && state.target.is_some_and(|target| {
                    length_squared(offset(target, v.position)) > 1.0
                        && !crate::flight_route::exhausted(mob.id(), target)
                })
        }
        goal_phase::TICK => {
            if let (Some(target), Some(body)) = (state.target, mob.body()) {
                let waypoint = crate::flight_route::waypoint(world, mob, v.position, target, false);
                let delta = offset(waypoint, v.position);
                let speed = flight_speed(mob);
                let motion = delta.map(|x| x * speed / length_squared(delta).sqrt().max(speed));
                if crate::flight_route::motion_clear(world, mob, body, v.position, motion) {
                    let yaw = if delta[0].hypot(delta[2]) > 0.01 {
                        delta[2].atan2(delta[0]).to_degrees() as f32 - 90.0
                    } else {
                        v.yaw
                    };
                    mob.change(&EntityChange {
                        mask: SET_MOTION | SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                        motion,
                        yaw,
                        body_yaw: yaw,
                        head_yaw: yaw,
                        ..Default::default()
                    });
                } else {
                    crate::flight_route::blocked(mob.id());
                }
            }
            false
        }
        goal_phase::STOP => {
            state.target = None;
            state.retry = now + 20 + crate::ai::random(41);
            crate::flight_route::forget(mob.id());
            ai.stop(mob);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..Default::default()
            });
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod assigned_baby_candidate_tests {
    use super::assigned_baby_candidates;

    #[test]
    fn complete_nulljaw_body_query_finds_late_baby_or_no_match() {
        let ids: Vec<_> = (1000..1300).collect();
        for expected in [false, true] {
            let mut visited = 0;
            let actual = assigned_baby_candidates(
                [15.5, 80.0, -0.5],
                [16.5, 83.0, 0.5],
                42,
                |min, max, except, exclude| {
                    assert_eq!(min, [-0.5, 64.0, -16.5]);
                    assert_eq!(max, [32.5, 99.0, 16.5]);
                    assert_eq!(except, 42);
                    assert_eq!(
                        exclude,
                        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER
                    );
                    ids.clone()
                },
                |id| {
                    visited += 1;
                    expected && id == 1299
                },
            );
            assert_eq!(actual, expected);
            assert_eq!(visited, 300);
        }
    }

    #[test]
    fn invalid_nulljaw_body_does_not_query() {
        for (min, max) in [
            ([0.0, f64::NAN, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([2.0, 0.0, 0.0], [1.0; 3]),
        ] {
            assert!(!assigned_baby_candidates(
                min,
                max,
                42,
                |_, _, _, _| panic!("invalid body"),
                |_| panic!("no candidate query"),
            ));
        }
    }
}

#[cfg(test)]
mod tempting_candidate_tests {
    use super::tempting_candidates;

    #[test]
    fn complete_nulljaw_temptation_keeps_players_and_delivered_order() {
        let ids: Vec<_> = (1000..1300).rev().collect();
        let candidates = tempting_candidates(
            [31.5, 80.0, -0.5],
            [32.5, 83.0, 0.5],
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [-0.5, 48.0, -32.5]);
                assert_eq!(max, [64.5, 115.0, 32.5]);
                assert_eq!(except, 42);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                assert_eq!(exclude & moddedmc_api::abi::ENTITY_IS_PLAYER, 0);
                ids.clone()
            },
        );
        assert_eq!(candidates.len(), 300);
        assert_eq!(candidates.last(), Some(&1000));
        assert_eq!(candidates, ids);
    }

    #[test]
    fn invalid_nulljaw_temptation_body_does_not_query() {
        for (min, max) in [
            ([0.0, f64::NAN, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([2.0, 0.0, 0.0], [1.0; 3]),
        ] {
            let candidates = tempting_candidates(min, max, 42, |_, _, _, _| panic!("invalid"));
            assert!(candidates.is_empty());
        }
    }
}

#[cfg(test)]
mod assignment_tests {
    use super::*;

    fn candidate(id: i32, uuid: Uuid, health: f32) -> Member {
        Member {
            id,
            uuid,
            leader: None,
            health,
            can_lead: true,
        }
    }

    #[test]
    fn sticky_leader_belongs_to_one_native_incarnation() {
        let mut states = HashMap::new();
        let uuid = [7; 16];
        let old = candidate(101, [1; 16], 0.4);
        let better = candidate(102, [2; 16], 0.9);
        let stored = assignment_mut(&mut states, 17, uuid);
        stored.leader = Some(old.uuid);
        stored.next = 70;
        stored.touched = 10;

        let follower = |id| Member {
            id,
            uuid,
            health: 1.0,
            can_lead: false,
            leader: assignment(&states, id, uuid).and_then(|a| a.leader),
        };
        assert_eq!(
            select(follower(17), &[old, better], |_| true).map(|m| m.uuid),
            Some(old.uuid)
        );
        assert_eq!(
            select(follower(18), &[old, better], |_| true).map(|m| m.uuid),
            Some(better.uuid)
        );

        // A fresh actor with the same saved UUID must not inherit the old deadline.
        let fresh = assignment_mut(&mut states, 18, uuid);
        assert_eq!(fresh.leader, None);
        assert_eq!(fresh.next, 0);
        // Conversely an ID reused for another identity cannot inherit the old pack.
        let other = [9; 16];
        assert!(assignment(&states, 17, other).is_none());
        let reused = assignment_mut(&mut states, 17, other);
        assert_eq!(reused.leader, None);
        assert_eq!(reused.next, 0);
        assert_eq!(reused.uuid, other);
    }

    #[test]
    fn wild_pack_selection_keeps_capacity_and_leader_order() {
        let leader = candidate(101, [1; 16], 0.8);
        let better = candidate(102, [2; 16], 1.0);
        let female = Member {
            can_lead: false,
            ..candidate(103, [3; 16], 1.0)
        };
        let newcomer = Member {
            can_lead: false,
            ..candidate(110, [7; 16], 0.8)
        };
        let followers = [4, 5, 6].map(|n| Member {
            leader: Some(better.uuid),
            can_lead: false,
            ..candidate(i32::from(n), [n; 16], 1.0)
        });
        assert!(!capacity(&followers, newcomer, better));
        let options = [leader, better, female];
        assert_eq!(
            select(newcomer, &options, |m| capacity(&followers, newcomer, m)).map(|m| m.uuid),
            Some(leader.uuid)
        );
    }
}
