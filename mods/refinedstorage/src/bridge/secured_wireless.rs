//! Exact endpoint of the bounded security-bearing Receiver Wireless branch.
//! This only observes the three real, loaded cells. It does not activate a
//! link, authorize a player, borrow a foreign callback, or publish a transfer.
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};

use crate::{
    Runtime, blocks,
    network::{self, Node, Role},
    security_manager::Manager,
    settings::Settings,
    storage_policy::Redstone,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Contact {
    pub position: Pos,
    incarnation: u64,
}

impl Contact {
    pub(super) fn snapshot(self, world: World<'_>) -> Option<EntitySnapshot> {
        let snapshot = world.entity_snapshot(self.position)?;
        (snapshot.incarnation == self.incarnation).then_some(snapshot)
    }

    pub(super) fn policy(self, api: Runtime, world: World<'_>) -> Option<Manager> {
        let snapshot = self.snapshot(world)?;
        decode_policy(api, &snapshot)
    }
}

pub(super) struct Leaf {
    pub nodes: HashMap<Pos, Node>,
    pub antenna: Pos,
    pub security: Contact,
}

pub(super) fn leaf(api: Runtime, world: World<'_>, receiver: Pos) -> Option<Leaf> {
    let (nodes, controller) =
        network::component(|site| crate::loaded_node(api, world, site), receiver, &[]).ok()?;
    if controller.is_some() {
        return None;
    }
    let (antenna, manager) = direct_pair(&nodes, receiver)?;
    let snapshot = world.entity_snapshot(manager)?;
    decode_policy(api, &snapshot)?;
    Some(Leaf {
        nodes,
        antenna,
        security: Contact {
            position: manager,
            incarnation: snapshot.incarnation,
        },
    })
}

fn decode_policy(api: Runtime, snapshot: &EntitySnapshot) -> Option<Manager> {
    if blocks::node(api.content, snapshot.state)?.role != Role::SecurityManager {
        return None;
    }
    let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let manager = Manager::decode(&data)?;
    // A stale block signal is not an immutable policy input.
    (manager.redstone == Redstone::Ignore).then_some(manager)
}

fn direct_pair(nodes: &HashMap<Pos, Node>, receiver: Pos) -> Option<(Pos, Pos)> {
    if nodes.len() != 3 || nodes.get(&receiver)?.role != Role::NetworkReceiver {
        return None;
    }
    let mut antenna = None;
    let mut security = None;
    for (&position, node) in nodes {
        if position == receiver {
            continue;
        }
        if !(0..6).any(|face| network::neighbor(receiver, face) == Some(position)) {
            return None;
        }
        match node.role {
            Role::Wireless if antenna.is_none() => antenna = Some(position),
            Role::SecurityManager if security.is_none() => security = Some(position),
            _ => return None,
        }
    }
    Some((antenna?, security?))
}
