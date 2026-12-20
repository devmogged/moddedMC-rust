//! Named owner groups and merge redirects for stock-client commands.
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Pos, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, MOBS, ai,
    model::{Aggression, Order, Recruit},
    units,
};

type Id = [u8; 16];
const FIRST: u64 = 1220;
const MAX_GROUPS: usize = 64;
const MAX_ALIASES: usize = 1024;
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static EDIT: Mutex<()> = Mutex::new(());
static ROSTER: Mutex<Option<BTreeMap<String, Member>>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) id: Id,
    aliases: Vec<Id>,
    pub(crate) color: Option<u8>,
}

impl Selection {
    pub(crate) fn banner(owner: Id, color: u8) -> Self {
        Self {
            id: units::set_group(owner, color),
            aliases: Vec::new(),
            color: Some(color),
        }
    }

    fn named(group: &Group) -> Self {
        Self {
            id: group.id,
            aliases: group.aliases.clone(),
            color: None,
        }
    }

    pub(crate) fn contains(&self, id: Id) -> bool {
        self.id == id || self.aliases.contains(&id)
    }

    pub(crate) fn matches(&self, state: &Recruit, owner: Id) -> bool {
        state.owner == Some(owner) && state.group.is_some_and(|id| self.contains(id))
    }

    pub(crate) fn assign(&self, state: &mut Recruit, owner: Id) -> bool {
        if state.owner != Some(owner) {
            return false;
        }
        state.group = Some(self.id);
        state.color = self.color.unwrap_or(0);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Group {
    owner: Id,
    id: Id,
    name: String,
    aliases: Vec<Id>,
    #[serde(default)]
    icon: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct Groups {
    next: u64,
    groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    centers: Vec<FormationCenter>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    members: BTreeMap<String, Member>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Member {
    owner: Id,
    epoch: u64,
    dimension: String,
    group: Id,
    // The chunk can still contain this group after a split or a merge.
    previous_group: Option<Id>,
    orders: [Option<ArmyOrder>; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dismiss_keep_team: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    formation_index: Option<u16>,
    #[serde(default, skip_serializing_if = "is_false")]
    ignores_orders: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Member {
    fn from_state(world: World<'_>, state: &Recruit) -> Option<Self> {
        Some(Self {
            owner: state.owner?,
            epoch: state.ownership_epoch,
            dimension: world.dimension_id()?.to_owned(),
            group: state.group?,
            previous_group: None,
            orders: [None; 3],
            dismiss_keep_team: None,
            formation_index: state.formation_index,
            ignores_orders: !state.listens_to_owner(),
        })
    }

    fn matches(&self, state: &Self) -> bool {
        self.owner == state.owner
            && self.epoch == state.epoch
            && (self.group == state.group || self.previous_group == Some(state.group))
    }

    fn queue(&mut self, order: ArmyOrder) {
        if let ArmyOrder::Disband { keep_team } = order {
            self.dismiss_keep_team = Some(keep_team);
            return;
        }
        let mut pending = self
            .orders
            .into_iter()
            .flatten()
            .filter(|previous| previous.slot() != order.slot())
            .chain(std::iter::once(order));
        self.orders = std::array::from_fn(|_| pending.next());
    }

    fn move_to(&mut self, group: Id) {
        if self.group != group {
            self.previous_group = self.previous_group.or(Some(self.group));
            self.group = group;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum ArmyOrder {
    Movement {
        kind: u8,
        center: [f64; 3],
    },
    Aggression(u8),
    Advance {
        distance: f64,
        yaw: f32,
        pitch: f32,
    },
    Move([i32; 3]),
    Face(f32),
    Shield(bool),
    Ungroup,
    Disband {
        keep_team: bool,
    },
    Protect(Id),
    StrategicFire(Option<[i32; 3]>),
    Dismount,
    Remount,
    Resupply {
        commander: Id,
        commander_epoch: u64,
        position: [i32; 3],
        entity: Option<Id>,
    },
    Formation {
        anchor: [f64; 3],
        follow: bool,
        index: Option<u16>,
        face: Option<f32>,
        #[serde(default)]
        hold: bool,
    },
}

impl ArmyOrder {
    // MessageDisbandGroup and MessageApplyNoGroup edit the roster, not
    // the army's current movement or combat order. A leader resupply is
    // also an existing assignment, not a new player broadcast.
    fn accepts(self, listening: bool) -> bool {
        listening
            || matches!(
                self,
                Self::Disband { .. } | Self::Ungroup | Self::Resupply { .. }
            )
    }

    fn slot(self) -> usize {
        match self {
            Self::Aggression(_) => 1,
            Self::Shield(_) => 2,
            _ => 0,
        }
    }

    pub(crate) fn new(
        order: Option<Order>,
        aggression: Option<Aggression>,
        advance: Option<f64>,
        target: Option<[i32; 3]>,
        requested: &str,
        center: [f64; 3],
        [yaw, pitch]: [f32; 2],
    ) -> Option<Self> {
        match requested {
            "ungroup" => Some(Self::Ungroup),
            "disband" | "disband-keep-team" => Some(Self::Disband {
                keep_team: requested == "disband-keep-team",
            }),
            "face" if yaw.is_finite() => Some(Self::Face(yaw)),
            "shields-up" | "shields-down" => Some(Self::Shield(requested == "shields-up")),
            _ => {
                if let Some(order) = order {
                    return Some(Self::Movement {
                        kind: order.encode(),
                        center,
                    });
                }
                if let Some(aggression) = aggression {
                    return Some(Self::Aggression(aggression.encode()));
                }
                if let Some(distance) = advance {
                    return Some(Self::Advance {
                        distance,
                        yaw,
                        pitch,
                    });
                }
                target.map(Self::Move)
            }
        }
    }

    pub(crate) fn apply(self, world: World<'_>, mob: Entity<'_>, state: &mut Recruit) -> bool {
        let Some(clear_target) = self.update(world, mob, state) else {
            return false;
        };
        if !units::write_state(mob, state) {
            return false;
        }
        self.finish(world, mob, state, clear_target);
        true
    }

    fn update(self, world: World<'_>, mob: Entity<'_>, state: &mut Recruit) -> Option<bool> {
        if !self.accepts(state.listening)
            || crate::special::delivering(state)
            || (state.army_leader.is_some()
                && !matches!(self, Self::Ungroup | Self::Resupply { .. }))
        {
            return None;
        }
        match self {
            Self::Movement { kind, center } => {
                units::apply_movement(state, Order::decode(kind)?, mob.view()?.position, center);
            }
            Self::Aggression(kind) => return Some(state.set_aggression(Aggression::decode(kind)?)),
            Self::Move(target) => state.move_to(target),
            Self::Protect(target) => {
                if MOBS.get()?.uuid(mob) == Some(target) {
                    return None;
                }
                crate::orders::apply(
                    state,
                    crate::orders::TargetOrder::Protect(target),
                    mob.view()?.position,
                );
            }
            Self::StrategicFire(Some(target)) => {
                if !(crate::orders::can_fire(state)
                    || crate::captain::mounted(world, mob, state)
                    || crate::siege::mounted(world, mob, state))
                {
                    return None;
                }
                crate::orders::apply(
                    state,
                    crate::orders::TargetOrder::Fire(target),
                    mob.view()?.position,
                );
                return Some(false);
            }
            Self::StrategicFire(None) => {
                if !matches!(
                    state.target_order,
                    Some(crate::orders::TargetOrder::Fire(_))
                ) {
                    return None;
                }
                state.target_order = None;
                return Some(false);
            }
            Self::Dismount => {
                if mob.vehicle().is_none() {
                    state.remembered_mount = None;
                }
                if matches!(
                    state.target_order,
                    Some(crate::orders::TargetOrder::Mount(..))
                ) {
                    state.target_order = None;
                }
                return Some(false);
            }
            Self::Remount => {
                if mob.vehicle().is_some() {
                    return None;
                }
                let target = crate::orders::remembered_mount(state)?;
                // The mount itself may load after the recruit. The mount goal
                // validates its class, ownership and distance when it appears.
                crate::orders::apply(
                    state,
                    crate::orders::TargetOrder::Mount(target, 10),
                    mob.view()?.position,
                );
            }
            Self::Resupply {
                commander,
                commander_epoch,
                position: [x, y, z],
                entity,
            } => {
                if !crate::routes::resupply_order_valid(
                    world,
                    mob,
                    state,
                    commander,
                    commander_epoch,
                ) {
                    return None;
                }
                crate::routes::force_supply_visit(
                    state,
                    crate::upkeep::Upkeep {
                        position: Pos { x, y, z },
                        dimension: world.dimension_id()?.to_owned(),
                        cooldown: 0,
                        forced: true,
                        food_collected: 0,
                        entity,
                    },
                );
            }
            Self::Formation {
                anchor,
                follow,
                index,
                hold,
                ..
            } => {
                units::set_formation_post(state, anchor, follow, index, hold);
            }
            Self::Disband { .. } => return None,
            Self::Ungroup => {
                state.group = None;
                state.color = 0;
                return Some(false);
            }
            Self::Shield(raised) => {
                state.force_shield = raised;
                return Some(false);
            }
            Self::Face(_) => {
                units::set_hold_post(state, mob.view()?.position);
                return Some(false);
            }
            Self::Advance {
                distance,
                yaw,
                pitch,
            } => {
                let content = moddedmc_api::content::require().ok()?;
                let air = [
                    content.state("minecraft:air")?,
                    content.state("minecraft:cave_air")?,
                    content.state("minecraft:void_air")?,
                ];
                let anchor = units::advance_post(
                    mob.view()?.position,
                    yaw,
                    pitch,
                    distance / 10. * units::advance_distance(world, mob, state),
                    |pos| {
                        let mut state = [0];
                        world.read(&[pos], &mut state) && air.contains(&state[0])
                    },
                    |pos: Pos| {
                        world
                            .collision_shape(pos)
                            .is_some_and(|shape| shape.is_empty())
                    },
                    |x, z| world.surface_height(x, z, moddedmc_api::abi::heightmap::WORLD_SURFACE),
                )?;
                units::set_hold_post(state, anchor);
            }
        }
        Some(true)
    }

    fn finish(self, world: World<'_>, mob: Entity<'_>, state: &Recruit, clear_target: bool) {
        if let Self::Face(yaw) = self {
            ai::request_face(world, mob, state, yaw);
        }
        if let Self::Formation {
            face: Some(yaw), ..
        } = self
        {
            ai::request_face(world, mob, state, yaw);
        }
        if matches!(self, Self::Remount) {
            ai::cancel_dismount(mob.id());
        }
        if matches!(
            self,
            Self::Protect(_) | Self::StrategicFire(_) | Self::Dismount
        ) && let Some(ai) = crate::MOB_AI.get()
        {
            ai.stop(mob);
        }
        if matches!(self, Self::Dismount) && mob.vehicle().is_some() && mob.stop_riding() {
            ai::begin_dismount(mob.id(), state);
        }
        if clear_target {
            units::clear_movement_target(world, mob);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FormationCenter {
    owner: Id,
    dimension: String,
    position: [f64; 3],
}

fn banner(name: &str) -> Option<u8> {
    units::banner_color(&format!("minecraft:{name}_banner"))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 48
        && !name.chars().any(char::is_control)
        && banner(name).is_none()
}

impl Groups {
    fn get(&self, owner: Id, name: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.owner == owner && g.name == name)
    }

    fn index(&self, owner: Id, name: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.owner == owner && g.name == name)
    }

    fn create(&mut self, owner: Id, name: &str) -> Option<Selection> {
        if !valid_name(name)
            || self.get(owner, name).is_some()
            || self.groups.iter().filter(|g| g.owner == owner).count() >= MAX_GROUPS
        {
            return None;
        }
        // Keep the stable ID distinct from this owner's banner and default groups.
        let id = loop {
            self.next = self.next.checked_add(1)?;
            let mut id = owner;
            for (byte, counter) in id.iter_mut().zip(self.next.to_le_bytes()) {
                *byte ^= counter;
            }
            id[14] ^= 0x5C;
            if !self
                .groups
                .iter()
                .any(|g| g.id == id || g.aliases.contains(&id))
            {
                break id;
            }
        };
        let group = Group {
            owner,
            id,
            name: name.to_owned(),
            aliases: Vec::new(),
            icon: 0,
        };
        let selection = Selection::named(&group);
        self.groups.push(group);
        Some(selection)
    }

    fn rename(&mut self, owner: Id, name: &str, new: &str) -> bool {
        if !valid_name(new) || self.get(owner, new).is_some() {
            return false;
        }
        let Some(index) = self.index(owner, name) else {
            return false;
        };
        self.groups[index].name = new.to_owned();
        true
    }

    fn merge(&mut self, owner: Id, source: &str, destination: &str) -> Option<Selection> {
        let from = self.index(owner, source)?;
        let to = self.index(owner, destination)?;
        if from == to
            || self.groups[from].aliases.len() + self.groups[to].aliases.len() >= MAX_ALIASES
        {
            return None;
        }
        let old = self.groups.remove(from);
        let target = &mut self.groups[if from < to { to - 1 } else { to }];
        target.aliases.push(old.id);
        target.aliases.extend(old.aliases);
        Some(Selection::named(target))
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    Ok(())
}

fn load(world: World<'_>) -> Option<Groups> {
    let (saved, key) = (SAVED.get()?, KEY.get()?);
    match saved.read(&world, *key) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Groups::default()),
    }
}

fn save(world: World<'_>, groups: &Groups) -> bool {
    let (Some(saved), Some(key), Ok(bytes)) = (SAVED.get(), KEY.get(), serde_json::to_vec(groups))
    else {
        return false;
    };
    if saved.commit(&world, *key, &bytes) != Some(true) {
        return false;
    }
    cache(groups);
    true
}

fn cache(groups: &Groups) {
    *ROSTER.lock().unwrap_or_else(PoisonError::into_inner) = Some(groups.members.clone());
}

fn member_key(mob: Entity<'_>) -> Option<String> {
    MOBS.get()?.uuid(mob).map(crate::unit_counts::id)
}

pub(crate) fn queue_order(
    world: World<'_>,
    owner: Id,
    selection: &Selection,
    order: ArmyOrder,
    nearby: &[Id],
) -> Option<usize> {
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let mut groups = load(world)?;
    let dimension = world.dimension_id()?;
    let nearby: std::collections::BTreeSet<_> =
        nearby.iter().copied().map(crate::unit_counts::id).collect();
    let mut queued = 0;
    for (uuid, member) in &mut groups.members {
        if member.owner == owner
            && order.accepts(!member.ignores_orders)
            && selection.contains(member.group)
            && member.dimension == dimension
        {
            if nearby.contains(uuid) {
                continue;
            }
            member.queue(order);
            queued += 1;
        }
    }
    (queued == 0 || save(world, &groups)).then_some(queued)
}

pub(crate) fn formation_members(
    world: World<'_>,
    owner: Id,
    selection: &Selection,
) -> Option<Vec<(Id, Option<u16>)>> {
    let dimension = world.dimension_id()?;
    let mobs = MOBS.get()?;
    Some(
        load(world)?
            .members
            .into_iter()
            .filter(|(_, member)| {
                member.owner == owner
                    && member.dimension == dimension
                    && !member.ignores_orders
                    && selection.contains(member.group)
                    && member.dismiss_keep_team.is_none()
            })
            .filter_map(|(key, member)| {
                let uuid = crate::unit_counts::parse_id(&key)?;
                if mobs.by_uuid(world, &uuid).is_some() {
                    return None;
                }
                let index = member
                    .orders
                    .iter()
                    .flatten()
                    .find_map(|order| match order {
                        ArmyOrder::Formation { index, .. } => *index,
                        _ => None,
                    });
                Some((uuid, index.or(member.formation_index)))
            })
            .collect(),
    )
}

pub(crate) fn queue_formation(
    world: World<'_>,
    owner: Id,
    selection: &Selection,
    orders: &[(Id, ArmyOrder)],
) -> Option<usize> {
    if orders.is_empty() {
        return Some(0);
    }
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let mut groups = load(world)?;
    let dimension = world.dimension_id()?;
    let mut queued = 0;
    for (uuid, order) in orders {
        if let Some(member) = groups.members.get_mut(&crate::unit_counts::id(*uuid))
            && member.owner == owner
            && member.dimension == dimension
            && !member.ignores_orders
            && selection.contains(member.group)
            && member.dismiss_keep_team.is_none()
        {
            member.queue(*order);
            queued += 1;
        }
    }
    (queued == 0 || save(world, &groups)).then_some(queued)
}

pub(crate) fn queue_resupply(
    world: World<'_>,
    owner: Id,
    selection: &Selection,
    members: &[(Id, u64)],
    order: ArmyOrder,
) -> Option<()> {
    if members.is_empty() {
        return Some(());
    }
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let mut groups = load(world)?;
    let dimension = world.dimension_id()?;
    let mut changed = false;
    for (uuid, epoch) in members {
        if let Some(member) = groups.members.get_mut(&crate::unit_counts::id(*uuid))
            && member.owner == owner
            && member.epoch == *epoch
            && member.dimension == dimension
            && selection.contains(member.group)
            && member.dismiss_keep_team.is_none()
        {
            member.queue(order);
            changed = true;
        }
    }
    (!changed || save(world, &groups)).then_some(())
}

pub(crate) fn needs_reconcile(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(key) = member_key(mob) else {
        return false;
    };
    let roster = ROSTER.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(roster) = roster.as_ref() else {
        return state.owner.is_some() && state.group.is_some();
    };
    match (roster.get(&key), state.owner.zip(state.group)) {
        (Some(member), Some((owner, group))) => {
            member.owner != owner
                || member.group != group
                || member.epoch != state.ownership_epoch
                || member.formation_index != state.formation_index
                || member.ignores_orders == state.listens_to_owner()
                || world.dimension_id() != Some(member.dimension.as_str())
                || member.dismiss_keep_team.is_some()
                || member.orders.iter().any(Option::is_some)
        }
        (None, None) => false,
        _ => true,
    }
}

pub(crate) fn observe(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    let Some(key) = member_key(mob) else { return };
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut groups) = load(world) else {
        return;
    };
    if record(&mut groups, key, Member::from_state(world, state)) && !save(world, &groups) {
        moddedmc_api::error("recruits: failed to save group membership");
    }
}

pub(crate) fn forget(world: World<'_>, mob: Entity<'_>) {
    let Some(key) = member_key(mob) else { return };
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mut groups) = load(world)
        && record(&mut groups, key, None)
        && !save(world, &groups)
    {
        moddedmc_api::error("recruits: failed to remove group membership");
    }
}

fn record(groups: &mut Groups, key: String, member: Option<Member>) -> bool {
    if groups.members.get(&key) == member.as_ref() {
        return false;
    }
    if let Some(member) = member {
        groups.members.insert(key, member);
    } else {
        groups.members.remove(&key);
    }
    true
}

pub(crate) fn reconcile(world: World<'_>, mob: Entity<'_>) {
    let Some(mut state) = ai::state(mob) else {
        return;
    };
    if mob.flags() & ENTITY_ALIVE == 0 || !needs_reconcile(world, mob, &state) {
        return;
    }
    let (Some(mobs), Some(saved), Some(key), Some(uuid)) =
        (MOBS.get(), SAVED.get(), KEY.get(), member_key(mob))
    else {
        return;
    };
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let before = saved.read(&world, *key);
    let Some(mut groups) = before.as_ref().map_or_else(
        || Some(Groups::default()),
        |bytes| serde_json::from_slice::<Groups>(bytes).ok(),
    ) else {
        return;
    };
    let current = Member::from_state(world, &state);
    let pending = groups
        .members
        .get(&uuid)
        .zip(current.as_ref())
        .filter(|(record, current)| record.matches(current))
        .map(|(record, _)| record.clone());
    let Some(pending) = pending else {
        if !record(&mut groups, uuid, current) {
            cache(&groups);
        } else {
            let _ = save(world, &groups);
        }
        return;
    };
    if let Some(keep_team) = pending.dismiss_keep_team
        && current
            .as_ref()
            .is_some_and(|member| member.dimension == pending.dimension)
    {
        if crate::special::delivering(&state) {
            return;
        }
        let faction = if keep_team {
            let Some(factions) = crate::factions::load(world) else {
                return;
            };
            factions.team_of(pending.owner).map(str::to_owned)
        } else {
            None
        };
        if units::disband_with_faction(world, mob, &state, faction) {
            record(&mut groups, uuid, None);
            let _ = save(world, &groups);
        }
        return;
    }
    let Some(expected) = mobs.state(mob) else {
        return;
    };
    if pending.group != state.group.unwrap_or_default() {
        state.group = Some(pending.group);
        state.color = 0;
    }
    let mut effects = Vec::new();
    if current
        .as_ref()
        .is_some_and(|member| member.dimension == pending.dimension)
    {
        for order in pending.orders.into_iter().flatten() {
            if let Some(clear_target) = order.update(world, mob, &mut state) {
                effects.push((order, clear_target));
            }
        }
    }
    if !record(&mut groups, uuid, Member::from_state(world, &state)) {
        cache(&groups);
        return;
    }
    if commit_state(world, mob, &groups, &state, &expected, before.as_deref()) {
        for (order, clear_target) in effects {
            order.finish(world, mob, &state, clear_target);
        }
    }
}

pub(crate) fn formation_center(world: World<'_>, owner: Id) -> Option<[f64; 3]> {
    let dimension = world.dimension_id()?;
    load(world)?
        .centers
        .into_iter()
        .find(|center| center.owner == owner && center.dimension == dimension)
        .map(|center| center.position)
}

pub(crate) fn save_formation_center(world: World<'_>, owner: Id, position: [f64; 3]) -> bool {
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(dimension), Some(mut groups)) = (world.dimension_id(), load(world)) else {
        return false;
    };
    if let Some(center) = groups
        .centers
        .iter_mut()
        .find(|center| center.owner == owner && center.dimension == dimension)
    {
        if center.position == position {
            return true;
        }
        center.position = position;
    } else {
        groups.centers.push(FormationCenter {
            owner,
            dimension: dimension.to_owned(),
            position,
        });
    }
    save(world, &groups)
}

pub(crate) fn resolve(world: World<'_>, owner: Id, name: &str) -> Option<Selection> {
    if let Some(color) = banner(name) {
        return Some(Selection::banner(owner, color));
    }
    Some(Selection::named(load(world)?.get(owner, name)?))
}

pub(crate) fn resolve_id(world: World<'_>, owner: Id, id: Id) -> Selection {
    load(world)
        .and_then(|groups| {
            groups
                .groups
                .iter()
                .find(|g| g.owner == owner && (g.id == id || g.aliases.contains(&id)))
                .map(Selection::named)
        })
        .unwrap_or(Selection {
            id,
            aliases: Vec::new(),
            color: None,
        })
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    nodes: &mut Vec<Node<'static>>,
) -> Result<(), RegistrationError> {
    let saved = SAVED.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saved.register(reg, "named_groups")?);
    let root = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "groups",
        argument: Argument::Literal,
        tag: None,
    });
    for (index, (name, args)) in [
        ("list", &[][..]),
        ("create", &["name"][..]),
        ("rename", &["name", "new_name"][..]),
        ("split", &["name", "new_name"][..]),
        ("merge", &["name", "new_name"][..]),
        ("assign", &["name", "recruit"][..]),
        ("screen", &[][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = FIRST + index as u64;
        let mut parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name,
            argument: Argument::Literal,
            tag: args.is_empty().then_some(tag),
        });
        for (i, &name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: if name == "recruit" {
                    Argument::Entity
                } else {
                    Argument::String
                },
                tag: (i + 1 == args.len()).then_some(tag),
            });
            parent = next;
        }
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (FIRST..FIRST + 7).contains(&tag)
}

fn members(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    selection: &Selection,
) -> Option<Vec<(Id, i32)>> {
    let (mobs, entities, body) = (MOBS.get()?, ENTITIES.get()?, sender.body()?);
    let mut members = Vec::new();
    for id in entities.entities_matching(
        world,
        body.min.map(|v| v - 100.),
        body.max.map(|v| v + 100.),
        -1,
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        if let Some(uuid) = entities
            .with_entity(world, id, |mob| {
                let state = ai::state(mob)?;
                if mob.flags() & ENTITY_ALIVE == 0 || !selection.matches(&state, owner) {
                    return None;
                }
                mobs.uuid(mob)
            })
            .flatten()
        {
            members.push((uuid, id));
        }
    }
    members.sort_unstable();
    Some(members)
}

fn entities_member(world: World<'_>, id: i32) -> Option<Member> {
    ENTITIES
        .get()?
        .with_entity(world, id, |mob| Member::from_state(world, &ai::state(mob)?))?
}

fn assign_one(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    selected: Id,
    group: &Selection,
) -> bool {
    let (Some(mobs), Some(entities), Some(body)) = (MOBS.get(), ENTITIES.get(), sender.body())
    else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &selected) else {
        return false;
    };
    if !entities
        .entities_matching(
            world,
            body.min.map(|v| v - 100.),
            body.max.map(|v| v + 100.),
            -1,
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        )
        .contains(&id)
    {
        return false;
    }
    entities
        .with_entity(world, id, |mob| {
            let Some(mut state) = ai::state(mob) else {
                return false;
            };
            mobs.uuid(mob) == Some(selected)
                && mob.flags() & ENTITY_ALIVE != 0
                && group.assign(&mut state, owner)
                && load(world).is_some_and(|mut groups| {
                    let changed = record(
                        &mut groups,
                        crate::unit_counts::id(selected),
                        Member::from_state(world, &state),
                    );
                    if !changed {
                        return mobs.set_state(mob, &state.encode());
                    }
                    let (Some(expected), Some(saved), Some(key)) =
                        (mobs.state(mob), SAVED.get(), KEY.get())
                    else {
                        return false;
                    };
                    let before = saved.read(&world, *key);
                    commit_state(world, mob, &groups, &state, &expected, before.as_deref())
                })
        })
        .unwrap_or(false)
}

// Keep the group record and entity image in the same transaction. Otherwise
// an unloaded, muted recruit could receive a queued order on its next load.
pub(crate) fn set_listening(
    world: World<'_>,
    mob: Entity<'_>,
    mut state: Recruit,
    listening: bool,
) -> bool {
    if state.listening == listening {
        return true;
    }
    let _edit = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(mobs), Some(saved), Some(key), Some(uuid)) =
        (MOBS.get(), SAVED.get(), KEY.get(), member_key(mob))
    else {
        return false;
    };
    let Some(expected) = mobs.state(mob) else {
        return false;
    };
    if Recruit::decode(&expected).as_ref() != Some(&state) {
        return false;
    }
    state.listening = listening;
    let before = saved.read(&world, *key);
    let Some(mut groups) = before.as_ref().map_or_else(
        || Some(Groups::default()),
        |bytes| serde_json::from_slice::<Groups>(bytes).ok(),
    ) else {
        return false;
    };
    if !record(&mut groups, uuid, Member::from_state(world, &state)) {
        return mobs.set_state(mob, &state.encode());
    }
    commit_state(world, mob, &groups, &state, &expected, before.as_deref())
}

