//! Owner-scoped authored routes, stored on the server for the chat fallback.
use std::sync::{Mutex, OnceLock};

use moddedmc_api::{
    Command, InterfaceUnavailable, Menu, MenuButton, Player, RegistrationError, Registry,
    abi::{goal_phase, heightmap},
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    saved_data::{self, Key, SavedData},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Class, Order, Recruit},
    tactics::{self, EnemyAction},
};

const FIRST: u64 = 1200;
const MAX_POINTS: usize = 512;
const MAX_ROUTES: usize = 32;
const MAX_ARMY_MEMBERS: usize = 512;
const SHARE_POINTS: usize = 3;
const MAP_ACTION: &str = "recruits:route_map/";
const ROUTE_LIBRARY: &str = "recruits:route_library/";
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Waypoint {
    pub(crate) position: [i32; 3],
    pub(crate) wait: u16,
}

/// The leader receives a snapshot of the route, just as the Java server does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActiveRoute {
    id: Option<u64>,
    points: Vec<Waypoint>,
    index: usize,
    remaining: u16,
    retreating: bool,
    resupply_seconds: u16,
    resupplying: bool,
}

impl ActiveRoute {
    pub(crate) fn resupplying(&self) -> bool {
        self.resupplying
    }

    fn new(points: Vec<Waypoint>, at: [f64; 3]) -> Option<Self> {
        if points.len() > MAX_POINTS || !points.iter().all(valid_point) {
            return None;
        }
        let distance = |p: &Waypoint| {
            (at[0] - f64::from(p.position[0])).powi(2) + (at[2] - f64::from(p.position[2])).powi(2)
        };
        let index = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))?
            .0;
        Some(Self {
            id: None,
            points,
            index,
            remaining: 0,
            retreating: false,
            resupply_seconds: 0,
            resupplying: false,
        })
    }

    fn advance(&mut self) {
        self.index = (self.index + 1) % self.points.len();
        self.remaining = 0;
    }

    fn arrive(&mut self) {
        if self.retreating {
            self.index = self.index.saturating_sub(1);
            self.remaining = 0;
            return;
        }
        if self.remaining == 0 {
            self.remaining = self.points[self.index].wait;
        } else {
            self.remaining -= 1;
        }
        if self.remaining == 0 {
            self.advance();
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        let index = self.index as u16
            | if self.retreating { 0x8000 } else { 0 }
            | if self.id.is_some() { 0x4000 } else { 0 };
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&self.remaining.to_le_bytes());
        for point in &self.points {
            for coordinate in point.position {
                out.extend_from_slice(&coordinate.to_le_bytes());
            }
            out.extend_from_slice(&point.wait.to_le_bytes());
        }
        if self.resupplying || self.resupply_seconds != 0 {
            out.extend_from_slice(&self.resupply_seconds.to_le_bytes());
            out.push(u8::from(self.resupplying));
        }
        if let Some(id) = self.id {
            out.extend_from_slice(&id.to_le_bytes());
        }
    }

    pub(crate) fn decode(raw: &[u8]) -> Option<Self> {
        let encoded_index = u16::from_le_bytes(raw.get(..2)?.try_into().ok()?);
        let retreating = encoded_index & 0x8000 != 0;
        let index = usize::from(encoded_index & 0x3fff);
        let remaining = u16::from_le_bytes(raw.get(2..4)?.try_into().ok()?);
        let (payload, id) = if encoded_index & 0x4000 != 0 {
            let (payload, id) = raw.split_at_checked(raw.len().checked_sub(8)?)?;
            let id = u64::from_le_bytes(id.try_into().ok()?);
            if id == 0 {
                return None;
            }
            (payload, Some(id))
        } else {
            (raw, None)
        };
        let (chunks, remainder) = payload.get(4..)?.as_chunks::<14>();
        let (resupply_seconds, resupplying) = match remainder {
            [] => (0, false),
            [lo, hi, phase @ (0 | 1)] => (u16::from_le_bytes([*lo, *hi]), *phase == 1),
            _ => return None,
        };
        if chunks.len() > MAX_POINTS
            || index >= chunks.len()
            || resupply_seconds > if resupplying { 50 } else { 600 }
            || (resupplying && index != 0)
        {
            return None;
        }
        let mut points = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let point = Waypoint {
                position: [
                    i32::from_le_bytes(chunk[..4].try_into().ok()?),
                    i32::from_le_bytes(chunk[4..8].try_into().ok()?),
                    i32::from_le_bytes(chunk[8..12].try_into().ok()?),
                ],
                wait: u16::from_le_bytes(chunk[12..].try_into().ok()?),
            };
            if !valid_point(&point) {
                return None;
            }
            points.push(point);
        }
        if remaining > points[index].wait {
            return None;
        }
        Some(Self {
            id,
            points,
            index,
            remaining,
            retreating,
            resupply_seconds,
            resupplying,
        })
    }

    pub(crate) fn retreating(&self) -> bool {
        self.retreating
    }
}

type Id = [u8; 16];

// Resolve only the explicitly assigned UUIDs, never the current loaded group.
fn squad(world: World<'_>, mob: Entity<'_>, leader: &Recruit) -> Vec<(Member, i32)> {
    let (Some(owner), Some(group), Some(entities), Some(mobs)) =
        (leader.owner, leader.group, ENTITIES.get(), MOBS.get())
    else {
        return Vec::new();
    };
    let Some(leader_id) = mobs.uuid(mob) else {
        return Vec::new();
    };
    let selection = crate::groups::resolve_id(world, owner, group);
    let Some(routes) = load(world) else {
        return Vec::new();
    };
    let Some(army) = routes.army(owner, leader_id) else {
        return Vec::new();
    };
    if !selection.contains(army.group) || army.leader_epoch != leader.ownership_epoch {
        return Vec::new();
    }
    army.members
        .iter()
        .filter_map(|member| {
            let id = mobs.by_uuid(world, &member.id())?;
            if id == mob.id() {
                return None;
            }
            entities
                .with_entity(world, id, |unit| {
                    (unit.flags() & ENTITY_ALIVE != 0
                        && ai::state(unit).is_some_and(|state| {
                            member_matches(&selection, owner, member.id(), mobs.uuid(unit), &state)
                                && member.epoch() == state.ownership_epoch
                        }))
                    .then_some((*member, id))
                })
                .flatten()
        })
        .collect()
}

fn member_matches(
    selection: &crate::groups::Selection,
    owner: Id,
    expected: Id,
    actual: Option<Id>,
    state: &Recruit,
) -> bool {
    actual == Some(expected)
        && selection.matches(state, owner)
        && !matches!(state.class, Class::PatrolLeader | Class::Captain)
        && state.route.is_none()
        && !crate::special::delivering(state)
}

// A loaded leader must still own the same roster tenure. An unloaded leader
// is not a different entity: keep the member's saved assignment but do not
// issue navigation toward an unrelated or recycled runtime identity.
pub(crate) fn companion_leader(
    world: World<'_>,
    owner: Id,
    leader: Id,
    epoch: u64,
) -> Option<Recruit> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    entities.with_entity(world, mobs.by_uuid(world, &leader)?, |entity| {
        let state = ai::state(entity)?;
        (entity.flags() & ENTITY_ALIVE != 0
            && mobs.uuid(entity) == Some(leader)
            && state.owner == Some(owner)
            && state.ownership_epoch == epoch
            && matches!(state.class, Class::PatrolLeader | Class::Captain))
        .then_some(state)
    })?
}

// AbstractLeaderEntity.moveToCurrentWaypoint / FormationUtils.lineFormation:
// four recruits per row, 1.75 spacing, and row distance = spacing * 1.75.
fn patrol_line_slot(
    center: [f64; 3],
    waypoint: [i32; 3],
    index: usize,
    count: usize,
) -> Option<[f64; 3]> {
    if index >= count {
        return None;
    }
    let dx = f64::from(waypoint[0]) + 0.5 - center[0];
    let dz = f64::from(waypoint[2]) + 0.5 - center[2];
    let length = dx.hypot(dz);
    if !length.is_finite() || length <= 5.0_f64.sqrt() {
        return None;
    }
    let (fx, fz) = (dx / length, dz / length);
    let row = index / 4;
    let row_count = (count - row * 4).min(4);
    let lateral = (index % 4) as f64 - (row_count - 1) as f64 / 2.0;
    let back = row as f64 * 1.75 * 1.75;
    Some([
        center[0] - fx * back - fz * lateral * 1.75,
        center[1],
        center[2] - fz * back + fx * lateral * 1.75,
    ])
}

pub(crate) fn companion_patrol_slot(
    world: World<'_>,
    member: &Recruit,
    uuid: Id,
    leader_state: &Recruit,
    center: [f64; 3],
) -> Option<[f64; 3]> {
    let owner = member.owner?;
    let (leader, epoch) = member.army_leader?;
    let route = leader_state.route.as_ref()?;
    if route.resupplying || route.remaining != 0 {
        return None;
    }
    let routes = load(world)?;
    let army = routes.army(owner, leader)?;
    let selection = crate::groups::resolve_id(world, owner, army.group);
    if army.leader_epoch != epoch
        || !selection.matches(member, owner)
        || !selection.matches(leader_state, owner)
    {
        return None;
    }
    // Index the saved roster, not the currently loaded entities. An unloaded
    // member leaves a gap rather than forcing its neighbors into new slots.
    let index = army
        .members
        .iter()
        .position(|entry| entry.id() == uuid && entry.epoch() == member.ownership_epoch)?;
    patrol_line_slot(
        center,
        route.points.get(route.index)?.position,
        index,
        army.members.len(),
    )
}

