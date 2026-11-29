//! Nulljaw's ordinary pack assignment and combat formation leader selection.
use crate::{
    ENTITIES, MOB_AI, MOBS,
    flight::{add, clear_body, length_squared, offset},
};
use moddedmc_api::{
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
static ASSIGNMENTS: LazyLock<Mutex<HashMap<Uuid, Assignment>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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
        .entities_in(
            world,
            body.min.map(|x| x - 28.0),
            body.max.map(|x| x + 28.0),
            mob.id(),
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
        followers.filter(|m| m.uuid < me.uuid).count() < 3
    } else {
        followers.count() < 3
    }
}
fn select(me: Member, others: &[Member]) -> Option<Member> {
    let usable = |m: Member| m.can_lead && capacity(others, me, m);
    if let Some(m) = others
        .iter()
        .copied()
        .find(|m| Some(m.uuid) == me.leader && usable(*m))
    {
        return Some(m);
    }
    let mut best = me.can_lead.then_some(me);
    for m in others.iter().copied().filter(|m| usable(*m)) {
        if best.is_none_or(|b| better(m, b)) {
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
        let a = states.entry(me.uuid).or_default();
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
    let selected = select(me, &nearby(world, mob));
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

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(v), Some(entities)) =
        (MOB_AI.get(), MOBS.get(), mob.view(), ENTITIES.get())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        crate::flight_route::forget(mob.id());
        ai.stop(mob);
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
    if ai.target(mob).is_some() || !mobs.passengers(mob).is_empty() || mob.vehicle().is_some() {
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
            let target = add(
                lv.position,
                [
                    sin * trailing - cos * lateral,
                    height + hover,
                    -cos * trailing - sin * lateral,
                ],
            );
            let waypoint = crate::flight_route::waypoint(world, mob, v.position, target, false);
            let d = offset(waypoint, v.position);
            let speed = 0.42 * if distance > 324.0 { 1.35 } else { 1.0 };
            let norm = length_squared(d).sqrt().max(speed);
            let motion = d.map(|x| x / norm * speed);
            let motion = if clear_body(world, body, motion) {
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
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