fn commit_state(
    world: World<'_>,
    mob: Entity<'_>,
    groups: &Groups,
    state: &Recruit,
    expected: &[u8],
    before: Option<&[u8]>,
) -> bool {
    let (Some(mobs), Some(saved), Some(key)) = (MOBS.get(), SAVED.get(), KEY.get()) else {
        return false;
    };
    let next = state.encode();
    if expected == next {
        return save(world, groups);
    }
    let empty = br#"{"next":0,"groups":[]}"#;
    let before = match before {
        Some(before) => before,
        None if saved.commit(&world, *key, empty) == Some(true) => empty,
        None => return false,
    };
    if let Ok(after) = serde_json::to_vec(groups)
        && mobs.compare_state_archive(mob, expected, &next, *key, before, &after)
    {
        cache(groups);
        return true;
    }
    false
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs)) = (command.player, MOBS.get()) else {
        return 0;
    };
    let name = commands.string(&command, "name").unwrap_or_default();
    let new = commands.string(&command, "new_name").unwrap_or_default();
    let mut selected = None;
    if tag == FIRST + 5
        && !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
            selected = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let _lock = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let result = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            if tag == FIRST + 5 {
                let Some(group) = resolve(world, owner, &name) else {
                    return Some(Err("Unknown owned group or banner color"));
                };
                return Some(if assign_one(world, sender, owner, selected?, &group) {
                    command.reply("Recruit assigned to group");
                    Ok(())
                } else {
                    Err("Select your own nearby living recruit")
                });
            }
            let Some(mut groups) = load(world) else {
                return Some(Err("Saved groups are unreadable"));
            };
            if tag == FIRST + 6 {
                show_editor(&player, &groups, owner, None, "");
                return Some(Ok(()));
            }
            if tag == FIRST {
                let names: Vec<_> = groups
                    .groups
                    .iter()
                    .filter(|group| group.owner == owner)
                    .map(|group| group.name.as_str())
                    .collect();
                command.reply(&format!("Named groups: {}", names.join(", ")));
                return Some(Ok(()));
            }
            if let Err(error) =
                edit_group(world, sender, owner, &mut groups, tag - FIRST, &name, &new)
            {
                return Some(Err(error));
            }
            if !save(world, &groups) {
                return Some(Err("Could not save groups"));
            }
            // The world maintenance callback updates live and newly loaded
            // members from the same durable roster.
            command.reply("Groups saved");
            Some(Ok(()))
        })
        .flatten();
    match result {
        Some(Ok(())) => 1,
        Some(Err(error)) => {
            command.reply(error);
            0
        }
        None => 0,
    }
}

