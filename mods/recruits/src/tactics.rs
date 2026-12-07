//! Patrol leader contact decisions from Recruits 1.15.2.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    abi::{ENTITY_IN_WATER, heightmap},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Class, Recruit},
};

type Id = [u8; 16];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EnemyAction {
    #[default]
    Charge,
    Hold,
    Patrol,
}

impl EnemyAction {
    pub(crate) const ALL: [Self; 3] = [Self::Charge, Self::Hold, Self::Patrol];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Charge => "charge",
            Self::Hold => "hold",
            Self::Patrol => "patrol",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Charge => "Engage on contact",
            Self::Hold => "Hold on contact",
            Self::Patrol => "Keep patrolling",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == value)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Order {
    pub post: Option<[f64; 3]>,
    pub shield: bool,
    pub ignore: bool,
    pub patrol: bool,
    pub target: Option<(i32, Id)>,
}

struct Contact {
    owner: Id,
    epoch: u64,
    until: u64,
    leader: Order,
    units: HashMap<Id, (u64, Order)>,
}

static CONTACTS: LazyLock<Mutex<HashMap<(usize, Id), Contact>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn clear(world: World<'_>, leader: Id) {
    if let Ok(mut contacts) = CONTACTS.lock() {
        contacts.remove(&(world.id(), leader));
    }
}

pub(crate) fn leader_order(world: World<'_>, leader: Entity<'_>, state: &Recruit) -> Option<Order> {
    let contacts = CONTACTS.lock().ok()?;
    let contact = contacts.get(&(world.id(), MOBS.get()?.uuid(leader)?))?;
    (state.owner == Some(contact.owner)
        && state.ownership_epoch == contact.epoch
        && tick_count() < contact.until)
        .then_some(contact.leader)
}

pub(crate) fn member_order(world: World<'_>, uuid: Id, state: &Recruit) -> Option<Order> {
    let (leader, epoch) = state.army_leader?;
    let contacts = CONTACTS.lock().ok()?;
    let contact = contacts.get(&(world.id(), leader))?;
    if state.owner != Some(contact.owner) || epoch != contact.epoch || tick_count() >= contact.until
    {
        return None;
    }
    let &(member_epoch, order) = contact.units.get(&uuid)?;
    (member_epoch == state.ownership_epoch).then_some(order)
}

pub(crate) fn ignoring(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    if state.army_leader.is_some() {
        let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
            return false;
        };
        return member_order(world, uuid, state).is_some_and(|order| order.ignore);
    }
    state.route.is_some() && leader_order(world, mob, state).is_some_and(|order| order.ignore)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Infantry,
    Shield,
    Ranged,
    Cavalry,
}

struct Unit {
    id: i32,
    uuid: Id,
    epoch: u64,
    position: [f64; 3],
    hp: f32,
    morale: u8,
    role: Role,
}

