//! Nulljaw's ordinary pack assignment and combat formation leader selection.
use crate::{
    ENTITIES, MOB_AI, MOBS,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_BODY_YAW,
        SET_HEAD_YAW, SET_MOTION, SET_YAW,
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
    leader: Option<Uuid>,
    next: u64,
    touched: u64,
}
impl Assignment {
    fn live_at(&self, now: u64) -> bool {
        now.saturating_sub(self.touched) <= 200
    }

    fn touch_if_live(&mut self, now: u64) -> bool {
        if !self.live_at(now) {
            return false;
        }
        self.touched = now;
        true
    }
}
static ASSIGNMENTS: LazyLock<Mutex<HashMap<Uuid, Assignment>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
type Point = [f64; 3];
#[derive(Default)]
struct Wander {
    target: Option<Point>,
    pending_intent: bool,
    retry: u64,
    touched: u64,
}
impl Wander {
    fn can_continue(&self, allowed: bool, interrupted: bool, pathing: bool) -> bool {
        self.target.is_some() && allowed && !interrupted && (pathing || self.pending_intent)
    }
}
static WANDERS: LazyLock<Mutex<HashMap<i32, Wander>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
#[derive(Clone, Copy)]
struct Tempt {
    player: Uuid,
    target: Option<Point>,
    refresh_cooldown: u8,
}

impl Tempt {
    fn movement_target(&mut self, gap_squared: f64, position: Point, height: f64) -> Option<Point> {
        // NulljawTemptBehaviour returns before decrementing the cooldown
        // inside the five-block stop radius, but erases the movement intent.
        if gap_squared <= 25.0 {
            self.target = None;
        } else if self.refresh_cooldown == 0 {
            self.target = Some(add(position, [0.0, height * 0.6, 0.0]));
            self.refresh_cooldown = 4;
        } else {
            self.refresh_cooldown -= 1;
        }
        self.target
    }
}