fn edit_group(
    world: World<'_>,
    sender: Entity<'_>,
    owner: Id,
    groups: &mut Groups,
    operation: u64,
    name: &str,
    new: &str,
) -> Result<(), &'static str> {
    match operation {
        1 => {
            if groups.create(owner, name).is_none() {
                return Err("Invalid or duplicate group name");
            }
        }
        2 => {
            if !groups.rename(owner, name, new) {
                return Err("Unknown group or invalid new name");
            }
        }
        3 | 4 => {
            let Some(source) = groups.get(owner, name).map(Selection::named) else {
                return Err("Unknown owned group");
            };
            let loaded =
                members(world, sender, owner, &source).ok_or("Could not read the nearby roster")?;
            for (uuid, entity) in loaded {
                let key = crate::unit_counts::id(uuid);
                let fresh = entities_member(world, entity);
                let pending = groups
                    .members
                    .get(&key)
                    .zip(fresh.as_ref())
                    .is_some_and(|(saved, current)| saved.matches(current));
                if !pending {
                    record(groups, key, fresh);
                }
            }
            let roster = groups
                .members
                .iter()
                .filter(|(_, member)| member.owner == owner && source.contains(member.group))
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            let split = operation == 3;
            let destination = if split {
                if roster.len() < 2 {
                    return Err("Split requires at least two recorded group members");
                }
                let Some(group) = groups.create(owner, new) else {
                    return Err("Invalid or duplicate new group name");
                };
                group
            } else {
                let Some(group) = groups.merge(owner, name, new) else {
                    return Err("Cannot merge these groups");
                };
                group
            };
            for id in roster.iter().step_by(if split { 2 } else { 1 }) {
                if let Some(member) = groups.members.get_mut(id) {
                    member.move_to(destination.id);
                }
            }
        }
        _ => return Err("Unknown group edit"),
    }
    Ok(())
}