fn set_companion_order(member: &mut Recruit, leader: Id, epoch: u64, leader_state: &Recruit) {
    let newly_assigned = member.army_leader != Some((leader, epoch));
    member.army_leader = Some((leader, epoch));
    if newly_assigned {
        member.set_aggression(leader_state.aggression);
        if let Some(upkeep) = &leader_state.upkeep {
            member.upkeep = Some(upkeep.clone());
        }
    }
    // Forced supply visits take precedence over protection, then members
    // automatically rejoin their commander when the visit finishes.
    if member.upkeep.as_ref().is_some_and(|upkeep| upkeep.forced) {
        member.order = Order::Wander;
        member.target_order = None;
    } else if !matches!(
        member.target_order,
        Some(crate::orders::TargetOrder::Mount(..))
    ) || leader_state.class != Class::Captain
    {
        member.order = Order::Protect;
        member.target_order = Some(crate::orders::TargetOrder::Protect(leader));
    }
    member.move_target = None;
    member.clear_formation();
}

fn clear_companion_order(member: &mut Recruit, at: [f64; 3]) {
    if member.army_leader.take().is_some() {
        member.order = Order::Hold;
        member.anchor = at;
        member.target_order = None;
        member.move_target = None;
        member.clear_formation();
        if let Some(upkeep) = &mut member.upkeep {
            upkeep.finish_visit();
        }
    }
}

/// The archive is authoritative across chunk reloads; reconcile the member
/// on its loaded guard tick instead of relying on all members being loaded
/// when a player assigns or removes the army.
pub(crate) fn reconcile_companion(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
) -> Option<Recruit> {
    let owner = state.owner?;
    if matches!(state.class, Class::PatrolLeader | Class::Captain)
        || state.route.is_some()
        || crate::special::delivering(state)
    {
        return None;
    }
    if state.army_leader.is_none() && state.group.is_none_or(|group| group == owner) {
        return None;
    }
    let mobs = MOBS.get()?;
    let uuid = mobs.uuid(mob)?;
    let routes = load(world)?;
    let mut next = state.clone();
    let mut target = None;
    let army = state.group.and_then(|group| {
        let selection = crate::groups::resolve_id(world, owner, group);
        routes.armies.iter().find(|army| {
            army.owner == owner
                && army.leader != uuid
                && selection.contains(army.group)
                && army
                    .members
                    .iter()
                    .any(|member| member.id() == uuid && member.epoch() == state.ownership_epoch)
        })
    });
    if let Some(army) = army {
        if let Some(leader) = companion_leader(world, owner, army.leader, army.leader_epoch) {
            let selection = crate::groups::resolve_id(world, owner, army.group);
            if selection.matches(&leader, owner) {
                set_companion_order(&mut next, army.leader, army.leader_epoch, &leader);
                if !next.upkeep.as_ref().is_some_and(|upkeep| upkeep.forced)
                    && !leader
                        .route
                        .as_ref()
                        .is_some_and(|route| route.resupplying || route.retreating)
                    && let Some(order) =
                        tactics::member_order(world, uuid, &next).filter(|order| !order.patrol)
                {
                    next.set_aggression(leader.aggression);
                    next.order = if order.post.is_some() {
                        Order::HoldHere
                    } else {
                        Order::Wander
                    };
                    if let Some(post) = order.post {
                        next.anchor = post;
                    }
                    next.target_order = None;
                    next.force_shield = order.shield;
                    target = order.target;
                } else if leader.class == Class::PatrolLeader {
                    next.force_shield = false;
                }
            } else {
                clear_companion_order(&mut next, mob.view()?.position);
            }
        } else if mobs.by_uuid(world, &army.leader).is_some() {
            // Loaded, but no longer the owned leader (dead, replaced or transferred).
            clear_companion_order(&mut next, mob.view()?.position);
        }
    } else {
        clear_companion_order(&mut next, mob.view()?.position);
    }
    let changed = next != *state;
    if changed && !mobs.set_state(mob, &next.encode()) {
        return None;
    }
    if let Some(ai) = MOB_AI.get() {
        if changed {
            ai.stop(mob);
        }
        let desired = target.and_then(|(id, uuid)| {
            (mobs.by_uuid(world, &uuid) == Some(id) && ai::can_attack(&next, world, mob, id))
                .then_some(id)
        });
        if (changed || desired.is_some()) && ai.target(mob) != desired {
            let _ = ai.set_target(world, mob, desired);
        }
    }
    changed.then_some(next)
}

fn begin_resupply(world: World<'_>, mob: Entity<'_>, state: &Recruit, at: [f64; 3]) -> bool {
    let (Some(route), Some(owner), Some(source), Some(mobs), Some(entities), Some(api)) = (
        &state.route,
        state.owner,
        &state.upkeep,
        MOBS.get(),
        ENTITIES.get(),
        MOB_AI.get(),
    ) else {
        return false;
    };
    if route.index != 0 || route.remaining != 0 || route.resupplying {
        return false;
    }
    let Some(target) = crate::upkeep::commander_target(world, owner, source, at) else {
        return false;
    };
    let selection = state
        .group
        .map(|group| crate::groups::resolve_id(world, owner, group));
    let members = squad(world, mob, state);
    let station = crate::captain::supply_station(world, mob, state);
    let ship_needs_supply = station.is_some_and(|(_, status)| {
        status.hull_damage > 10. || (status.has_cannons && status.cannon_balls < 32)
    });
    if route.resupply_seconds != 0 && !ship_needs_supply {
        let mut health = 0.0;
        let mut morale = 0.0;
        let mut count = 0.0;
        for (member, id) in &members {
            let _ = entities.with_entity(world, *id, |unit| {
                if mobs.uuid(unit) != Some(member.id()) {
                    return;
                }
                if let (Some((hp, _)), Some(recruit)) = (mobs.health(unit), ai::state(unit)) {
                    if recruit.owner != Some(owner) || recruit.ownership_epoch != member.epoch() {
                        return;
                    }
                    health += f64::from(hp);
                    morale += f64::from(recruit.morale);
                    count += 1.0;
                }
            });
        }
        if count == 0.0 || (health / count >= 25.0 && morale / count >= 40.0) {
            return false;
        }
    }
    if let (Some(selection), Some(commander), Some(routes)) =
        (selection.as_ref(), mobs.uuid(mob), load(world))
        && let Some(army) = routes.army(owner, commander)
        && army.leader_epoch == state.ownership_epoch
        && selection.contains(army.group)
    {
        let missing: Vec<_> = army
            .members
            .iter()
            .filter(|member| mobs.by_uuid(world, &member.id()).is_none())
            .map(|member| (member.id(), member.epoch()))
            .collect();
        let moddedmc_api::Pos { x, y, z } = target.position;
        if crate::groups::queue_resupply(
            world,
            owner,
            selection,
            &missing,
            crate::groups::ArmyOrder::Resupply {
                commander,
                commander_epoch: state.ownership_epoch,
                position: [x, y, z],
                entity: target.entity,
            },
        )
        .is_none()
        {
            return false;
        }
    }
    let mut updated = state.clone();
    let Some(route) = updated.route.as_mut() else {
        return false;
    };
    route.resupplying = true;
    route.resupply_seconds = 50;
    route.retreating = false;
    updated.upkeep = Some(target.clone());
    if let Some((ship, _)) = station {
        updated.remembered_mount = Some(ship);
    }
    if !mobs.set_state(mob, &updated.encode()) {
        return false;
    }
    let _ = api.set_target(world, mob, None);
    for (identity, id) in members {
        let _ = entities.with_entity(world, id, |unit| {
            if mobs.uuid(unit) != Some(identity.id()) || unit.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            let Some(mut member) = ai::state(unit) else {
                return;
            };
            if !selection.as_ref().is_some_and(|selection| {
                member_matches(selection, owner, identity.id(), mobs.uuid(unit), &member)
                    && member.ownership_epoch == identity.epoch()
            }) {
                return;
            }
            force_supply_visit(&mut member, target.clone());
            if mobs.set_state(unit, &member.encode()) {
                api.stop(unit);
                let _ = api.set_target(world, unit, None);
            }
        });
    }
    true
}

pub(crate) fn force_supply_visit(state: &mut Recruit, target: crate::upkeep::Upkeep) {
    state.order = Order::Wander;
    state.move_target = None;
    state.clear_formation();
    state.target_order = None;
    state.upkeep = Some(target);
}

pub(crate) fn resupply_order_valid(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    commander: Id,
    epoch: u64,
) -> bool {
    let (Some(owner), Some(group), Some(mobs), Some(routes)) =
        (state.owner, state.group, MOBS.get(), load(world))
    else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    if mobs.by_uuid(world, &commander).is_some()
        && companion_leader(world, owner, commander, epoch).is_none()
    {
        return false;
    }
    let selection = crate::groups::resolve_id(world, owner, group);
    routes.army(owner, commander).is_some_and(|army| {
        army.leader_epoch == epoch
            && selection.contains(army.group)
            && member_matches(&selection, owner, uuid, Some(uuid), state)
            && army
                .members
                .iter()
                .any(|member| member.id() == uuid && member.epoch() == state.ownership_epoch)
    })
}