fn snapshot(world: World<'_>, mob: Entity<'_>) -> Option<Unit> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let state = ai::state(mob);
    let is = |slot: usize, item: &str| {
        let stack = match &state {
            Some(state) => state.equipment.get(slot)?.clone(),
            None => moddedmc_api::equipment::require()
                .ok()?
                .living_held_stack(mob, slot == 0),
        }?;
        Some(crate::model::item_id(&stack)?.as_str() == item)
    };
    let ranged = is(0, "minecraft:bow") == Some(true) || is(0, "minecraft:crossbow") == Some(true);
    let mounted = mob.vehicle().is_some_and(|id| {
        entities
            .with_entity(world, id, |mount| {
                matches!(
                    mount.type_id(),
                    "minecraft:horse"
                        | "minecraft:donkey"
                        | "minecraft:mule"
                        | "minecraft:skeleton_horse"
                        | "minecraft:zombie_horse"
                        | "minecraft:camel"
                )
            })
            .unwrap_or(false)
    });
    let role = if ranged {
        Role::Ranged
    } else if mounted {
        Role::Cavalry
    } else if is(1, "minecraft:shield") == Some(true) {
        Role::Shield
    } else {
        Role::Infantry
    };
    Some(Unit {
        id: mob.id(),
        uuid: mobs.uuid(mob)?,
        epoch: state.as_ref().map_or(0, |state| state.ownership_epoch),
        position: mob.view()?.position,
        hp: mobs.health(mob)?.0,
        morale: state.map_or(40, |state| state.morale),
        role,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Maneuver {
    Regroup,
    Advance,
    Charge,
    Attack,
    Retreat,
    Hold,
}

#[derive(Default)]
struct Force {
    count: usize,
    health: f64,
    morale: f64,
    ranged: usize,
    shield: usize,
    cavalry: usize,
}

impl Force {
    fn summarize(units: &[Unit]) -> Self {
        let mut force = Self {
            count: units.len(),
            ..Self::default()
        };
        for unit in units {
            force.health += f64::from(unit.hp);
            force.morale += f64::from(unit.morale);
            force.ranged += usize::from(unit.role == Role::Ranged);
            force.shield += usize::from(unit.role == Role::Shield);
            force.cavalry += usize::from(unit.role == Role::Cavalry);
        }
        if force.count != 0 {
            force.health /= force.count as f64;
            force.morale /= force.count as f64;
        }
        force
    }
}

fn maneuver(
    action: EnemyAction,
    distance: f64,
    scattered: usize,
    own: &Force,
    enemy: &Force,
) -> Maneuver {
    if distance >= 2500. {
        return Maneuver::Advance;
    }
    if scattered != 0 && scattered * 2 >= own.count {
        return Maneuver::Regroup;
    }
    if action == EnemyAction::Hold {
        return Maneuver::Hold;
    }
    if own.count >= 2 * enemy.count || own.health > 50. {
        Maneuver::Charge
    } else if own.morale > 70. && enemy.morale < 30. {
        Maneuver::Advance
    } else if enemy.count >= 2 * own.count
        || own.morale < 20.
        || enemy.health > 50.
        || enemy.ranged > own.cavalry + own.shield
    {
        Maneuver::Retreat
    } else {
        Maneuver::Attack
    }
}

fn lerp(from: [f64; 3], to: [f64; 3], amount: f64) -> [f64; 3] {
    std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * amount)
}

fn post(world: World<'_>, mut point: [f64; 3]) -> Option<[f64; 3]> {
    let x = point[0].floor() as i32;
    let z = point[2].floor() as i32;
    point[1] = f64::from(world.surface_height(x, z, heightmap::WORLD_SURFACE)?);
    Some(point)
}

fn role_slot(maneuver: Maneuver, role: Role) -> Option<(f64, f64, usize)> {
    match (maneuver, role) {
        (Maneuver::Charge, _)
        | (Maneuver::Attack, Role::Shield | Role::Cavalry)
        | (Maneuver::Hold, _) => None,
        (Maneuver::Regroup, Role::Infantry) => Some((0.1, 1.75, 20)),
        (Maneuver::Regroup, Role::Shield) => Some((0.1, 2.25, 10)),
        (Maneuver::Regroup, Role::Ranged) => Some((-0.1, 3., 20)),
        (Maneuver::Regroup, Role::Cavalry) => Some((0., 2., 4)),
        (Maneuver::Retreat, Role::Infantry | Role::Shield) => Some((-0.4, 1.25, 20)),
        (Maneuver::Retreat, _) => Some((-0.6, 2.25, 20)),
        (Maneuver::Attack, Role::Infantry) => Some((0.6, 3.25, 20)),
        (Maneuver::Attack, Role::Ranged) => Some((0.4, 3.25, 20)),
        (Maneuver::Advance, Role::Infantry) => Some((0.6, 1.75, 20)),
        (Maneuver::Advance, Role::Shield) => Some((0.6, 2.25, 10)),
        (Maneuver::Advance, Role::Ranged) => Some((0.4, 3., 20)),
        (Maneuver::Advance, Role::Cavalry) => Some((0.2, 2., 4)),
    }
}

pub(crate) fn plan(
    world: World<'_>,
    leader: Entity<'_>,
    state: &Recruit,
    uuid: Id,
    action: EnemyAction,
    members: impl Iterator<Item = i32>,
) {
    let (Some(owner), Some(entities), Some(ai), Some(view)) =
        (state.owner, ENTITIES.get(), MOB_AI.get(), leader.view())
    else {
        return;
    };
    let now = tick_count();
    let units: Vec<_> = members
        .filter_map(|id| entities.with_entity(world, id, |unit| snapshot(world, unit))?)
        .collect();
    let mut contact = Contact {
        owner,
        epoch: state.ownership_epoch,
        until: now + 220,
        leader: Order::default(),
        units: HashMap::new(),
    };
    if action == EnemyAction::Patrol {
        contact.leader.ignore = true;
        contact.leader.patrol = true;
        for unit in &units {
            contact.units.insert(
                unit.uuid,
                (
                    unit.epoch,
                    Order {
                        ignore: true,
                        patrol: true,
                        ..Order::default()
                    },
                ),
            );
        }
    } else if state.class == Class::Captain
        && action == EnemyAction::Hold
        && ai.target(leader).is_some()
    {
        contact.leader.post = Some(view.position);
    } else if state.class == Class::PatrolLeader
        && !units.is_empty()
        && let Some(body) = leader.body()
    {
        let policy = std::cell::OnceCell::new();
        let mut threats: Vec<_> = entities
            .entities_matching(
                world,
                body.min.map(|v| v - 100.),
                body.max.map(|v| v + 100.),
                leader.id(),
                ENTITY_ALIVE,
            )
            .into_iter()
            .filter_map(|id| {
                entities.with_entity(world, id, |enemy| {
                    if enemy.flags() & ENTITY_IN_WATER != 0
                        || !ai::target_allowed(state, world, leader, id, false, &policy)
                        || !ai.can_see(leader, enemy)
                    {
                        return None;
                    }
                    snapshot(world, enemy)
                })?
            })
            .collect();
        threats.sort_unstable_by_key(|unit| unit.uuid);
        if threats.is_empty() {
            clear(world, uuid);
            return;
        }
        let center = |units: &[Unit]| {
            std::array::from_fn(|axis| {
                units.iter().map(|unit| unit.position[axis]).sum::<f64>() / units.len() as f64
            })
        };
        let origin = view.position;
        let enemy_pos = center(&threats);
        let distance = ai::distance_squared(center(&units), enemy_pos);
        if distance >= 5000. {
            clear(world, uuid);
            return;
        }
        let own = Force::summarize(&units);
        let enemy = Force::summarize(&threats);
        let scattered = units
            .iter()
            .filter(|unit| ai::distance_squared(origin, unit.position) > 500.)
            .count();
        let maneuver = maneuver(action, distance, scattered, &own, &enemy);
        let progress = match maneuver {
            Maneuver::Advance => Some(0.3),
            Maneuver::Regroup | Maneuver::Hold => None,
            Maneuver::Retreat => Some(-0.7),
            Maneuver::Charge | Maneuver::Attack => Some(0.2),
        };
        let retreat = maneuver == Maneuver::Retreat;
        contact.leader = Order {
            post: progress.and_then(|advance| post(world, lerp(origin, enemy_pos, advance))),
            ignore: retreat,
            ..Order::default()
        };
        let dx = enemy_pos[0] - origin[0];
        let dz = enemy_pos[2] - origin[2];
        let length = dx.hypot(dz).max(0.001);
        for (index, unit) in units.iter().enumerate() {
            let destination = if maneuver == Maneuver::Hold {
                Some(unit.position)
            } else {
                role_slot(maneuver, unit.role).and_then(|(progress, spacing, width)| {
                    let same_role = units.iter().filter(|member| member.role == unit.role);
                    let count = same_role.clone().count();
                    let slot = same_role
                        .take_while(|member| member.uuid != unit.uuid)
                        .count();
                    let row = slot / width;
                    let row_count = (count - row * width).min(width);
                    let side = ((slot % width) as f64 - (row_count - 1) as f64 * 0.5) * spacing;
                    let back = row as f64 * spacing * 1.75;
                    let mut point = lerp(origin, enemy_pos, progress);
                    point[0] -= (dx * back + dz * side) / length;
                    point[2] += (dx * side - dz * back) / length;
                    post(world, point).or(Some(unit.position))
                })
            };
            let order = Order {
                post: destination,
                shield: unit.role == Role::Shield
                    && distance >= 200. * 200.
                    && enemy.ranged >= own.shield,
                ignore: retreat,
                patrol: false,
                target: (!retreat).then(|| {
                    let target = &threats[index % threats.len()];
                    (target.id, target.uuid)
                }),
            };
            contact.units.insert(unit.uuid, (unit.epoch, order));
        }
    } else {
        clear(world, uuid);
        return;
    }
    if let Ok(mut contacts) = CONTACTS.lock() {
        contacts.retain(|_, plan| plan.until > now);
        contacts.insert((world.id(), uuid), contact);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_decisions_follow_strength_morale_and_ranged_thresholds() {
        let own = Force {
            count: 6,
            morale: 40.,
            ..Force::default()
        };
        let weak = Force {
            count: 3,
            ..Force::default()
        };
        let ranged = Force {
            count: 6,
            ranged: 4,
            ..Force::default()
        };
        assert_eq!(
            maneuver(EnemyAction::Charge, 2500., 0, &own, &weak),
            Maneuver::Advance
        );
        assert_eq!(
            maneuver(EnemyAction::Charge, 2400., 3, &own, &weak),
            Maneuver::Regroup
        );
        assert_eq!(
            maneuver(EnemyAction::Hold, 2400., 0, &own, &weak),
            Maneuver::Hold
        );
        assert_eq!(
            maneuver(EnemyAction::Charge, 2400., 0, &own, &weak),
            Maneuver::Charge
        );
        assert_eq!(
            maneuver(EnemyAction::Charge, 2400., 0, &own, &ranged),
            Maneuver::Retreat
        );
    }
}