const MENU: &str = "recruits:groups/";
// RecruitsGroup.IMAGES order. The companion can render stock items without
// distributing the upstream texture files.
const ICONS: &[(&str, &str)] = &[
    ("Sword", "minecraft:iron_sword"),
    ("Shield", "minecraft:shield"),
    ("Bow", "minecraft:bow"),
    ("Crossbow", "minecraft:crossbow"),
    ("Arrow", "minecraft:arrow"),
    ("Horse", "minecraft:saddle"),
    ("Mounted archer", "minecraft:golden_horse_armor"),
    ("House", "minecraft:oak_door"),
    ("Tower", "minecraft:stone_brick_wall"),
    ("Fort", "minecraft:stone_bricks"),
    ("Tent", "minecraft:white_wool"),
    ("Ship", "minecraft:oak_boat"),
    ("Cargo ship", "minecraft:oak_chest_boat"),
    ("Catapult", "minecraft:dispenser"),
    ("Axe", "minecraft:iron_axe"),
    ("Hoe", "minecraft:iron_hoe"),
    ("Pickaxe", "minecraft:iron_pickaxe"),
    ("Heavy sword", "minecraft:diamond_sword"),
    ("Spectral arrow", "minecraft:spectral_arrow"),
    ("Tipped arrow", "minecraft:tipped_arrow"),
];