pub(crate) fn tick_resupply(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(entities), Some(mut state)) =
        (MOBS.get(), ENTITIES.get(), ai::state(mob))
    else {
        return;
    };
    let Some(route) = &state.route else { return };
    let pending = |recruit: &Recruit| recruit.upkeep.as_ref().is_some_and(|target| target.forced);
    if route.resupply_seconds == 0 && !route.resupplying {
        return;
    }
    let captain_return = state.class == Class::Captain
        && state.remembered_mount.is_some()
        && moddedmc_api::services::ship_operator::supports_supply();
    if captain_return
        && route.resupplying
        && route.resupply_seconds != 0
        && let (Some(ship), Some(owner)) = (state.remembered_mount, state.owner)
        && let Some((hull, _)) = crate::orders::mount_position(world, ship, owner, Class::Captain)
        && entities.with_entity(world, hull, |vessel| {
            moddedmc_api::services::ship_operator::supply_status(vessel)
                .is_some_and(|status| status.speed.abs() < 0.01)
        }) == Some(true)
    {
        if mob.vehicle() == Some(hull) {
            let _ = mob.stop_riding();
        }
        for (identity, id) in squad(world, mob, &state) {
            let _ = entities.with_entity(world, id, |unit| {
                if mobs.uuid(unit) == Some(identity.id())
                    && unit.vehicle().is_some()
                    && ai::state(unit).is_some_and(|member| {
                        member.owner == Some(owner)
                            && member.ownership_epoch == identity.epoch()
                            && pending(&member)
                    })
                {
                    let _ = unit.stop_riding();
                }
            });
        }
    }
    let mut completed = route.resupplying
        && route.resupply_seconds <= u16::from(!captain_return)
        && !pending(&state)
        && !squad(world, mob, &state).into_iter().any(|(identity, id)| {
            entities
                .with_entity(world, id, |unit| {
                    mobs.uuid(unit) == Some(identity.id())
                        && ai::state(unit).is_some_and(|member| {
                            member.owner == state.owner
                                && member.ownership_epoch == identity.epoch()
                                && pending(&member)
                        })
                })
                .unwrap_or(false)
        });
    if completed && captain_return {
        let Some(ship) = state.remembered_mount else {
            return;
        };
        completed = finish_captain_resupply(world, mob, &mut state, ship);
    }
    let Some(route) = state.route.as_mut() else {
        return;
    };
    if completed {
        route.resupplying = false;
        route.resupply_seconds = 600;
        route.retreating = false;
        route.arrive();
    } else if route.resupply_seconds != 0 {
        route.resupply_seconds -= 1;
    } else {
        return;
    }
    let _ = mobs.set_state(mob, &state.encode());
}

pub(crate) fn tick_tactics(world: World<'_>, leader: Entity<'_>) {
    let now = tick_count();
    if !(now / 20)
        .wrapping_add(leader.id() as u64)
        .is_multiple_of(10)
    {
        return;
    }
    let Some((state, uuid)) = ai::state(leader).zip(MOBS.get().and_then(|mobs| mobs.uuid(leader)))
    else {
        return;
    };
    if !matches!(state.class, Class::PatrolLeader | Class::Captain)
        || !state
            .route
            .as_ref()
            .is_some_and(|route| !route.resupplying && !route.retreating)
    {
        return;
    }
    let Some(owner) = state.owner else { return };
    let Some(archive) = load(world) else { return };
    let Some(army) = archive
        .army(owner, uuid)
        .filter(|army| army.leader_epoch == state.ownership_epoch)
    else {
        tactics::clear(world, uuid);
        return;
    };
    let members = squad(world, leader, &state);
    tactics::plan(
        world,
        leader,
        &state,
        uuid,
        army.enemy_action,
        members.into_iter().map(|(_, id)| id),
    );
}

fn finish_captain_resupply(
    world: World<'_>,
    captain: Entity<'_>,
    state: &mut Recruit,
    ship: Id,
) -> bool {
    let (Some(mobs), Some(entities), Some(owner)) = (MOBS.get(), ENTITIES.get(), state.owner)
    else {
        return false;
    };
    let Some((ship_entity, _)) = crate::orders::mount_position(world, ship, owner, Class::Captain)
    else {
        return false;
    };
    if captain.vehicle() != Some(ship_entity) {
        if (captain.vehicle().is_none() || captain.stop_riding())
            && remount_for_resupply(state, ship)
        {
            let _ = mobs.set_state(captain, &state.encode());
        }
        return false;
    }
    if crate::captain::resupply(world, captain, state) != Some(false) {
        return false;
    }
    let mut complete = true;
    for (identity, id) in squad(world, captain, state) {
        let aboard = entities.with_entity(world, id, |unit| {
            if mobs.uuid(unit) != Some(identity.id()) {
                return true;
            }
            let Some(mut member) = ai::state(unit).filter(|member| {
                member.owner == Some(owner) && member.ownership_epoch == identity.epoch()
            }) else {
                return true;
            };
            if unit.vehicle() == Some(ship_entity) {
                return true;
            }
            if (unit.vehicle().is_none() || unit.stop_riding())
                && remount_for_resupply(&mut member, ship)
            {
                let _ = mobs.set_state(unit, &member.encode());
            }
            false
        });
        complete &= aboard != Some(false);
    }
    complete
}

fn remount_for_resupply(state: &mut Recruit, ship: Id) -> bool {
    if matches!(state.target_order, Some(crate::orders::TargetOrder::Mount(target, _)) if target == ship)
    {
        return false;
    }
    state.target_order = Some(crate::orders::TargetOrder::Mount(ship, 10));
    state.order = Order::Hold;
    true
}

// AbstractLeaderEntity.hurt: retreat below a quarter of maximum health.
// Read the latest state because the guard may have just saved food/morale.
pub(crate) fn retreat_if_needed(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(ai), Some(mut state)) = (MOBS.get(), MOB_AI.get(), ai::state(mob)) else {
        return false;
    };
    let Some(route) = state.route.as_mut() else {
        return false;
    };
    if route.retreating || route.resupplying {
        return true;
    }
    if !mobs
        .health(mob)
        .is_some_and(|(health, max)| health > 0.0 && health < max * 0.25)
    {
        return false;
    }
    route.retreating = true;
    route.remaining = 0;
    if !mobs.set_state(mob, &state.encode()) {
        return false;
    }
    let _ = ai.set_target(world, mob, None);
    if let (Some(owner), Some(entities)) = (state.owner, ENTITIES.get())
        && let Some(id) = mobs.by_uuid(world, &owner)
    {
        let _ = entities.with_entity(world, id, |player| {
            mobs.message(
                player,
                "Your patrol leader is retreating to the first waypoint",
                false,
            )
        });
    }
    true
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(route), Some(ai)) = (&state.route, MOB_AI.get()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if crate::captain::mounted(world, mob, state) || crate::upkeep::needs_visit(world, mob, state) {
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    if route.resupplying {
        ai.stop(mob);
        return false;
    }
    if phase != goal_phase::START && (phase != goal_phase::TICK || !tick_count().is_multiple_of(20))
    {
        return false;
    }
    if !route.retreating
        && let Some(order) = tactics::leader_order(world, mob, state).filter(|order| !order.patrol)
    {
        if let Some(post) = order.post {
            let _ = ai.walk_to(mob, post, 1.);
        } else {
            ai.stop(mob);
        }
        return false;
    }
    let [x, _, z] = route.points[route.index].position;
    let Some(y) = world.surface_height(x, z, heightmap::WORLD_SURFACE) else {
        ai.stop(mob);
        return false;
    };
    let target = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
    let Some(position) = mob.view().map(|v| v.position) else {
        return false;
    };
    let squared: f64 = position
        .into_iter()
        .zip(target)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    if squared > 5.0 {
        let _ = ai.walk_to(mob, target, 1.0);
    } else {
        ai.stop(mob);
        if phase == goal_phase::TICK {
            arrive(world, mob, state, position);
        }
    }
    false
}

pub(crate) fn captain_waypoint(
    world: World<'_>,
    captain: Entity<'_>,
    state: &Recruit,
    route: &ActiveRoute,
    position: [f64; 3],
) -> Option<[f64; 3]> {
    if route.resupplying || crate::upkeep::needs_visit(world, captain, state) {
        return None;
    }
    let [x, _, z] = route.points.get(route.index)?.position;
    let target = [f64::from(x) + 0.5, position[1], f64::from(z) + 0.5];
    if (target[0] - position[0]).powi(2) + (target[2] - position[2]).powi(2) <= 150. {
        if tick_count().is_multiple_of(20) {
            arrive(world, captain, state, position);
        }
        return None;
    }
    Some(target)
}

fn arrive(world: World<'_>, mob: Entity<'_>, state: &Recruit, position: [f64; 3]) {
    let Some(mobs) = MOBS.get() else { return };
    if begin_resupply(world, mob, state, position) {
        return;
    }
    let mut updated = state.clone();
    let Some(route) = updated.route.as_mut() else {
        return;
    };
    if route.retreating && route.index == 0 {
        if !mobs
            .health(mob)
            .is_some_and(|(health, max)| health >= max * 0.25)
        {
            return;
        }
        route.retreating = false;
    } else {
        route.arrive();
    }
    let _ = mobs.set_state(mob, &updated.encode());
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Route {
    owner: [u8; 16],
    #[serde(default)]
    id: u64,
    name: String,
    points: Vec<Waypoint>,
}

#[derive(Default, Serialize, Deserialize)]
struct Routes {
    routes: Vec<Route>,
    #[serde(default)]
    next: u64,
    #[serde(default)]
    armies: Vec<Army>,
}

#[derive(Serialize, Deserialize)]
struct Army {
    owner: Id,
    leader: Id,
    #[serde(default)]
    leader_epoch: u64,
    group: Id,
    members: Vec<Member>,
    #[serde(default)]
    enemy_action: EnemyAction,
}

/// Older archives stored bare UUIDs; those refer only to the original tenure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum Member {
    Current { id: Id, epoch: u64 },
    Legacy(Id),
}

impl Member {
    fn id(self) -> Id {
        match self {
            Self::Current { id, .. } | Self::Legacy(id) => id,
        }
    }

    fn epoch(self) -> u64 {
        match self {
            Self::Current { epoch, .. } => epoch,
            Self::Legacy(_) => 0,
        }
    }
}

fn load(world: World<'_>) -> Option<Routes> {
    let (saved, key) = (SAVED.get()?, KEY.get()?);
    match saved.read(&world, *key) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Routes::default()),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 48 && !name.chars().any(char::is_control)
}