static TEMPTS: LazyLock<Mutex<HashMap<i32, Tempt>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy)]
struct FollowIntent {
    mode: FollowMode,
    anchor: i32,
    target: Point,
    speed: f64,
    refresh: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum FollowMode {
    Pack,
    Owner,
}

static FOLLOWS: LazyLock<Mutex<HashMap<i32, FollowIntent>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn follow_intent(
    previous: Option<FollowIntent>,
    mode: FollowMode,
    anchor: i32,
    target: Point,
    speed: f64,
    now: u64,
) -> FollowIntent {
    if let Some(intent) = previous
        && intent.mode == mode
        && intent.anchor == anchor
        && now < intent.refresh
        && length_squared(offset(target, intent.target)) <= 9.0
        && (!matches!(mode, FollowMode::Pack) || (speed - intent.speed).abs() <= 0.15)
    {
        return intent;
    }
    let interval = match mode {
        FollowMode::Owner if speed >= 1.3 => 3,
        FollowMode::Pack if speed >= 1.4 => 3,
        FollowMode::Pack if speed < 1.0 => 7,
        _ => 5,
    };
    FollowIntent {
        mode,
        anchor,
        target,
        speed,
        refresh: now + interval,
    }
}

fn retain_follow(
    mob: Entity<'_>,
    mode: FollowMode,
    anchor: i32,
    target: Point,
    speed: f64,
) -> FollowIntent {
    let now = tick_count();
    let (intent, changed_anchor) = {
        let mut follows = FOLLOWS.lock().unwrap_or_else(PoisonError::into_inner);
        if now.is_multiple_of(200) {
            follows.retain(|_, entry| now.saturating_sub(entry.refresh) < 400);
        }
        let previous = follows.get(&mob.id()).copied();
        let intent = follow_intent(previous, mode, anchor, target, speed, now);
        follows.insert(mob.id(), intent);
        (
            intent,
            previous.is_some_and(|p| p.mode != mode || p.anchor != anchor),
        )
    };
    if changed_anchor {
        crate::flight_route::forget(mob.id());
    }
    intent
}

fn clear_follow(id: i32) {
    FOLLOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub fn forget(id: i32) {
    clear_follow(id);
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
        leader: ASSIGNMENTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&uuid)
            .filter(|a| a.live_at(tick_count()))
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
            0,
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
    let followers = others
        .iter()
        .filter(|m| m.uuid != candidate.uuid && m.leader == Some(candidate.uuid));
    if me.leader == Some(candidate.uuid) {
        followers.clone().count() <= 3 || followers.filter(|m| m.uuid < me.uuid).count() < 3
    } else {
        followers.count() < 3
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
    let now = tick_count();
    let uuid = MOBS.get()?.uuid(mob)?;
    let cached = {
        let mut states = ASSIGNMENTS.lock().unwrap_or_else(PoisonError::into_inner);
        if now.is_multiple_of(100) {
            states.retain(|_, a| a.live_at(now));
        }
        let a = states.entry(uuid).or_default();
        if !a.live_at(now) {
            *a = Assignment::default();
        }
        a.touched = now;
        (a.next > now).then_some(a.leader)
    };
    let me = member(mob)?;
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
            me.uuid,
            Assignment {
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

fn pack_destination(position: Point, yaw: f32, pitch: f32, height: f64, slot: i32) -> Point {
    let lateral = match slot {
        0 => -3.0,
        1 => 3.0,
        _ => 0.0,
    };
    let trailing = if slot == 2 { 5.0 } else { 3.5 };
    let hover = if slot == 2 { 1.5 } else { 2.0 };
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(pitch).to_radians().sin_cos();
    // DragonPackFollowBehaviour.airTarget normalizes the horizontal lateral
    // vector, with +X as the fallback for a nearly vertical leader.
    let (lx, lz) = if pitch_cos * pitch_cos < 1.0e-4 {
        (1.0, 0.0)
    } else {
        (-cos * pitch_cos.signum(), -sin * pitch_cos.signum())
    };
    add(
        position,
        [
            sin * pitch_cos * trailing + lx * lateral,
            height + hover + pitch_sin * trailing,
            -cos * pitch_cos * trailing + lz * lateral,
        ],
    )
}

fn stop_motion(mob: Entity<'_>) {
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
}

fn assigned_baby(
    kind: Option<&str>,
    alive: bool,
    juvenile: bool,
    parent: Option<Uuid>,
    owner: Uuid,
) -> bool {
    kind == Some(KIND) && alive && juvenile && parent == Some(owner)
}

// DragonEntity.hasNearbyAssignedBabies checks the stored parent UUID,
// regardless of the adult's sex or whether the juvenile has been attacked.
fn has_nearby_assigned_babies(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(entities), Some(mobs), Some(body)) = (ENTITIES.get(), MOBS.get(), mob.body()) else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    entities
        .entities_matching(
            world,
            body.min.map(|v| v - 16.0),
            body.max.map(|v| v + 16.0),
            mob.id(),
            0,
        )
        .into_iter()
        .any(|id| {
            entities.with_entity(world, id, |baby| {
                let kind = mobs.kind(baby);
                if kind != Some(KIND) {
                    return false;
                }
                assigned_baby(
                    kind,
                    baby.flags() & ENTITY_ALIVE != 0,
                    crate::eggs::is_juvenile(baby),
                    crate::family::assigned_parent(baby),
                    uuid,
                )
            }) == Some(true)
        })
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(v), Some(entities)) =
        (MOB_AI.get(), MOBS.get(), mob.view(), ENTITIES.get())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_follow(mob.id());
        crate::flight_route::forget(mob.id());
        ai.stop(mob);
        stop_motion(mob);
        return false;
    }
    if !participating(mob) {
        if let Some(uuid) = mobs.uuid(mob) {
            ASSIGNMENTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid);
        }
        return false;
    }
    if ai.target(mob).is_some_and(|id| {
        entities.with_entity(world, id, |e| {
            pack_target_valid(e.flags() & ENTITY_ALIVE != 0, mobs.game_mode(e))
        }) == Some(true)
    }) || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || crate::breed::in_love(mob)
        || crate::family::protecting(mob.id())
        || has_nearby_assigned_babies(world, mob)
    {
        return false;
    }
    let Some(leader) = resolve(world, mob) else {
        return false;
    };
    let Some((lv, height)) = entities
        .with_entity(world, leader, |e| {
            Some((e.view()?, e.body().map_or(1.0, |b| b.max[1] - b.min[1])))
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
            clear_follow(mob.id());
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
            let target = pack_destination(lv.position, lv.yaw, lv.pitch, height, slot);
            if length_squared(offset(target, v.position)) <= 1.0 {
                clear_follow(mob.id());
                crate::flight_route::forget(mob.id());
                ai.stop(mob);
                stop_motion(mob);
                return false;
            }
            let attribute = flight_speed(mob);
            let multiplier = (attribute * 1.05).max(1.0)
                * if length_squared(offset(target, v.position)) > 324.0 {
                    1.35
                } else {
                    1.0
                };
            // DragonPackFollowBehaviour remembers both intent speed and target.
            let intent = retain_follow(mob, FollowMode::Pack, leader, target, multiplier);
            let waypoint =
                crate::flight_route::waypoint(world, mob, v.position, intent.target, false);
            let d = offset(waypoint, v.position);
            let speed = attribute * intent.speed;
            let norm = length_squared(d).sqrt().max(speed).max(1.0e-8);
            let motion = d.map(|x| x / norm * speed);
            let motion = if crate::flight_route::motion_clear(world, mob, body, v.position, motion)
            {
                motion
            } else {
                crate::flight_route::blocked(mob.id());
                [0.0; 3]
            };
            let yaw = if d[0].hypot(d[2]) > 0.01 {
                d[2].atan2(d[0]).to_degrees() as f32 - 90.0
            } else {
                v.yaw
            };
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

fn tempting_player(world: World<'_>, mob: Entity<'_>) -> Option<Uuid> {
    let (entities, mobs, view, body) = (ENTITIES.get()?, MOBS.get()?, mob.view()?, mob.body()?);
    entities
        .entities_matching(
            world,
            body.min.map(|x| x - 32.0),
            body.max.map(|x| x + 32.0),
            mob.id(),
            0,
        )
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
        || ai.target(mob).is_some_and(|id| {
            entities.with_entity(world, id, |e| e.flags() & ENTITY_ALIVE != 0) == Some(true)
        })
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
                        refresh_cooldown: 0,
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
    let Some((position, height, eye_height)) = entities
        .with_entity(world, id, |p| {
            if !tempting(p) {
                return None;
            }
            let b = p.body()?;
            let height = b.max[1] - b.min[1];
            Some((
                p.view()?.position,
                height,
                p.eye_height().unwrap_or(height * 0.85),
            ))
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
            ai.look_at(mob, add(position, [0.0, eye_height, 0.0]));
            if let Some(target) = state.movement_target(gap, position, height) {
                let waypoint =
                    crate::flight_route::waypoint(world, mob, view.position, target, false);
                let delta = offset(waypoint, view.position);
                let speed = flight_speed(mob);
                let motion =
                    delta.map(|x| x * speed / length_squared(delta).sqrt().max(speed).max(1.0e-8));
                if crate::flight_route::motion_clear(world, mob, body, view.position, motion) {
                    mob.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..Default::default()
                    });
                } else {
                    crate::flight_route::blocked(mob.id());
                    stop_motion(mob);
                }
            } else {
                crate::flight_route::forget(mob.id());
                ai.stop(mob);
                stop_motion(mob);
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

fn owner_follow_target_blocks(target_flags: Option<u32>) -> bool {
    target_flags.is_some_and(|flags| flags & ENTITY_ALIVE != 0)
}

pub fn follow_owner(phase: u32, world: World<'_>, mob: Entity<'_>, owner: Uuid) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(v)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        clear_follow(mob.id());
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
        || owner_follow_target_blocks(
            ai.target(mob)
                .and_then(|id| entities.with_entity(world, id, |e| e.flags())),
        )
        || crate::combat_nulljaw::has_intercept(world, mob, v.position)
    {
        return false;
    }
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return false;
    };
    let Some(owner_kind) = entities
        .with_entity(world, id, |e| {
            let view = e.view()?;
            (view.kind & ENTITY_LIVING != 0 && e.flags() & ENTITY_ALIVE != 0).then_some(view.kind)
        })
        .flatten()
    else {
        return false;
    };
    let mut anchor = id;
    // DragonTargetingHelper.movementAnchor uses a live root vehicle only
    // for a player owner. Nonplayer owners follow their own position.
    if owner_kind & ENTITY_PLAYER != 0 {
        for _ in 0..16 {
            let Some(parent) = entities
                .with_entity(world, anchor, |e| e.vehicle())
                .flatten()
            else {
                break;
            };
            anchor = parent;
        }
        if entities.with_entity(world, anchor, |e| e.flags() & ENTITY_ALIVE != 0) != Some(true) {
            anchor = id;
        }
    }
    let Some((av, height, look_height)) = entities
        .with_entity(world, anchor, |e| {
            let height = e.body().map_or(1.8, |b| b.max[1] - b.min[1]);
            let look_height = if anchor == id {
                e.eye_height().unwrap_or(height * 0.85)
            } else {
                height * 0.5
            };
            Some((e.view()?, height, look_height))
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
        goal_phase::START | goal_phase::TICK => {
            let Some(body) = mob.body() else { return false };
            if phase == goal_phase::START {
                clear_follow(mob.id());
            }
            let (sin, cos) = f64::from(av.yaw).to_radians().sin_cos();
            let pitch = f64::from(av.pitch).to_radians().cos();
            let target = add(
                av.position,
                [
                    sin * pitch * 3.0,
                    height * if anchor == id { 1.0 } else { 0.5 }
                        + 2.5
                        + (tick_count() as f64 * 0.2).sin() * 0.3,
                    -cos * pitch * 3.0,
                ],
            );
            if length_squared(offset(target, v.position)) <= 1.0 {
                crate::flight_route::forget(mob.id());
                ai.stop(mob);
                ai.look_at(mob, add(av.position, [0.0, look_height, 0.0]));
                stop_motion(mob);
                return false;
            }
            let catchup: f64 = if baby { 10.0 } else { 18.0 };
            let multiplier = if length_squared(offset(target, v.position)) > catchup * catchup {
                1.35
            } else {
                1.0
            };
            // NulljawFollowOwnerBehaviour refreshes after 3/5 ticks or a
            // target displacement greater than three blocks.
            let intent = retain_follow(mob, FollowMode::Owner, anchor, target, multiplier);
            let waypoint =
                crate::flight_route::waypoint(world, mob, v.position, intent.target, false);
            let d = offset(waypoint, v.position);
            let speed = flight_speed(mob) * intent.speed;
            let motion = d.map(|x| x * speed / length_squared(d).sqrt().max(speed).max(1.0e-8));
            ai.stop(mob);
            ai.look_at(mob, add(av.position, [0.0, look_height, 0.0]));
            if crate::flight_route::motion_clear(world, mob, body, v.position, motion) {
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            } else {
                crate::flight_route::blocked(mob.id());
                stop_motion(mob);
            }
            false
        }
        _ => false,
    }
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
    // The ordinary leader UUID belongs to the loaded dragon, not the follow
    // goal. Keep it while combat, temptation or family goals own movement.
    let now = tick_count();
    if now.is_multiple_of(20)
        && let Some(uuid) = mobs.uuid(mob)
    {
        let eligible = participating(mob);
        let mut states = ASSIGNMENTS.lock().unwrap_or_else(PoisonError::into_inner);
        if !eligible {
            states.remove(&uuid);
        } else if let Some(state) = states.get_mut(&uuid)
            && !state.touch_if_live(now)
        {
            states.remove(&uuid);
        }
    }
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

// DragonEntity.isTargetValid is narrower than canTarget: alliance, range and
// line of sight are not part of the ordinary pack-follow interruption gate.
fn pack_target_valid(alive: bool, game_mode: Option<i32>) -> bool {
    alive && !matches!(game_mode, Some(1 | 3))
}

fn wander_allowed(world: World<'_>, mob: Entity<'_>, at: Point) -> bool {
    let (Some(mobs), Some(ai), Some(entities)) = (MOBS.get(), MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    if mob.flags() & ENTITY_ALIVE == 0
        || crate::taming::order_name(mob) == "stay"
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
        || ai.target(mob).is_some_and(|id| {
            entities.with_entity(world, id, |e| e.flags() & ENTITY_ALIVE != 0) == Some(true)
        })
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
    true
}

// NulljawFloatWanderBehaviour checks these interruptions only after start.
// The owner-distance interruption is already covered by canFloatWander.
fn wander_interrupted(world: World<'_>, mob: Entity<'_>, at: Point) -> bool {
    if crate::breed::in_love(mob)
        || (tick_count().is_multiple_of(4) && tempting_player(world, mob).is_some())
    {
        return true;
    }
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return true;
    };
    let leader = mobs.uuid(mob).and_then(|uuid| {
        ASSIGNMENTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&uuid)
            .filter(|a| a.live_at(tick_count()))
            .and_then(|a| a.leader)
            .filter(|leader| *leader != uuid)
    });
    leader
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
        .is_some_and(|id| {
            entities.with_entity(world, id, |e| {
                mobs.kind(e) == Some(KIND)
                    && e.view()
                        .is_some_and(|v| length_squared(offset(v.position, at)) > 81.0)
            }) == Some(true)
        })
}

fn select_wander_target(
    mut hover: impl FnMut() -> Option<Point>,
    mut fallback: impl FnMut() -> Option<Point>,
    mut usable: impl FnMut(Point) -> bool,
) -> Option<Point> {
    for _ in 0..8 {
        // A non-null hover candidate consumes this attempt even if the
        // dragon's final collision/fluid check rejects it.
        if let Some(candidate) = hover().or_else(&mut fallback)
            && usable(candidate)
        {
            return Some(candidate);
        }
    }
    None
}

fn sample_wander_candidate(
    world: World<'_>,
    at: Point,
    heading: f64,
    hovering: bool,
) -> Option<Point> {
    let angle = heading + (crate::ai::random(181) as f64 - 90.0).to_radians();
    let radius = (crate::ai::random(17) as f64).max(1.0);
    let vertical = if hovering {
        crate::ai::random(17) as f64 - 8.0
    } else {
        crate::ai::random(13) as f64 - 10.0
    };
    let mut target = add(at, [-angle.sin() * radius, vertical, angle.cos() * radius]);
    if hovering {
        let mut floor = cell(target);
        for _ in 0..=8 {
            if world.face_sturdy(floor, 1) {
                target[1] = f64::from(floor.y) + 1.0 + (4 + crate::ai::random(3)) as f64;
                return Some(target);
            }
            floor.y -= 1;
        }
        return None;
    }
    Some(target)
}

fn wander_target(
    world: World<'_>,
    mob: Entity<'_>,
    at: Point,
    yaw: f32,
    pitch: f32,
) -> Option<Point> {
    let body = mob.body()?;
    // HoverRandomPos uses the view vector; AirAndWaterRandomPos receives
    // position + view. Terrain sampling still approximates vanilla scoring.
    let heading = f64::from(yaw).to_radians();
    let horizontal = f64::from(pitch).to_radians().cos();
    let forward_x = at[0] - heading.sin() * horizontal;
    let forward_z = at[2] + heading.cos() * horizontal;
    let fallback_heading = (-forward_x).atan2(forward_z);
    select_wander_target(
        || sample_wander_candidate(world, at, heading, true),
        || sample_wander_candidate(world, at, fallback_heading, false),
        |target| {
            world.fluid_id(cell(target)).as_deref() == Some("minecraft:empty")
                && crate::flight_route::box_clear(world, mob, body, at, offset(target, at))
        },
    )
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
            state.target = None;
            state.pending_intent = false;
            if now < state.retry
                || !wander_allowed(world, mob, v.position)
                || crate::flight_route::is_pathing(mob.id(), v.position)
            {
                return false;
            }
            state.target = wander_target(world, mob, v.position, v.yaw, v.pitch);
            state.target.is_some()
        }
        goal_phase::START => {
            state.pending_intent = state.target.is_some();
            crate::flight_route::forget(mob.id());
            ai.stop(mob);
            false
        }
        goal_phase::CONTINUE => {
            // Direct routes can retain their endpoint in the planner. Use its
            // local arrival radius as well as its pending/active path state.
            state.can_continue(
                wander_allowed(world, mob, v.position),
                wander_interrupted(world, mob, v.position),
                crate::flight_route::is_pathing(mob.id(), v.position)
                    && state
                        .target
                        .is_some_and(|target| length_squared(offset(target, v.position)) > 0.64),
            )
        }
        goal_phase::TICK => {
            state.pending_intent = false;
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
                    stop_motion(mob);
                }
            }
            false
        }
        goal_phase::STOP => {
            state.target = None;
            state.pending_intent = false;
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
mod tests {
    use super::*;
    #[test]
    fn wander_continues_only_with_pending_intent_or_active_route() {
        let mut state = Wander {
            target: Some([10.0, 5.0, 0.0]),
            pending_intent: true,
            ..Default::default()
        };
        assert!(state.can_continue(true, false, false));
        assert!(!state.can_continue(true, true, true));
        assert!(!state.can_continue(false, false, true));
        state.pending_intent = false;
        assert!(state.can_continue(true, false, true));
        assert!(!state.can_continue(true, false, false));
        state.target = None;
        assert!(!state.can_continue(true, false, true));
    }

    #[test]
    fn pack_target_validity_excludes_dead_creative_and_spectator_targets() {
        assert!(pack_target_valid(true, None));
        assert!(pack_target_valid(true, Some(0)));
        assert!(pack_target_valid(true, Some(2)));
        assert!(!pack_target_valid(true, Some(1)));
        assert!(!pack_target_valid(true, Some(3)));
        assert!(!pack_target_valid(false, None));
    }
    #[test]
    fn temptation_refresh_pauses_inside_stop_radius_and_resumes_without_stale_intent() {
        let mut state = Tempt {
            player: [1; 16],
            target: None,
            refresh_cooldown: 0,
        };
        let first = [6.0, 1.2, 0.0];
        let next = [7.0, 1.2, 0.0];
        assert_eq!(
            state.movement_target(36.0, [6.0, 0.0, 0.0], 2.0),
            Some(first)
        );
        assert_eq!(state.refresh_cooldown, 4);
        assert_eq!(
            state.movement_target(49.0, [7.0, 0.0, 0.0], 2.0),
            Some(first)
        );
        assert_eq!(state.refresh_cooldown, 3);
        for _ in 0..10 {
            assert_eq!(state.movement_target(25.0, [5.0, 0.0, 0.0], 2.0), None);
            assert_eq!(state.refresh_cooldown, 3);
        }
        for remaining in [2, 1, 0] {
            assert_eq!(state.movement_target(49.0, [7.0, 0.0, 0.0], 2.0), None);
            assert_eq!(state.refresh_cooldown, remaining);
        }
        assert_eq!(
            state.movement_target(49.0, [7.0, 0.0, 0.0], 2.0),
            Some(next)
        );
        for _ in 0..4 {
            assert_eq!(
                state.movement_target(64.0, [8.0, 0.0, 0.0], 2.0),
                Some(next)
            );
        }
        assert_eq!(
            state.movement_target(64.0, [8.0, 0.0, 0.0], 2.0),
            Some([8.0, 1.2, 0.0])
        );
    }
    #[test]
    fn pack_follow_only_yields_to_living_assigned_nulljaw_babies() {
        let parent = [1; 16];
        assert!(assigned_baby(Some(KIND), true, true, Some(parent), parent));
        assert!(!assigned_baby(
            Some(KIND),
            false,
            true,
            Some(parent),
            parent
        ));
        assert!(!assigned_baby(
            Some(KIND),
            true,
            false,
            Some(parent),
            parent
        ));
        assert!(!assigned_baby(
            Some(KIND),
            true,
            true,
            Some([2; 16]),
            parent
        ));
        assert!(!assigned_baby(Some(KIND), true, true, None, parent));
        assert!(!assigned_baby(
            Some("saintsdragons:raevyx"),
            true,
            true,
            Some(parent),
            parent
        ));
    }
    #[test]
    fn follow_intents_use_release_cadence_and_retarget_thresholds() {
        let target = [0.0; 3];
        let owner = follow_intent(None, FollowMode::Owner, 1, target, 1.0, 10);
        assert_eq!(owner.refresh, 15);
        let kept = follow_intent(Some(owner), FollowMode::Owner, 1, [3.0, 0.0, 0.0], 1.35, 11);
        assert_eq!(kept.target, target);
        assert_eq!(kept.speed, 1.0);
        let moved = follow_intent(
            Some(owner),
            FollowMode::Owner,
            1,
            [3.01, 0.0, 0.0],
            1.35,
            11,
        );
        assert_eq!(moved.refresh, 14);
        let due = follow_intent(Some(owner), FollowMode::Owner, 1, target, 1.35, 15);
        assert_eq!(due.refresh, 18);
        let pack = follow_intent(None, FollowMode::Pack, 1, target, 1.0, 10);
        let faster = follow_intent(Some(pack), FollowMode::Pack, 1, target, 1.35, 11);
        assert_eq!(faster.speed, 1.35);
        assert_eq!(faster.refresh, 16);
        let fast = follow_intent(Some(faster), FollowMode::Pack, 1, target, 1.6, 12);
        assert_eq!(fast.refresh, 15);
        let changed = follow_intent(Some(pack), FollowMode::Pack, 2, target, 1.0, 11);
        assert_eq!(changed.anchor, 2);
        assert_eq!(changed.refresh, 16);
        let changed_mode = follow_intent(Some(pack), FollowMode::Owner, 1, target, 1.0, 11);
        assert_eq!(changed_mode.refresh, 16);
    }
    #[test]
    fn ground_clearance_respects_body_fluid_at_dry_feet() {
        assert!(clearance_dry(Some((false, false, false)), || false));
        assert!(!clearance_dry(Some((true, false, false)), || true));
        assert!(!clearance_dry(Some((false, true, false)), || true));
        assert!(!clearance_dry(Some((false, false, true)), || true));
        assert!(clearance_dry(None, || true));
        assert!(!clearance_dry(None, || false));
    }

    fn m(id: u8, leader: Option<u8>, female: bool, health: f32) -> Member {
        Member {
            id: id as i32,
            uuid: [id; 16],
            leader: leader.map(|x| [x; 16]),
            health,
            can_lead: !female,
        }
    }
    #[test]
    fn combat_leader_prefers_existing_follower_references_then_eligibility_and_health() {
        let members = [
            m(1, Some(3), false, 1.0),
            m(2, Some(3), false, 1.0),
            m(3, None, false, 0.2),
        ];
        assert_eq!(choose_combat(&members).unwrap().id, 3);
        let members = [
            m(1, None, true, 1.0),
            m(2, None, false, 0.2),
            m(3, None, false, 0.8),
        ];
        assert_eq!(choose_combat(&members).unwrap().id, 3);
    }

    #[test]
    fn pack_formation_uses_released_lateral_fallback_for_vertical_look() {
        let p = pack_destination([0.0; 3], 0.0, 0.0, 1.15, 0);
        assert_eq!(p, [3.0, 3.15, -3.5]);
        let p = pack_destination([0.0; 3], 0.0, 90.0, 1.15, 0);
        assert!((p[0] + 3.0).abs() < 1e-8);
        assert!((p[1] - 6.65).abs() < 1e-8);
        assert!(p[2].abs() < 1e-8);
    }

    #[test]
    fn full_pack_retains_only_three_lowest_uuid_followers() {
        let leader = m(9, Some(9), false, 1.0);
        let followers = [
            m(1, Some(9), true, 1.0),
            m(2, Some(9), true, 1.0),
            m(3, Some(9), true, 1.0),
            m(4, Some(9), true, 1.0),
        ];
        assert!(capacity(&followers, followers[2], leader));
        assert!(!capacity(&followers, followers[3], leader));
        assert!(!capacity(&followers, m(5, None, true, 1.0), leader));
        // The existing follower can retain its assignment outside the search
        // box when the leader has no more than three visible followers.
        assert!(capacity(&followers[..3], followers[3], leader));
    }

    #[test]
    fn ordinary_pack_prefers_usable_stored_leader_before_health_and_uuid() {
        let follower = m(5, Some(9), true, 1.0);
        let candidates = [
            m(9, None, false, 0.2),
            m(3, None, false, 0.9),
            m(2, None, false, 0.9),
            m(1, None, true, 1.0),
        ];
        assert_eq!(select(follower, &candidates, |_| true).unwrap().id, 9);
        assert_eq!(select(follower, &candidates, |c| c.id != 9).unwrap().id, 2);
        assert_eq!(
            select(follower, &candidates, |c| c.id != 9 && c.id != 2)
                .unwrap()
                .id,
            3
        );
        assert!(select(m(1, None, false, 1.0), &candidates, |_| true).is_none());
        assert!(select(follower, &candidates, |_| false).is_none());
    }

    #[test]
    fn owner_follow_yields_only_to_a_living_combat_target() {
        assert!(!owner_follow_target_blocks(None));
        assert!(!owner_follow_target_blocks(Some(0)));
        assert!(owner_follow_target_blocks(Some(ENTITY_ALIVE)));
    }

    #[test]
    fn loaded_pack_assignment_outlives_follow_goal_interruptions() {
        let mut state = Assignment {
            leader: Some([9; 16]),
            next: 60,
            touched: 0,
        };
        for now in (20..=600).step_by(20) {
            assert!(state.touch_if_live(now));
        }
        assert_eq!(state.leader, Some([9; 16]));
        assert_eq!(state.next, 60);
        assert!(state.live_at(800));
        assert!(!state.live_at(801));
        assert!(!state.touch_if_live(801));
    }

    #[test]
    fn wander_fallback_runs_only_for_missing_hover_candidate() {
        let mut hover_calls = 0;
        let mut fallback_calls = 0;
        let result = select_wander_target(
            || {
                hover_calls += 1;
                match hover_calls {
                    1 => Some([1.0, 0.0, 0.0]),
                    _ => None,
                }
            },
            || {
                fallback_calls += 1;
                Some([2.0, 0.0, 0.0])
            },
            |target| target[0] == 2.0,
        );
        assert_eq!(result, Some([2.0, 0.0, 0.0]));
        assert_eq!(hover_calls, 2);
        assert_eq!(fallback_calls, 1);
        let mut attempts = 0;
        assert_eq!(
            select_wander_target(
                || {
                    attempts += 1;
                    Some([1.0, 0.0, 0.0])
                },
                || panic!("fallback must not run for rejected hover candidates"),
                |_| false,
            ),
            None
        );
        assert_eq!(attempts, 8);
    }
}