fn show_editor(
    player: &moddedmc_api::Player<'_>,
    groups: &Groups,
    owner: Id,
    selected: Option<Id>,
    feedback: &str,
) {
    let mut rows = Vec::new();
    let mut title = "Recruits groups".to_owned();
    let mut refresh = format!("{MENU}list");
    if let Some(group) = groups
        .groups
        .iter()
        .find(|group| group.owner == owner && Some(group.id) == selected)
    {
        title = group.name.clone();
        let id = crate::unit_counts::id(group.id);
        refresh = format!("{MENU}select/{id}");
        rows.push(("All groups".to_owned(), format!("{MENU}list"), false, None));
        rows.push((
            "Change icon".into(),
            format!("{MENU}icons/{id}"),
            false,
            ICONS.get(group.icon).map(|icon| icon.1),
        ));
        for (label, op) in [
            ("Rename group", "rename"),
            ("Split into new group", "split"),
            ("Merge into named group", "merge"),
        ] {
            rows.push((label.into(), format!("{MENU}{op}/{id}"), true, None));
        }
    } else {
        rows.push((
            "Create named group".into(),
            format!("{MENU}create"),
            true,
            None,
        ));
        for group in groups.groups.iter().filter(|group| group.owner == owner) {
            rows.push((
                group.name.clone(),
                format!("{MENU}select/{}", crate::unit_counts::id(group.id)),
                false,
                ICONS.get(group.icon).map(|icon| icon.1),
            ));
        }
    }
    crate::editor::show(player, &title, feedback, &refresh, rows);
}