fn valid_point(point: &Waypoint) -> bool {
    point.position.iter().all(|n| n.unsigned_abs() < 30_000_000)
}

impl Routes {
    fn army(&self, owner: Id, leader: Id) -> Option<&Army> {
        self.armies
            .iter()
            .find(|army| army.owner == owner && army.leader == leader)
    }

    fn clear_army(&mut self, owner: Id, leader: Id) {
        self.armies
            .retain(|army| army.owner != owner || army.leader != leader);
    }

    fn assign_army(
        &mut self,
        owner: Id,
        leader: Id,
        leader_epoch: u64,
        group: Id,
        mut members: Vec<Member>,
    ) -> bool {
        members.sort_unstable_by_key(|member| member.id());
        members.dedup_by_key(|member| member.id());
        members.retain(|member| member.id() != leader);
        if group == owner || members.is_empty() || members.len() > MAX_ARMY_MEMBERS {
            return false;
        }
        let enemy_action = self
            .army(owner, leader)
            .filter(|army| army.leader_epoch == leader_epoch)
            .map_or(EnemyAction::default(), |army| army.enemy_action);
        self.clear_army(owner, leader);
        // A recruit can belong to only one army for its current owner.
        for army in self.armies.iter_mut().filter(|army| army.owner == owner) {
            army.members.retain(|member| {
                members
                    .binary_search_by_key(&member.id(), |candidate| candidate.id())
                    .is_err()
            });
        }
        self.armies.retain(|army| !army.members.is_empty());
        self.armies.push(Army {
            owner,
            leader,
            leader_epoch,
            group,
            members,
            enemy_action,
        });
        true
    }

    fn allocate_id(&mut self) -> Option<u64> {
        self.next = self.next.checked_add(1)?;
        Some(self.next)
    }

    fn ensure_id(&mut self, owner: Id, name: &str) -> Option<u64> {
        let id = self.get(owner, name)?.id;
        if id != 0 {
            return Some(id);
        }
        let id = self.allocate_id()?;
        self.get_mut(owner, name)?.id = id;
        Some(id)
    }

    fn identify_routes(&mut self, owner: Id) -> Option<bool> {
        let mut changed = false;
        for route in self
            .routes
            .iter_mut()
            .filter(|route| route.owner == owner && route.id == 0)
        {
            self.next = self.next.checked_add(1)?;
            route.id = self.next;
            changed = true;
        }
        Some(changed)
    }

    fn transfer(&mut self, owner: [u8; 16], name: &str, recipient: [u8; 16]) -> bool {
        let Some(route) = self.get(owner, name).cloned() else {
            return false;
        };
        if !route.points.iter().all(valid_point)
            || route.points.len() > MAX_POINTS
            || !self.create(recipient, name)
        {
            return false;
        }
        if let Some(copy) = self.get_mut(recipient, name) {
            copy.points = route.points;
        }
        true
    }

    fn get(&self, owner: [u8; 16], name: &str) -> Option<&Route> {
        self.routes
            .iter()
            .find(|r| r.owner == owner && r.name == name)
    }

    fn get_mut(&mut self, owner: [u8; 16], name: &str) -> Option<&mut Route> {
        self.routes
            .iter_mut()
            .find(|r| r.owner == owner && r.name == name)
    }

    fn create(&mut self, owner: [u8; 16], name: &str) -> bool {
        if !valid_name(name)
            || self.get(owner, name).is_some()
            || self.routes.iter().filter(|r| r.owner == owner).count() >= MAX_ROUTES
        {
            return false;
        }
        let Some(id) = self.allocate_id() else {
            return false;
        };
        self.routes.push(Route {
            owner,
            id,
            name: name.to_owned(),
            points: Vec::new(),
        });
        true
    }

    fn rename(&mut self, owner: [u8; 16], name: &str, new: &str) -> bool {
        if !valid_name(new) || self.get(owner, new).is_some() {
            return false;
        }
        let Some(route) = self.get_mut(owner, name) else {
            return false;
        };
        route.name = new.to_owned();
        true
    }

    fn delete(&mut self, owner: [u8; 16], name: &str) -> bool {
        let before = self.routes.len();
        self.routes.retain(|r| r.owner != owner || r.name != name);
        self.routes.len() != before
    }
}

impl Route {
    fn import(&mut self, start: usize, encoded: &str) -> bool {
        // The starting index prevents accidental duplicate or out-of-order imports.
        if start != self.points.len() || encoded.len() > 128 {
            return false;
        }
        let points: Option<Vec<_>> = encoded
            .split(';')
            .map(|part| {
                let mut fields = part.split(',');
                let point = Waypoint {
                    position: [
                        fields.next()?.parse().ok()?,
                        fields.next()?.parse().ok()?,
                        fields.next()?.parse().ok()?,
                    ],
                    wait: fields.next()?.parse().ok()?,
                };
                (fields.next().is_none() && valid_point(&point)).then_some(point)
            })
            .collect();
        let Some(points) = points else { return false };
        if points.is_empty() || points.len() > SHARE_POINTS || start + points.len() > MAX_POINTS {
            return false;
        }
        self.points.extend(points);
        true
    }

    fn export(&self, start: usize) -> Option<String> {
        let points = self.points.get(start..)?;
        if points.is_empty() {
            return None;
        }
        Some(
            points
                .iter()
                .take(SHARE_POINTS)
                .map(|point| {
                    let [x, y, z] = point.position;
                    format!("{x},{y},{z},{}", point.wait)
                })
                .collect::<Vec<_>>()
                .join(";"),
        )
    }

    fn add(&mut self, point: Waypoint) -> bool {
        if self.points.len() >= MAX_POINTS || !valid_point(&point) {
            return false;
        }
        self.points.push(point);
        true
    }

    fn edit(&mut self, index: usize, point: Waypoint) -> bool {
        if !valid_point(&point) {
            return false;
        }
        let Some(existing) = self.points.get_mut(index) else {
            return false;
        };
        *existing = point;
        true
    }

