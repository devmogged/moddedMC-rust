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

pub(super) fn decode_policy(api: Runtime, snapshot: &EntitySnapshot) -> Option<Manager> {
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

/// Read only manager policies attached to this root's actual forward Cards.
/// A receiver in the source dimension is already covered by its normal graph.
/// A loaded live provider with an unreadable/non-static policy never supplies
/// an affirmative default; discovery does not lend its world any tick authority.
pub(super) fn forwarded_policies(
    api: Runtime,
    source: World<'_>,
    active: &network::Network,
) -> Option<Vec<Manager>> {
    let source_name = source.dimension_id()?;
    let mut managers = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (&sender, _) in active
        .nodes
        .iter()
        .filter(|(_, node)| node.role == Role::NetworkTransmitter)
    {
        let Some(target) = super::live_target(api, source, sender) else {
            continue;
        };
        if target.dimension == source_name {
            continue;
        }
        let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
        let result = worlds.with_world(&target.dimension, |peer| {
            let loaded = crate::loaded_node(api, peer, target.position).ok()?;
            if !loaded.is_some_and(|node| node.role == Role::NetworkReceiver) {
                return Some(Vec::new());
            }
            let (nodes, controller) =
                network::component(|at| crate::loaded_node(api, peer, at), target.position, &[])
                    .ok()?;
            let sites = nodes
                .into_iter()
                .filter_map(|(site, node)| (node.role == Role::SecurityManager).then_some(site))
                .collect::<Vec<_>>();
            if sites.is_empty() {
                return Some(Vec::new());
            }
            if controller.is_some()
                || !super::only_sender(
                    api,
                    &super::Location {
                        dimension: source_name.to_owned(),
                        position: sender,
                    },
                    &target,
                )
            {
                return None;
            }
            let mut policies = Vec::new();
            for site in sites {
                if !seen.insert((target.dimension.clone(), site)) {
                    continue;
                }
                let snapshot = peer.entity_snapshot(site)?;
                policies.push(decode_policy(api, &snapshot)?);
            }
            Some(policies)
        });
        if let Some(policies) = result {
            managers.extend(policies?);
        }
    }
    Some(managers)
}

/// First admitted source is one finite ordinary bank, the real sender and
/// the finite Controller. Its permission still applies to root-side views.
pub(super) fn source_root(
    api: Runtime,
    world: World<'_>,
    net: &network::Network,
    sender: Pos,
) -> bool {
    net.nodes.len() == 3 && finite_source_contacts(api, world, net, sender)
}

/// The protected Monitor is one additional, directly attached task owner.
/// The caller checks this shape on both the raw and usable networks.
pub(super) fn monitor_source_root(
    api: Runtime,
    world: World<'_>,
    net: &network::Network,
    sender: Pos,
) -> Option<Pos> {
    if net.nodes.len() != 4 || !finite_source_contacts(api, world, net, sender) {
        return None;
    }
    let providers = crate::autocrafters(net);
    let [provider] = providers.as_slice() else {
        return None;
    };
    (0..6)
        .any(|face| network::neighbor(net.controller, face) == Some(*provider))
        .then_some(*provider)
}

fn finite_source_contacts(
    api: Runtime,
    world: World<'_>,
    net: &network::Network,
    sender: Pos,
) -> bool {
    let [bank] = net.storage_blocks.as_slice() else {
        return false;
    };
    let Some(tier) = crate::storage_block_tier(api, world, *bank) else {
        return false;
    };
    let Some(controller) = world.entity_snapshot(net.controller) else {
        return false;
    };
    let Some((definition, _)) = blocks::kind(api.content, controller.state) else {
        return false;
    };
    definition.base() == "refinedstorage:controller"
        && !tier.fluid()
        && !tier.unlimited()
        && net
            .nodes
            .get(&sender)
            .is_some_and(|node| node.role == Role::NetworkTransmitter)
        && (0..6).any(|face| network::neighbor(net.controller, face) == Some(sender))
        && (0..6).any(|face| network::neighbor(net.controller, face) == Some(*bank))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(role: Role) -> Node {
        Node {
            role,
            face: 2,
            relay_open: true,
            channel: None,
        }
    }

    #[test]
    fn protected_antenna_needs_one_direct_receiver_and_one_direct_manager() {
        let receiver = Pos { x: 0, y: 64, z: 0 };
        let antenna = Pos { x: 0, y: 64, z: 1 };
        let manager = Pos { x: 0, y: 64, z: -1 };
        let mut nodes = HashMap::from([
            (receiver, node(Role::NetworkReceiver)),
            (antenna, node(Role::Wireless)),
            (manager, node(Role::SecurityManager)),
        ]);
        assert_eq!(direct_pair(&nodes, receiver), Some((antenna, manager)));

        let detached = Pos { z: -2, ..manager };
        nodes.remove(&manager);
        nodes.insert(detached, node(Role::SecurityManager));
        assert_eq!(direct_pair(&nodes, receiver), None);

        nodes.remove(&detached);
        nodes.insert(manager, node(Role::SecurityManager));
        let extra = Pos { x: 1, ..receiver };
        nodes.insert(extra, node(Role::SecurityManager));
        assert_eq!(direct_pair(&nodes, receiver), None);

        nodes.remove(&extra);
        nodes.insert(antenna, node(Role::Grid));
        assert_eq!(direct_pair(&nodes, receiver), None);
    }
}