pub(crate) fn menu_click(player: &moddedmc_api::Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(MENU) else {
        return;
    };
    let Some(mobs) = MOBS.get() else { return };
    let _lock = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = player.with_entity_context(|world, sender| {
        let owner = mobs.uuid(sender)?;
        let mut groups = load(world)?;
        let (op, args) = action.split_once('/').unwrap_or((action, ""));
        let (id, value) = if op == "create" {
            (None, args)
        } else {
            let (id, input) = args.split_once('/').unwrap_or((args, ""));
            (crate::unit_counts::parse_id(id), input)
        };
        let selected = groups
            .groups
            .iter()
            .find(|group| group.owner == owner && Some(group.id) == id);
        let feedback = match op {
            "list" | "select" => "",
            "icons" => {
                let group = selected?;
                let uuid = crate::unit_counts::id(group.id);
                let refresh = format!("{MENU}select/{uuid}");
                let rows = std::iter::once(("Back".into(), refresh.clone(), false, None)).chain(
                    ICONS.iter().enumerate().map(|(index, (label, icon))| {
                        (
                            String::from(*label),
                            format!("{MENU}icon/{uuid}/{index}"),
                            false,
                            Some(*icon),
                        )
                    }),
                );
                crate::editor::show(player, &format!("{} icon", group.name), "", &refresh, rows);
                return Some(());
            }
            "icon" => {
                let index = value
                    .parse::<usize>()
                    .ok()
                    .filter(|index| *index < ICONS.len())?;
                let group = groups
                    .groups
                    .iter_mut()
                    .find(|group| group.owner == owner && Some(group.id) == id)?;
                group.icon = index;
                if save(world, &groups) {
                    "Group icon saved"
                } else {
                    show_editor(
                        player,
                        &load(world)?,
                        owner,
                        id,
                        "Could not save group icon",
                    );
                    return Some(());
                }
            }
            "create" | "rename" | "split" | "merge" => {
                let result = if op == "create" {
                    edit_group(world, sender, owner, &mut groups, 1, value, "")
                } else if let Some(group) = selected {
                    let name = group.name.clone();
                    let operation = match op {
                        "rename" => 2,
                        "split" => 3,
                        _ => 4,
                    };
                    edit_group(world, sender, owner, &mut groups, operation, &name, value)
                } else {
                    Err("Group is unavailable")
                };
                match result {
                    Ok(()) if save(world, &groups) => "Groups saved",
                    Ok(()) => {
                        show_editor(player, &load(world)?, owner, id, "Could not save groups");
                        return Some(());
                    }
                    Err(error) => error,
                }
            }
            _ => return None,
        };
        show_editor(player, &groups, owner, id, feedback);
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::{ArmyOrder, Groups, Member, Selection};

    #[test]
    fn chained_group_merge_keeps_owner_scoped_aliases_on_reload() {
        let owner = [17; 16];
        let foreign_owner = [29; 16];
        let mut groups = Groups::default();
        let a = groups.create(owner, "scouts").unwrap().id;
        let b = groups.create(owner, "supply").unwrap().id;
        let c = groups.create(owner, "vanguard").unwrap().id;
        let foreign = groups.create(foreign_owner, "scouts").unwrap().id;

        assert_eq!(groups.merge(owner, "scouts", "supply").unwrap().id, b);
        assert_eq!(groups.merge(owner, "supply", "vanguard").unwrap().id, c);

        let bytes = serde_json::to_vec(&groups).unwrap();
        let mut reloaded: Groups = serde_json::from_slice(&bytes).unwrap();
        let selection = Selection::named(reloaded.get(owner, "vanguard").unwrap());
        assert_eq!(selection.id, c);
        assert_eq!(selection.aliases, [b, a]);
        assert!([a, b, c].into_iter().all(|id| selection.contains(id)));
        assert!(!selection.contains(foreign));
        assert!(reloaded.get(owner, "scouts").is_none());
        assert!(reloaded.get(owner, "supply").is_none());
        assert_eq!(reloaded.get(foreign_owner, "scouts").unwrap().id, foreign);

        assert!(reloaded.merge(owner, "vanguard", "vanguard").is_none());
        assert!(reloaded.merge(owner, "scouts", "vanguard").is_none());
        assert!(
            reloaded
                .merge(foreign_owner, "scouts", "vanguard")
                .is_none()
        );
        assert_eq!(serde_json::to_vec(&reloaded).unwrap(), bytes);
    }

    #[test]
    fn delayed_member_orders_reload_without_admitting_stale_ownership() {
        let original = Member {
            owner: [17; 16],
            epoch: 23,
            dimension: "minecraft:overworld".to_owned(),
            group: [1; 16],
            previous_group: None,
            orders: [None; 3],
            dismiss_keep_team: None,
            formation_index: None,
            ignores_orders: false,
        };
        let mut pending = original.clone();
        pending.move_to([2; 16]);
        pending.move_to([3; 16]);
        pending.queue(ArmyOrder::Move([8, 64, -8]));
        pending.queue(ArmyOrder::Aggression(1));
        pending.queue(ArmyOrder::Shield(true));
        pending.queue(ArmyOrder::Move([16, 64, -16]));

        let key = crate::unit_counts::id([97; 16]);
        let mut groups = Groups::default();
        groups.members.insert(key.clone(), pending);
        let bytes = serde_json::to_vec(&groups).unwrap();
        let reloaded: Groups = serde_json::from_slice(&bytes).unwrap();
        let member = reloaded.members.get(&key).unwrap();

        assert_eq!(member.group, [3; 16]);
        assert_eq!(member.previous_group, Some(original.group));
        assert_eq!(
            member.orders,
            [
                Some(ArmyOrder::Aggression(1)),
                Some(ArmyOrder::Shield(true)),
                Some(ArmyOrder::Move([16, 64, -16])),
            ]
        );
        assert!(member.matches(&original));
        let mut candidate = original.clone();
        candidate.group = [3; 16];
        assert!(member.matches(&candidate));
        for group in [[2; 16], [4; 16]] {
            candidate.group = group;
            assert!(!member.matches(&candidate));
        }
        candidate.group = original.group;
        candidate.epoch += 1;
        assert!(!member.matches(&candidate));
        candidate.epoch = original.epoch;
        candidate.owner = [29; 16];
        assert!(!member.matches(&candidate));
    }
}