    fn remove(&mut self, index: usize) -> bool {
        if index >= self.points.len() {
            return false;
        }
        self.points.remove(index);
        true
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    nodes: &mut Vec<Node<'static>>,
) -> Result<(), RegistrationError> {
    let saved = SAVED.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saved.register(reg, "authored_routes")?);
    let root = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "route",
        argument: Argument::Literal,
        tag: None,
    });
    for (offset, (name, args)) in [
        ("list", &[][..]),
        ("create", &["name"][..]),
        ("rename", &["name", "new_name"][..]),
        ("delete", &["name"][..]),
        ("show", &["name"][..]),
        ("add", &["name", "x", "y", "z", "wait"][..]),
        ("edit", &["name", "index", "x", "y", "z", "wait"][..]),
        ("remove", &["name", "index"][..]),
        ("assign", &["name", "recruit"][..]),
        ("clear", &["recruit"][..]),
        ("transfer", &["name", "recipient"][..]),
        ("export", &["name", "index"][..]),
        ("import", &["name", "index", "data"][..]),
        ("army-assign", &["recruit"][..]),
        ("army-clear", &["recruit"][..]),
        ("army-show", &["recruit"][..]),
        ("map", &["name"][..]),
        ("army-screen", &["recruit"][..]),
        ("screen", &[][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = FIRST + offset as u64;
        let mut parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name,
            argument: Argument::Literal,
            tag: args.is_empty().then_some(tag),
        });
        for (i, &name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            let argument = match name {
                "x" | "y" | "z" => Argument::Integer {
                    min: -29_999_999,
                    max: 29_999_999,
                },
                "wait" => Argument::Integer {
                    min: 0,
                    max: i32::from(u16::MAX),
                },
                "index" => Argument::Integer {
                    min: 1,
                    max: MAX_POINTS as i32,
                },
                "recruit" => Argument::Entity,
                "recipient" => Argument::Player,
                _ => Argument::String,
            };
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument,
                tag: (i + 1 == args.len()).then_some(tag),
            });
            parent = next;
        }
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (FIRST..=FIRST + 18).contains(&tag)
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(saved), Some(key)) =
        (command.player, MOBS.get(), SAVED.get(), KEY.get())
    else {
        return 0;
    };
    let name = commands.string(&command, "name").unwrap_or_default();
    let mut selected = None;
    if matches!(tag - FIRST, 8 | 9 | 13..=15 | 17)
        && !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
            selected = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let mut recipient = None;
    if tag == FIRST + 10
        && !commands.select(&command, "recipient", Argument::Player, |_, entity, _| {
            recipient = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let index = commands
        .integer(&command, "index")
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| i.checked_sub(1));
    let point = (|| {
        Some(Waypoint {
            position: [
                commands.integer(&command, "x")?,
                commands.integer(&command, "y")?,
                commands.integer(&command, "z")?,
            ],
            wait: u16::try_from(commands.integer(&command, "wait")?).ok()?,
        })
    })();
    let _lock = EDIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let result = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            if tag == FIRST + 9 {
                return Some(assign(world, sender, owner, selected?, None));
            }
            let Some(mut routes) = load(world) else {
                return Some(Err("Saved routes are unreadable"));
            };
            let changed = match tag - FIRST {
                18 => {
                    if routes.identify_routes(owner)?
                        && saved.commit(&world, *key, &serde_json::to_vec(&routes).ok()?)
                            != Some(true)
                    {
                        return Some(Err("Could not save route identities"));
                    }
                    show_library(&player, &routes, owner, "", None);
                    return Some(Ok(()));
                }
                0 => {
                    let names: Vec<_> = routes
                        .routes
                        .iter()
                        .filter(|r| r.owner == owner)
                        .map(|r| r.name.as_str())
                        .collect();
                    command.reply(&format!("Routes: {}", names.join(", ")));
                    return Some(Ok(()));
                }
                1 => routes.create(owner, &name),
                2 => commands
                    .string(&command, "new_name")
                    .is_some_and(|new| routes.rename(owner, &name, &new)),
                3 => routes.delete(owner, &name),
                4 => {
                    let Some(route) = routes.get(owner, &name) else {
                        return Some(Err("Unknown owned route"));
                    };
                    command.reply(&format!("{}: {} waypoints", route.name, route.points.len()));
                    for (i, point) in route.points.iter().enumerate() {
                        let [x, y, z] = point.position;
                        command.reply(&format!("{}: {x} {y} {z}, wait {}s", i + 1, point.wait));
                    }
                    return Some(Ok(()));
                }
                16 => {
                    let Some(id) = routes.ensure_id(owner, &name) else {
                        return Some(Err("Unknown owned route"));
                    };
                    let bytes = serde_json::to_vec(&routes).ok()?;
                    if saved.commit(&world, *key, &bytes) != Some(true) {
                        return Some(Err("Could not save route identity"));
                    }
                    let route = routes
                        .routes
                        .iter()
                        .find(|route| route.owner == owner && route.id == id)?;
                    show_map(&player, world, sender.view()?.position, route, "");
                    return Some(Ok(()));
                }
                5 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| point.is_some_and(|p| r.add(p))),
                6 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| index.zip(point).is_some_and(|(i, p)| r.edit(i, p))),
                7 => routes
                    .get_mut(owner, &name)
                    .is_some_and(|r| index.is_some_and(|i| r.remove(i))),
                8 => {
                    if routes.ensure_id(owner, &name).is_none() {
                        return Some(Err("Unknown owned route"));
                    }
                    // Persist the ID before putting it into the leader's state.
                    let bytes = serde_json::to_vec(&routes).ok()?;
                    if saved.commit(&world, *key, &bytes) != Some(true) {
                        return Some(Err("Could not save route identity"));
                    }
                    let Some(route) = routes.get(owner, &name) else {
                        return Some(Err("Unknown owned route"));
                    };
                    return Some(assign(world, sender, owner, selected?, Some(route)));
                }
                10 => recipient.is_some_and(|recipient| routes.transfer(owner, &name, recipient)),
                11 => {
                    let Some(data) = routes
                        .get(owner, &name)
                        .and_then(|route| route.export(index?))
                    else {
                        return Some(Err("Unknown owned route or waypoint"));
                    };
                    let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
                    command.reply(&format!(
                        "/recruits route import \"{escaped}\" {} \"{data}\"",
                        index? + 1
                    ));
                    return Some(Ok(()));
                }
                12 => routes.get_mut(owner, &name).is_some_and(|route| {
                    index
                        .zip(commands.string(&command, "data"))
                        .is_some_and(|(start, data)| route.import(start, &data))
                }),
                13..=15 | 17 => {
                    let selected = selected?;
                    let Some((group, leader_epoch)) =
                        owned_leader_group(world, sender, owner, selected)
                    else {
                        return Some(Err("Select your own nearby living patrol leader"));
                    };
                    match tag - FIRST {
                        13 => {
                            let Some(group) = group else {
                                return Some(Err(
                                    "Assign the patrol leader to a named or banner group first",
                                ));
                            };
                            let members = nearby_members(world, sender, owner, group, selected)?;
                            if !routes.assign_army(owner, selected, leader_epoch, group, members) {
                                return Some(Err(
                                    "Assign a named or banner group with 1–512 nearby recruits",
                                ));
                            }
                        }
                        14 => routes.clear_army(owner, selected),
                        15 => {
                            let count = routes
                                .army(owner, selected)
                                .filter(|army| army.leader_epoch == leader_epoch)
                                .map_or(0, |army| army.members.len());
                            command
                                .reply(&format!("Assigned army: {count} saved recruit identities"));
                            return Some(Ok(()));
                        }
                        17 => {
                            let Some(army) = routes
                                .army(owner, selected)
                                .filter(|army| army.leader_epoch == leader_epoch)
                            else {
                                return Some(Err("Assign an army to that commander first"));
                            };
                            show_army(&player, army);
                            return Some(Ok(()));
                        }
                        _ => return None,
                    }
                    true
                }
                _ => false,
            };
            if !changed {
                return Some(Err("Invalid route change, name, or waypoint limit"));
            }
            let bytes = serde_json::to_vec(&routes).ok()?;
            Some(if saved.commit(&world, *key, &bytes) == Some(true) {
                Ok(())
            } else {
                Err("Could not save routes")
            })
        })
        .flatten();
    match result {
        Some(Ok(())) => {
            match tag - FIRST {
                0 | 4 | 11 | 15..=18 => {}
                8 => command.reply("Patrol route assigned and started"),
                9 => command.reply("Patrol route cleared"),
                10 => command.reply("Route copied to recipient"),
                13 => command.reply("Army roster assigned"),
                14 => command.reply("Army roster cleared"),
                _ => command.reply("Route saved"),
            }
            1
        }
        Some(Err(error)) => {
            command.reply(error);
            0
        }
        None => 0,
    }
}

fn route_revision(route: &Route) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut hash = DefaultHasher::new();
    route.name.hash(&mut hash);
    for point in &route.points {
        point.position.hash(&mut hash);
        point.wait.hash(&mut hash);
    }
    hash.finish()
}

const ARMY_MENU: &str = "recruits:army/";

fn show_army(player: &Player<'_>, army: &Army) {
    let leader = crate::unit_counts::id(army.leader);
    let current = army.enemy_action;
    let buttons = EnemyAction::ALL
        .into_iter()
        .map(|action| MenuButton {
            label: action.label().into(),
            action: format!("{ARMY_MENU}{leader}/{}", action.id()),
            tooltip: String::new(),
        })
        .collect();
    player.show_menu(&Menu {
        title: "Commander orders".into(),
        body: format!(
            "{} assigned recruits. On contact: {}.",
            army.members.len(),
            current.label()
        ),
        buttons,
    });
}

pub(crate) fn army_click(player: &Player<'_>, action: &str) {
    let Some((leader, policy)) = action
        .strip_prefix(ARMY_MENU)
        .and_then(|action| action.split_once('/'))
    else {
        return;
    };
    let (Some(leader), Some(policy), Some(mobs), Some(saved), Some(key)) = (
        crate::unit_counts::parse_id(leader),
        EnemyAction::parse(policy),
        MOBS.get(),
        SAVED.get(),
        KEY.get(),
    ) else {
        return;
    };
    let _edit = EDIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = player.with_entity_context(|world, sender| {
        let owner = mobs.uuid(sender)?;
        let (_, epoch) = owned_leader_group(world, sender, owner, leader)?;
        let mut routes = load(world)?;
        let army = routes.armies.iter_mut().find(|army| {
            army.owner == owner && army.leader == leader && army.leader_epoch == epoch
        })?;
        army.enemy_action = policy;
        if saved.commit(&world, *key, &serde_json::to_vec(&routes).ok()?) == Some(true) {
            tactics::clear(world, leader);
            show_army(player, routes.army(owner, leader)?);
        }
        Some(())
    });
}

fn show_map(player: &Player<'_>, world: World<'_>, at: [f64; 3], route: &Route, feedback: &str) {
    let revision = route_revision(route);
    let mut actions = serde_json::Map::new();
    let mut controls = Vec::new();
    let mut buttons = Vec::new();
    let library = format!("{ROUTE_LIBRARY}list");
    let delete = format!("{ROUTE_LIBRARY}confirm/{}/{revision}", route.id);
    for (label, action) in [("All routes", library), ("Delete route…", delete)] {
        actions.insert(action.clone(), false.into());
        controls.push(serde_json::json!({ "label": label, "action": action }));
    }
    for (label, operation, enabled) in [
        ("Add my position", "add", route.points.len() < MAX_POINTS),
        ("Remove last waypoint", "remove", !route.points.is_empty()),
        ("Refresh", "refresh", true),
    ] {
        if !enabled {
            continue;
        }
        let action = format!("{MAP_ACTION}{}/{revision}/{operation}", route.id);
        actions.insert(action.clone(), false.into());
        controls.push(serde_json::json!({"label": label, "action": action}));
        buttons.push(MenuButton {
            label: label.into(),
            action,
            tooltip: String::new(),
        });
    }
    let refresh = format!("{MAP_ACTION}{}/{revision}/refresh", route.id);
    let mut free_text_actions = Vec::new();
    for (label, operation, enabled) in [
        (
            "Add waypoint (X Z or X Y Z seconds)",
            "append",
            route.points.len() < MAX_POINTS,
        ),
        (
            "Replace waypoint (number X Y Z seconds)",
            "edit",
            !route.points.is_empty(),
        ),
        (
            "Set wait (number seconds)",
            "wait",
            !route.points.is_empty(),
        ),
        (
            "Move waypoint (number destination)",
            "move",
            route.points.len() > 1,
        ),
        (
            "Remove waypoint (number)",
            "delete",
            !route.points.is_empty(),
        ),
        ("Rename route (new name)", "rename", true),
        (
            "Import pasted waypoints",
            "import",
            route.points.len() < MAX_POINTS,
        ),
        (
            "Copy route to player in this world",
            "transfer",
            !route.points.is_empty(),
        ),
    ] {
        if !enabled {
            continue;
        }
        let typed = format!("{MAP_ACTION}{}/{revision}/{operation}", route.id);
        actions.insert(typed.clone(), true.into());
        free_text_actions.push(typed.clone());
        controls.push(serde_json::json!({
            "label": label, "action": refresh, "typed": typed, "free_text": true,
        }));
    }
    let mut points = Vec::with_capacity(route.points.len());
    let mut rows = Vec::with_capacity(route.points.len());
    for (i, point) in route.points.iter().enumerate() {
        let [x, y, z] = point.position;
        points.push([x, z]);
        rows.push(serde_json::json!({
            "label": format!("{}  {x} {y} {z}  ({}s)", i + 1, point.wait),
            "copy": route.export(i),
        }));
    }
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: serde_json::json!({
            "id": "recruits:route_map",
            "actions": actions,
            "free_text_actions": free_text_actions,
            "state": {
                "name": route.name, "points": points, "waypoints": rows, "controls": controls,
                "terrain": map_terrain(world, at, &route.points), "feedback": feedback,
                "editing": true, "copy_help": "Click waypoint to copy",
                "plot_help": "Scroll to zoom; right-drag to pan; click, then Add waypoint."
            }
        })
        .to_string(),
    });
    player.show_menu(&Menu {
        title: route.name.clone(),
        body: format!(
            "{} waypoints. Use /recruits route show to list coordinates.",
            route.points.len()
        ),
        buttons,
    });
}

fn show_library(
    player: &Player<'_>,
    routes: &Routes,
    owner: Id,
    feedback: &str,
    delete: Option<&Route>,
) {
    let refresh = format!("{ROUTE_LIBRARY}list");
    let mut rows = Vec::new();
    if let Some(route) = delete {
        rows.push((
            "Keep route".into(),
            format!("{ROUTE_LIBRARY}view/{}", route.id),
            false,
            None,
        ));
        rows.push((
            format!("Delete {}", route.name),
            format!(
                "{ROUTE_LIBRARY}delete/{}/{}",
                route.id,
                route_revision(route)
            ),
            false,
            None,
        ));
    } else {
        rows.push((
            "Create route".into(),
            format!("{ROUTE_LIBRARY}create"),
            true,
            None,
        ));
        for route in routes.routes.iter().filter(|route| route.owner == owner) {
            rows.push((
                format!("{} ({} waypoints)", route.name, route.points.len()),
                format!("{ROUTE_LIBRARY}open/{}", route.id),
                false,
                None,
            ));
        }
    }
    crate::editor::show(player, "Patrol routes", feedback, &refresh, rows);
}

pub(crate) fn library_click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(ROUTE_LIBRARY) else {
        return;
    };
    let (Some(mobs), Some(saved), Some(key)) = (MOBS.get(), SAVED.get(), KEY.get()) else {
        return;
    };
    let _edit = EDIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = player.with_entity_context(|world, sender| {
        let at = sender.view()?.position;
        let owner = mobs.uuid(sender)?;
        let mut routes = load(world)?;
        let (op, argument) = action.split_once('/').unwrap_or((action, ""));
        let find = |routes: &Routes, id: u64| {
            routes
                .routes
                .iter()
                .position(|route| route.owner == owner && route.id == id)
        };
        let write = |routes: &Routes| {
            let bytes = serde_json::to_vec(routes).ok()?;
            (saved.commit(&world, *key, &bytes) == Some(true)).then_some(())
        };
        match op {
            "list" => {
                if routes.identify_routes(owner)? {
                    write(&routes)?;
                }
                show_library(player, &routes, owner, "", None);
            }
            "create" => {
                if routes.create(owner, argument) {
                    write(&routes)?;
                    show_map(
                        player,
                        world,
                        at,
                        routes.get(owner, argument)?,
                        "Route created.",
                    );
                } else {
                    show_library(
                        player,
                        &routes,
                        owner,
                        "Invalid or duplicate name, or route limit reached.",
                        None,
                    );
                }
            }
            "open" | "view" => {
                let id = argument.parse::<u64>().ok().filter(|id| *id != 0)?;
                let route = &routes.routes[find(&routes, id)?];
                show_map(player, world, at, route, "");
            }
            "confirm" | "delete" => {
                let (id, revision) = argument.split_once('/')?;
                let index = find(&routes, id.parse().ok()?)?;
                let route = &routes.routes[index];
                if route_revision(route) != revision.parse::<u64>().ok()? {
                    show_map(
                        player,
                        world,
                        at,
                        route,
                        "Route changed. Review it before deleting.",
                    );
                } else if op == "confirm" {
                    show_library(
                        player,
                        &routes,
                        owner,
                        "Delete this saved route?",
                        Some(route),
                    );
                } else {
                    routes.routes.remove(index);
                    write(&routes)?;
                    show_library(player, &routes, owner, "Route deleted.", None);
                }
            }
            _ => return None,
        }
        Some(())
    });
}

const TERRAIN_WIDTH: usize = 24;
const TERRAIN_HEIGHT: usize = 18;

fn map_terrain(world: World<'_>, at: [f64; 3], points: &[Waypoint]) -> serde_json::Value {
    let mut min_x = (at[0].floor() as i32).clamp(-29_999_999, 29_999_999);
    let mut min_z = (at[2].floor() as i32).clamp(-29_999_999, 29_999_999);
    let (mut max_x, mut max_z) = (min_x, min_z);
    for point in points.iter().filter(|point| valid_point(point)) {
        let [x, _, z] = point.position;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }
    let step = ((max_x - min_x + 16) / TERRAIN_WIDTH as i32 + 1)
        .max((max_z - min_z + 16) / TERRAIN_HEIGHT as i32 + 1)
        .clamp(2, 59_999_998 / TERRAIN_WIDTH.max(TERRAIN_HEIGHT) as i32);
    let x0 = ((min_x + max_x - step * TERRAIN_WIDTH as i32) / 2)
        .clamp(-29_999_999, 30_000_000 - step * TERRAIN_WIDTH as i32);
    let z0 = ((min_z + max_z - step * TERRAIN_HEIGHT as i32) / 2)
        .clamp(-29_999_999, 30_000_000 - step * TERRAIN_HEIGHT as i32);
    let columns: Vec<_> = (0..TERRAIN_HEIGHT as i32)
        .flat_map(|z| {
            (0..TERRAIN_WIDTH as i32)
                .map(move |x| [x0 + x * step + step / 2, z0 + z * step + step / 2])
        })
        .collect();
    let sampled = world.surface_map_colors(&columns);
    let claims = (world.dimension_id() == Some("minecraft:overworld"))
        .then(|| crate::claim_commands::load_claims(world))
        .flatten();
    let colors: Vec<i32> = columns
        .iter()
        .enumerate()
        .map(|(index, &[x, z])| {
            let Some(height) = world.surface_height(x, z, heightmap::WORLD_SURFACE) else {
                return 0;
            };
            let shade = ((height + 64) / 3).clamp(0, 95) as u32;
            let rgb = match claims
                .as_ref()
                .and_then(|claims| claims.at(crate::claims::Chunk::from_block(x, z)))
            {
                Some(claim) if claim.main_attacker.is_some() => [143, 48, 40],
                Some(claim) if claim.admin => [95, 68, 132],
                Some(_) => [38, 81, 132],
                None => {
                    if let Some(sampled) = &sampled {
                        return if sampled[index] < 0 {
                            0
                        } else {
                            (0xff00_0000 | sampled[index] as u32) as i32
                        };
                    }
                    [36, 58, 43]
                }
            };
            (0xff00_0000 | ((rgb[0] + shade) << 16) | ((rgb[1] + shade) << 8) | (rgb[2] + shade))
                as i32
        })
        .collect();
    serde_json::json!([x0, z0, step, TERRAIN_WIDTH, TERRAIN_HEIGHT, colors])
}

fn edit_point(
    route: &mut Route,
    operation: &str,
    input: &str,
    surface: impl Fn(i32, i32) -> Option<i32>,
) -> Option<bool> {
    let mut fields = input.split_whitespace();
    let index = |field: Option<&str>| field?.parse::<usize>().ok()?.checked_sub(1);
    let number = |field: Option<&str>| field?.parse::<i32>().ok();
    let seconds = |field: Option<&str>| field?.parse::<u16>().ok();
    match operation {
        "append" | "edit" => {
            let slot = if operation == "edit" {
                Some(index(fields.next())?)
            } else {
                None
            };
            let x = number(fields.next())?;
            let next = number(fields.next())?;
            let (y, z, wait) = if let Some(z) = fields.next() {
                (next, z.parse().ok()?, seconds(fields.next())?)
            } else if slot.is_none()
                && x.unsigned_abs() < 30_000_000
                && next.unsigned_abs() < 30_000_000
            {
                (surface(x, next)?, next, 0)
            } else {
                return None;
            };
            let point = Waypoint {
                position: [x, y, z],
                wait,
            };
            (fields.next().is_none()).then(|| match slot {
                Some(index) => route.edit(index, point),
                None => route.add(point),
            })
        }
        "wait" => {
            let point = route.points.get_mut(index(fields.next())?)?;
            let wait = seconds(fields.next())?;
            (fields.next().is_none()).then(|| {
                point.wait = wait;
                true
            })
        }
        "move" => {
            let from = index(fields.next())?;
            let to = index(fields.next())?;
            (fields.next().is_none() && from < route.points.len() && to < route.points.len()).then(
                || {
                    let point = route.points.remove(from);
                    route.points.insert(to, point);
                    true
                },
            )
        }
        "delete" => {
            let index = index(fields.next())?;
            (fields.next().is_none()).then(|| route.remove(index))
        }
        _ => None,
    }
}

pub(crate) fn map_click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(MAP_ACTION) else {
        return;
    };
    let mut parts = action.splitn(4, '/');
    let (Some(id), Some(revision), Some(operation), input) = (
        parts.next().and_then(|value| value.parse::<u64>().ok()),
        parts.next().and_then(|value| value.parse::<u64>().ok()),
        parts.next(),
        parts.next(),
    ) else {
        return;
    };
    if id == 0 {
        return;
    }
    let (Some(mobs), Some(saved), Some(&key)) = (MOBS.get(), SAVED.get(), KEY.get()) else {
        return;
    };
    let _edit = EDIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = player.with_entity_context(|world, sender| {
        let owner = mobs.uuid(sender)?;
        let at = sender.view()?.position;
        let mut routes = load(world)?;
        let index = routes
            .routes
            .iter()
            .position(|route| route.owner == owner && route.id == id)?;
        let route = &mut routes.routes[index];
        let mut feedback = "Route changed. Review it and try again.";
        if route_revision(route) == revision {
            let changed = match operation {
                "add" => {
                    let position = at.map(|coordinate| coordinate.floor() as i32);
                    route.add(Waypoint { position, wait: 0 })
                }
                "remove" => route.points.pop().is_some(),
                "append" | "edit" | "wait" | "move" | "delete" => input.is_some_and(|text| {
                    edit_point(route, operation, text, |x, z| {
                        world.surface_height(x, z, heightmap::WORLD_SURFACE)
                    }) == Some(true)
                }),
                "rename" => {
                    let name = route.name.clone();
                    input.is_some_and(|text| routes.rename(owner, &name, text))
                }
                "import" => input.is_some_and(|token| route.import(route.points.len(), token)),
                "transfer" => {
                    let name = route.name.clone();
                    let recipient = input.and_then(|name| route_recipient(world, name));
                    recipient.is_some_and(|recipient| routes.transfer(owner, &name, recipient))
                }
                _ => false,
            };
            feedback = if changed {
                if saved.commit(&world, key, &serde_json::to_vec(&routes).ok()?) != Some(true) {
                    return None;
                }
                match operation {
                    "transfer" => "Route copied.",
                    "import" => "Waypoints imported.",
                    _ => "",
                }
            } else {
                match operation {
                    "import" => "Invalid waypoint segment or route limit reached.",
                    "transfer" => "Could not copy to that player.",
                    "rename" => "Invalid or duplicate route name.",
                    "append" | "edit" | "wait" | "move" | "delete" => {
                        "Invalid waypoint input or unloaded map position."
                    }
                    _ => "",
                }
            };
        }
        show_map(player, world, at, &routes.routes[index], feedback);
        Some(())
    });
}

fn route_recipient(world: World<'_>, name: &str) -> Option<[u8; 16]> {
    let (entities, mobs) = (ENTITIES.get()?, MOBS.get()?);
    entities.players(world).into_iter().find_map(|id| {
        entities.with_entity(world, id, |entity| {
            if entity.as_player()?.name().eq_ignore_ascii_case(name) {
                mobs.uuid(entity)
            } else {
                None
            }
        })?
    })
}

fn owned_leader_group(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    selected: Id,
) -> Option<(Option<Id>, u64)> {
    let (mobs, entities, body) = (MOBS.get()?, ENTITIES.get()?, sender.body()?);
    let id = mobs.by_uuid(world, &selected)?;
    if !entities
        .entities_matching(
            world,
            body.min.map(|v| v - 100.),
            body.max.map(|v| v + 100.),
            -1,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .contains(&id)
    {
        return None;
    }
    entities
        .with_entity(world, id, |mob| {
            let state = ai::state(mob)?;
            if mobs.uuid(mob) != Some(selected)
                || mob.flags() & ENTITY_ALIVE == 0
                || !matches!(state.class, Class::PatrolLeader | Class::Captain)
                || state.owner != Some(owner)
            {
                return None;
            }
            Some((state.group, state.ownership_epoch))
        })
        .flatten()
}

fn nearby_members(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    group: Id,
    leader: Id,
) -> Option<Vec<Member>> {
    let (mobs, entities, body) = (MOBS.get()?, ENTITIES.get()?, sender.body()?);
    let selection = crate::groups::resolve_id(world, owner, group);
    Some(
        entities
            .entities_matching(
                world,
                body.min.map(|v| v - 100.),
                body.max.map(|v| v + 100.),
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |mob| {
                        let uuid = mobs.uuid(mob)?;
                        let state = ai::state(mob)?;
                        (uuid != leader
                            && mob.flags() & ENTITY_ALIVE != 0
                            && member_matches(&selection, owner, uuid, Some(uuid), &state))
                        .then_some(Member::Current {
                            id: uuid,
                            epoch: state.ownership_epoch,
                        })
                    })
                    .flatten()
            })
            .collect(),
    )
}

fn assign(
    world: World<'_>,
    sender: Entity<'_>,
    owner: [u8; 16],
    selected: [u8; 16],
    route: Option<&Route>,
) -> Result<(), &'static str> {
    let (Some(mobs), Some(entities), Some(ai)) = (MOBS.get(), ENTITIES.get(), MOB_AI.get()) else {
        return Err("Recruits unavailable");
    };
    let id = mobs
        .by_uuid(world, &selected)
        .ok_or("Select a loaded patrol leader")?;
    let body = sender.body().ok_or("Player position unavailable")?;
    let min = body.min.map(|v| v - 64.0);
    let max = body.max.map(|v| v + 64.0);
    if !entities
        .entities_matching(
            world,
            min,
            max,
            -1,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .contains(&id)
    {
        return Err("Patrol leader must be within 64 blocks");
    }
    entities
        .with_entity(world, id, |mob| {
            let mut state = ai::state(mob).ok_or("Select a patrol leader")?;
            if mobs.uuid(mob) != Some(selected)
                || !matches!(state.class, Class::PatrolLeader | Class::Captain)
                || state.owner != Some(owner)
                || mob.flags() & ENTITY_ALIVE == 0
                || state.original_villager.is_some()
            {
                return Err("Select your own living patrol leader");
            }
            let at = mob.view().ok_or("Leader position unavailable")?.position;
            state.route = match route {
                Some(route) => {
                    let mut active = ActiveRoute::new(route.points.clone(), at)
                        .ok_or("Route must have valid waypoints")?;
                    active.id = Some(route.id);
                    Some(active)
                }
                None => None,
            };
            state.move_target = None;
            state.clear_formation();
            state.target_order = None;
            state.order = if state.route.is_some() {
                Order::Wander
            } else {
                Order::Hold
            };
            state.anchor = at;
            if !mobs.set_state(mob, &state.encode()) {
                return Err("Could not update leader");
            }
            let _ = ai.set_target(world, mob, None);
            ai.stop(mob);
            Ok(())
        })
        .unwrap_or(Err("Patrol leader is unavailable"))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn map_edits_resolve_loaded_columns_and_preserve_waypoint_order() {
        let mut route = Route {
            owner: [1; 16],
            id: 1,
            name: "Patrol".into(),
            points: Vec::new(),
        };
        let surface = |x, z| ((x, z) == (4, -6)).then_some(72);
        assert_eq!(
            edit_point(&mut route, "append", "4 -6", surface),
            Some(true)
        );
        assert_eq!(edit_point(&mut route, "append", "5 -6", surface), None);
        assert_eq!(
            edit_point(&mut route, "append", "10 64 20 5", surface),
            Some(true)
        );
        assert_eq!(edit_point(&mut route, "wait", "1 15", surface), Some(true));
        assert_eq!(edit_point(&mut route, "wait", "1 50 extra", surface), None);
        assert_eq!(edit_point(&mut route, "move", "1 2", surface), Some(true));
        assert_eq!(
            edit_point(&mut route, "edit", "1 20 65 30 7", surface),
            Some(true)
        );
        assert_eq!(edit_point(&mut route, "delete", "1", surface), Some(true));
        assert_eq!(
            route.points,
            [Waypoint {
                position: [4, 72, -6],
                wait: 15
            }]
        );
    }

    #[test]
    fn companion_protects_leader_after_reload_and_holds_after_release() {
        let owner = [1; 16];
        let leader_id = [2; 16];
        let mut leader = Recruit::new(Class::PatrolLeader, [1.; 3]);
        assert!(leader.hire(owner, [1.; 3]));
        leader.aggression = crate::model::Aggression::Aggressive;
        let mut member = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(member.hire(owner, [0.; 3]));
        member.formation = Some([2., 3.]);
        set_companion_order(&mut member, leader_id, 0, &leader);
        assert_eq!(member.army_leader, Some((leader_id, 0)));
        assert_eq!(member.order, Order::Protect);
        assert_eq!(
            member.target_order,
            Some(crate::orders::TargetOrder::Protect(leader_id))
        );
        assert_eq!(member.aggression, leader.aggression);
        assert!(member.formation.is_none());
        let mut member = Recruit::decode(&member.encode()).unwrap();
        let previous = member.clone();
        set_companion_order(&mut member, leader_id, 0, &leader);
        assert_eq!(member, previous);
        clear_companion_order(&mut member, [8., 64., 9.]);
        assert_eq!(member.order, Order::Hold);
        assert_eq!(member.anchor, [8., 64., 9.]);
        assert!(member.army_leader.is_none());
        assert!(member.target_order.is_none());
        assert_eq!(Recruit::decode(&member.encode()), Some(member));
    }

    #[test]
    fn patrol_line_uses_saved_roster_indices_and_centers_partial_rows() {
        let center = [0.5, 64., 0.5];
        let waypoint = [20, 64, 0];
        assert_eq!(
            patrol_line_slot(center, waypoint, 0, 6),
            Some([0.5, 64., -2.125])
        );
        assert_eq!(
            patrol_line_slot(center, waypoint, 3, 6),
            Some([0.5, 64., 3.125])
        );
        assert_eq!(
            patrol_line_slot(center, waypoint, 4, 6),
            Some([-2.5625, 64., -0.375])
        );
        assert_eq!(
            patrol_line_slot(center, waypoint, 5, 6),
            Some([-2.5625, 64., 1.375])
        );
        assert_eq!(
            patrol_line_slot(center, [0, 64, 20], 4, 6),
            Some([1.375, 64., -2.5625])
        );
        assert_eq!(patrol_line_slot(center, waypoint, 6, 6), None);
        assert_eq!(patrol_line_slot(center, [0, 64, 0], 0, 6), None);
    }

    #[test]
    fn army_roster_survives_unloaded_members_and_reassignment_is_owner_scoped() {
        let mut routes = Routes::default();
        let owner = [1; 16];
        let other = [2; 16];
        let first = [3; 16];
        let second = [4; 16];
        let group = [5; 16];
        let member = Member::Current {
            id: [6; 16],
            epoch: 3,
        };
        let unloaded = Member::Legacy([7; 16]);
        assert!(routes.assign_army(
            owner,
            first,
            2,
            group,
            vec![member, unloaded, member, Member::Legacy(first)]
        ));
        assert!(routes.assign_army(other, first, 0, group, vec![member]));
        let mut restored: Routes =
            serde_json::from_slice(&serde_json::to_vec(&routes).unwrap()).unwrap();
        assert_eq!(
            restored.army(owner, first).unwrap().members,
            vec![member, unloaded]
        );
        assert_eq!(restored.army(owner, first).unwrap().leader_epoch, 2);
        assert!(restored.assign_army(owner, second, 1, group, vec![member]));
        assert_eq!(restored.army(owner, first).unwrap().members, vec![unloaded]);
        assert_eq!(restored.army(other, first).unwrap().members, vec![member]);
        restored.clear_army(owner, second);
        assert!(restored.army(owner, second).is_none());
        assert!(restored.army(other, first).is_some());
        assert!(!restored.assign_army(owner, first, 2, owner, vec![member]));
    }

    #[test]
    fn stale_runtime_identity_and_foreign_recruits_cannot_receive_army_orders() {
        let owner = [1; 16];
        let other = [2; 16];
        let member = [3; 16];
        let selection = crate::groups::Selection::banner(owner, 14);
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(state.hire(owner, [0.; 3]));
        assert!(selection.assign(&mut state, owner));
        let saved_identity = Member::Legacy(member);
        assert_eq!(state.ownership_epoch, saved_identity.epoch());
        assert!(member_matches(
            &selection,
            owner,
            member,
            Some(member),
            &state
        ));
        assert!(!member_matches(
            &selection,
            owner,
            member,
            Some([4; 16]),
            &state
        ));
        assert!(!member_matches(&selection, owner, member, None, &state));
        assert!(state.transfer(owner, other));
        assert!(!member_matches(
            &selection,
            owner,
            member,
            Some(member),
            &state
        ));
        assert!(state.transfer(other, owner));
        assert!(selection.assign(&mut state, owner));
        assert!(member_matches(
            &selection,
            owner,
            member,
            Some(member),
            &state
        ));
        let restored = Recruit::decode(&state.encode()).unwrap();
        assert_eq!(restored.ownership_epoch, 2);
        assert_ne!(restored.ownership_epoch, saved_identity.epoch());
        assert!(state.release(None));
        assert!(state.hire(owner, [0.; 3]));
        assert_eq!(state.ownership_epoch, 3);
    }

    #[test]
    fn route_identity_survives_rename_reload_and_is_not_reused_on_delete() {
        let owner = [1; 16];
        let other = [2; 16];
        let mut routes: Routes = serde_json::from_str(
            r#"{"routes":[{"owner":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"name":"old","points":[]}]}"#,
        )
        .unwrap();
        let id = routes.ensure_id(owner, "old").unwrap();
        assert!(routes.rename(owner, "old", "new"));
        assert_eq!(routes.ensure_id(owner, "new"), Some(id));
        assert!(routes.ensure_id(other, "new").is_none());
        assert!(routes.transfer(owner, "new", other));
        assert_ne!(routes.ensure_id(other, "new"), Some(id));
        let mut active = ActiveRoute::new(
            vec![Waypoint {
                position: [0, 64, 0],
                wait: 3,
            }],
            [0.; 3],
        )
        .unwrap();
        active.id = Some(id);
        active.resupplying = true;
        active.resupply_seconds = 50;
        let mut bytes = Vec::new();
        active.encode(&mut bytes);
        assert_eq!(ActiveRoute::decode(&bytes), Some(active));
        let mut restored: Routes =
            serde_json::from_slice(&serde_json::to_vec(&routes).unwrap()).unwrap();
        assert!(restored.delete(owner, "new"));
        assert!(restored.create(owner, "new"));
        assert_ne!(restored.ensure_id(owner, "new"), Some(id));
    }

    #[test]
    fn route_transfer_and_paged_import_preserve_waypoints_without_overwrite() {
        let mut routes = Routes::default();
        let owner = [1; 16];
        let other = [2; 16];
        assert!(routes.create(owner, "north"));
        let route = routes.get_mut(owner, "north").unwrap();
        assert!(route.import(0, "1,64,-2,3;2,65,9,0;7,63,8,20"));
        assert!(!route.import(0, "1,64,-2,3"));
        assert!(!route.import(3, "1,64,-2,3;bad"));
        assert!(route.import(3, "-4,60,8,65535"));
        let first = route.export(0).unwrap();
        let last = route.export(3).unwrap();
        assert!(routes.transfer(owner, "north", other));
        assert!(!routes.transfer(owner, "north", other));
        assert!(routes.create(other, "copy"));
        let copy = routes.get_mut(other, "copy").unwrap();
        assert!(copy.import(0, &first));
        assert!(copy.import(3, &last));
        assert_eq!(
            routes.get(owner, "north").unwrap().points,
            routes.get(other, "copy").unwrap().points
        );
        assert_eq!(
            routes.get(owner, "north").unwrap().points,
            routes.get(other, "north").unwrap().points
        );
    }

    #[test]
    fn owner_scoped_route_edits_roundtrip_with_order_and_waits() {
        let mut routes = Routes::default();
        let owner = [1; 16];
        let other = [2; 16];
        assert!(routes.create(owner, "north"));
        assert!(routes.create(other, "north"));
        assert!(!routes.create(owner, "north"));
        assert!(!routes.rename(owner, "north", ""));
        let route = routes.get_mut(owner, "north").unwrap();
        let point = Waypoint {
            position: [1, 64, 2],
            wait: 4,
        };
        for _ in 0..MAX_POINTS {
            assert!(route.add(point.clone()));
        }
        assert!(!route.add(point.clone()));
        assert!(route.edit(
            1,
            Waypoint {
                position: [3, 65, 4],
                wait: 9
            }
        ));
        assert!(route.remove(0));
        assert!(!route.remove(MAX_POINTS));
        assert!(routes.rename(owner, "north", "east"));
        let restored: Routes =
            serde_json::from_slice(&serde_json::to_vec(&routes).unwrap()).unwrap();
        assert_eq!(restored.get(owner, "east").unwrap().points[0].wait, 9);
        assert!(restored.get(other, "north").unwrap().points.is_empty());
        assert!(routes.delete(owner, "east"));
        assert!(routes.get(other, "north").is_some());
    }

    #[test]
    fn active_route_starts_nearest_waits_and_cycles_across_reload() {
        let points = vec![
            Waypoint {
                position: [0, 64, 0],
                wait: 0,
            },
            Waypoint {
                position: [20, 64, 0],
                wait: 2,
            },
        ];
        let mut leader = Recruit::new(Class::PatrolLeader, [19., 64., 0.]);
        assert!(leader.hire([1; 16], [19., 64., 0.]));
        leader.order = Order::Wander;
        leader.route = ActiveRoute::new(points, leader.anchor);
        let route = leader.route.as_mut().unwrap();
        assert_eq!(route.index, 1);
        route.arrive();
        assert_eq!(route.remaining, 2);
        let mut leader = Recruit::decode(&leader.encode()).unwrap();
        let route = leader.route.as_mut().unwrap();
        route.arrive();
        assert_eq!(route.remaining, 1);
        route.arrive();
        assert_eq!(route.index, 0);
        route.arrive();
        assert_eq!(route.index, 1);
        leader.cycle_order([19., 64., 0.]);
        assert!(leader.route.is_none());
    }

    #[test]
    fn retreat_reverses_route_and_survives_state_reload() {
        let points = vec![
            Waypoint {
                position: [0, 64, 0],
                wait: 5,
            },
            Waypoint {
                position: [10, 64, 0],
                wait: 2,
            },
            Waypoint {
                position: [20, 64, 0],
                wait: 0,
            },
        ];
        let mut route = ActiveRoute::new(points, [20., 64., 0.]).unwrap();
        route.retreating = true;
        route.arrive();
        let mut raw = Vec::new();
        route.encode(&mut raw);
        let mut route = ActiveRoute::decode(&raw).unwrap();
        assert!(route.retreating());
        assert_eq!(route.index, 1);
        route.arrive();
        route.arrive();
        assert_eq!(route.index, 0);
        assert_eq!(route.remaining, 0);
    }

    #[test]
    fn resupply_phase_and_cooldown_survive_route_reload() {
        let mut route = ActiveRoute::new(
            vec![Waypoint {
                position: [0, 64, 0],
                wait: 0,
            }],
            [0., 64., 0.],
        )
        .unwrap();
        let mut legacy = Vec::new();
        route.encode(&mut legacy);
        assert_eq!(ActiveRoute::decode(&legacy), Some(route.clone()));
        for (seconds, resupplying) in [(50, true), (0, true), (600, false)] {
            route.resupply_seconds = seconds;
            route.resupplying = resupplying;
            let mut raw = Vec::new();
            route.encode(&mut raw);
            assert_eq!(ActiveRoute::decode(&raw), Some(route.clone()));
        }
        legacy.extend_from_slice(&[51, 0, 1]);
        assert!(ActiveRoute::decode(&legacy).is_none());
    }
}
