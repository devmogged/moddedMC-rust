//! One controller per connected network, with only loaded cable and device nodes.
//! Matches Refined Storage's network graph ownership and never merges competing
//! controller domains. The loaded-world graph is rebuilt on demand.

use moddedmc_api::Pos;
use std::collections::{HashMap, VecDeque};

const LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Controller,
    Cable,
    Drive,
    DiskInterface,
    Storage,
    Grid,
    CraftingGrid,
    PatternGrid,
    Autocrafter,
    AutocrafterManager,
    External,
    Importer,
    Exporter,
    Wireless,
    Monitor,
    StorageMonitor,
    Constructor,
    Destructor,
    Detector,
    SecurityManager,
    NetworkReceiver,
    NetworkTransmitter,
    Relay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: Role,
    pub face: u8,
    pub relay_open: bool,
    pub channel: Option<&'static str>,
}

impl Node {
    fn connects(self, side: u8, other: Self) -> bool {
        (self.channel.is_none() || other.channel.is_none() || self.channel == other.channel)
            && self.permits(side, Some(other.role))
            && other.permits(side ^ 1, Some(self.role))
    }

    /// Released v3.2.1 connection strategies, evaluated at both ends.
    fn permits(self, side: u8, other: Option<Role>) -> bool {
        match self.role {
            Role::Controller
            | Role::Cable
            | Role::Storage
            | Role::NetworkReceiver
            | Role::NetworkTransmitter
            | Role::DiskInterface
            | Role::AutocrafterManager => true,
            Role::Relay => side != self.face || self.relay_open,
            Role::Wireless => side == self.face,
            Role::Detector => side != (self.face ^ 1),
            Role::SecurityManager => side != 1,
            Role::Autocrafter => {
                side != self.face || other.is_none() || other == Some(Role::Autocrafter)
            }
            _ => side != self.face,
        }
    }
}

/// FACE_CLICKED devices point into the clicked support. The host's placement
/// face already points towards that support (opposite the packet hit face).
/// Oriented screens face the player; the six-state model omits vertical roll.
pub fn placement_face(role: Role, support: u8, yaw: f32, pitch: f32) -> Option<u8> {
    if support >= 6 {
        return None;
    }
    Some(match role {
        Role::SecurityManager => {
            if !yaw.is_finite() {
                return None;
            }
            [2, 5, 3, 4][((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize]
        }
        Role::Drive
        | Role::DiskInterface
        | Role::Grid
        | Role::CraftingGrid
        | Role::PatternGrid
        | Role::Monitor
        | Role::StorageMonitor => {
            if !yaw.is_finite() || !pitch.is_finite() {
                return None;
            }
            if pitch > 65.0 {
                1
            } else if pitch < -65.0 {
                0
            } else {
                [2, 5, 3, 4][((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize]
            }
        }
        _ => support,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    MissingController,
    MultipleControllers,
    TooLarge,
    Unloaded,
    Unpowered,
}

#[derive(Clone, Debug)]
pub struct Network {
    pub controller: Pos,
    pub nodes: HashMap<Pos, Node>,
    pub drives: Vec<Pos>,
    pub storage_blocks: Vec<Pos>,
    pub external: Vec<(Pos, u8)>,
    pub transmitters: Vec<Pos>,
    pub bridges: Vec<(Pos, Pos)>,
}

pub fn neighbor(pos: Pos, face: u8) -> Option<Pos> {
    let (x, y, z) = match face {
        0 => (pos.x, pos.y.checked_sub(1)?, pos.z),
        1 => (pos.x, pos.y.checked_add(1)?, pos.z),
        2 => (pos.x, pos.y, pos.z.checked_sub(1)?),
        3 => (pos.x, pos.y, pos.z.checked_add(1)?),
        4 => (pos.x.checked_sub(1)?, pos.y, pos.z),
        5 => (pos.x.checked_add(1)?, pos.y, pos.z),
        _ => return None,
    };
    Some(Pos { x, y, z })
}

/// v3.2.1 getChainingRoot follows the operating face of each Autocrafter,
/// with at most eight Autocrafters including the origin. A cycle or an
/// overlong chain has no usable physical sink; refuse it without mutating
/// any inventory. An unloaded block is not a usable sink either.
pub fn chaining_root(
    mut probe: impl FnMut(Pos) -> Result<Option<Node>, ()>,
    origin: Pos,
) -> Option<Pos> {
    const MAX_CHAINED_AUTOCRAFTERS: usize = 8;
    let mut site = origin;
    let mut node = probe(site).ok()??;
    for _ in 0..MAX_CHAINED_AUTOCRAFTERS {
        if node.role != Role::Autocrafter {
            return None;
        }
        let adjacent = neighbor(site, node.face)?;
        match probe(adjacent).ok()? {
            Some(next) if next.role == Role::Autocrafter => {
                site = adjacent;
                node = next;
            }
            _ => return Some(site),
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChainStatus {
    Independent,
    Head,
    Member,
    Unresolved,
}

/// The source menu distinguishes a member pointing into another Autocrafter
/// from a root with at least one adjacent Autocrafter pointing towards it.
pub fn chain_status(
    mut probe: impl FnMut(Pos) -> Result<Option<Node>, ()>,
    site: Pos,
) -> (Pos, ChainStatus) {
    let Some(root) = chaining_root(&mut probe, site) else {
        return (site, ChainStatus::Unresolved);
    };
    if root != site {
        return (root, ChainStatus::Member);
    }
    let head = (0..6).any(|face| {
        neighbor(site, face)
            .and_then(|at| probe(at).ok().flatten())
            .is_some_and(|node| node.role == Role::Autocrafter && node.face == face ^ 1)
    });
    (
        root,
        if head {
            ChainStatus::Head
        } else {
            ChainStatus::Independent
        },
    )
}

/// Probe returns Err for an unloaded world region. An absent or ordinary
/// vanilla block is Ok(None). Boundary failures do not widen the graph.
#[cfg(test)]
pub fn discover(
    probe: impl FnMut(Pos) -> Result<Option<Node>, ()>,
    origin: Pos,
) -> Result<Network, Error> {
    discover_with_bridges(probe, origin, &[])
}

/// Pairs are validated against the live transmitter and receiver by the caller.
/// A bridge is traversable from either end but has one owning transmitter.
pub fn discover_with_bridges(
    mut probe: impl FnMut(Pos) -> Result<Option<Node>, ()>,
    origin: Pos,
    bridges: &[(Pos, Pos)],
) -> Result<Network, Error> {
    let initial = probe(origin)
        .map_err(|_| Error::Unloaded)?
        .ok_or(Error::MissingController)?;
    let mut nodes = HashMap::from([(origin, initial)]);
    let mut probes = HashMap::new();
    let mut queue = VecDeque::from([origin]);
    let mut controller = None;
    while let Some(pos) = queue.pop_front() {
        let node = nodes[&pos];
        if nodes.len() > LIMIT {
            return Err(Error::TooLarge);
        }
        if node.role == Role::Controller && controller.replace(pos).is_some() {
            return Err(Error::MultipleControllers);
        }
        for face in 0..6 {
            if !node.permits(face, None) {
                continue;
            }
            let Some(adjacent) = neighbor(pos, face) else {
                continue;
            };
            if nodes.contains_key(&adjacent) {
                continue;
            }
            let other = match probes.entry(adjacent) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    *entry.insert(probe(adjacent).map_err(|_| Error::Unloaded)?)
                }
            };
            if let Some(other) = other
                && node.connects(face, other)
            {
                nodes.insert(adjacent, other);
                if nodes.len() > LIMIT {
                    return Err(Error::TooLarge);
                }
                queue.push_back(adjacent);
            }
        }
        for &(transmitter, receiver) in bridges {
            let (other, expected) = if pos == transmitter && node.role == Role::NetworkTransmitter {
                (receiver, Role::NetworkReceiver)
            } else if pos == receiver && node.role == Role::NetworkReceiver {
                (transmitter, Role::NetworkTransmitter)
            } else {
                continue;
            };
            if !nodes.contains_key(&other)
                && let Ok(Some(other_node)) = probe(other)
                && other_node.role == expected
            {
                nodes.insert(other, other_node);
                queue.push_back(other);
            }
        }
    }
    let controller = controller.ok_or(Error::MissingController)?;
    let mut positions: Vec<_> = nodes.keys().copied().collect();
    positions.sort_by_key(|p| (p.x, p.y, p.z));
    let mut drives = Vec::new();
    let mut storage_blocks = Vec::new();
    let mut external = Vec::new();
    let mut transmitters = Vec::new();
    for pos in positions {
        let node = nodes[&pos];
        match node.role {
            Role::Drive => drives.push(pos),
            Role::Storage => storage_blocks.push(pos),
            Role::External => external.push((pos, node.face)),
            Role::Wireless => transmitters.push(pos),
            _ => {}
        }
    }
    let bridges = bridges
        .iter()
        .copied()
        .filter(|(a, b)| nodes.contains_key(a) && nodes.contains_key(b))
        .collect();
    Ok(Network {
        controller,
        nodes,
        drives,
        storage_blocks,
        external,
        transmitters,
        bridges,
    })
}

/// Inactive physical nodes can still carry cable connections, but a remote
/// link requires a powered transmitter. Never leave remote storage reachable
/// through an inactive bridge.
pub fn reachable_with_active_bridges(
    net: &Network,
    active: &std::collections::HashSet<Pos>,
) -> std::collections::HashSet<Pos> {
    let mut seen = std::collections::HashSet::from([net.controller]);
    let mut queue = VecDeque::from([net.controller]);
    while let Some(site) = queue.pop_front() {
        let Some(node) = net.nodes.get(&site) else {
            continue;
        };
        for face in 0..6 {
            let Some(other) = neighbor(site, face) else {
                continue;
            };
            let live = |mut node: Node, position| {
                node.relay_open &= active.contains(&position);
                node
            };
            if net
                .nodes
                .get(&other)
                .is_some_and(|next| live(*node, site).connects(face, live(*next, other)))
                && seen.insert(other)
            {
                queue.push_back(other);
            }
        }
        for &(transmitter, receiver) in &net.bridges {
            if !active.contains(&transmitter) || !active.contains(&receiver) {
                continue;
            }
            let other = if site == transmitter {
                receiver
            } else if site == receiver {
                transmitter
            } else {
                continue;
            };
            if seen.insert(other) {
                queue.push_back(other);
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(x: i32, z: i32) -> Pos {
        Pos { x, y: 80, z }
    }
    fn n(role: Role) -> Node {
        Node {
            role,
            face: 5,
            relay_open: false,
            channel: None,
        }
    }
    #[test]
    fn only_connected_devices_with_one_controller_join_network() {
        let blocks = HashMap::from([
            (p(0, 0), n(Role::Controller)),
            (p(1, 0), n(Role::Cable)),
            (p(2, 0), n(Role::Drive)),
            (p(1, 1), n(Role::Grid)),
            (p(4, 0), n(Role::Drive)),
        ]);
        let found = discover(|pos| Ok(blocks.get(&pos).copied()), p(1, 1)).unwrap();
        assert_eq!(found.controller, p(0, 0));
        assert_eq!(found.drives, vec![p(2, 0)]);
        assert_eq!(found.nodes.len(), 4);
        assert_eq!(
            discover(|pos| Ok(blocks.get(&pos).copied()), p(4, 0)).unwrap_err(),
            Error::MissingController
        );
    }
    #[test]
    fn bridges_join_both_directions_and_require_active_endpoints() {
        let mut blocks = HashMap::from([
            (p(0, 0), n(Role::Controller)),
            (p(1, 0), n(Role::NetworkTransmitter)),
            (p(20, 0), n(Role::NetworkReceiver)),
            (p(21, 0), n(Role::Storage)),
        ]);
        let links = [(p(1, 0), p(20, 0))];
        for start in [p(0, 0), p(21, 0)] {
            let net =
                discover_with_bridges(|pos| Ok(blocks.get(&pos).copied()), start, &links).unwrap();
            assert_eq!(net.controller, p(0, 0));
            assert_eq!(net.storage_blocks, vec![p(21, 0)]);
            let mut active = net
                .nodes
                .keys()
                .copied()
                .collect::<std::collections::HashSet<_>>();
            assert!(reachable_with_active_bridges(&net, &active).contains(&p(21, 0)));
            active.remove(&p(1, 0));
            assert!(!reachable_with_active_bridges(&net, &active).contains(&p(21, 0)));
        }
        blocks.insert(p(22, 0), n(Role::Controller));
        assert_eq!(
            discover_with_bridges(|pos| Ok(blocks.get(&pos).copied()), p(0, 0), &links)
                .unwrap_err(),
            Error::MultipleControllers
        );
    }
    #[test]
    fn two_controllers_and_unloaded_world_fail_closed() {
        let blocks = HashMap::from([
            (p(0, 0), n(Role::Controller)),
            (p(1, 0), n(Role::Cable)),
            (p(2, 0), n(Role::Controller)),
        ]);
        assert_eq!(
            discover(|pos| Ok(blocks.get(&pos).copied()), p(1, 0)).unwrap_err(),
            Error::MultipleControllers
        );
        assert_eq!(
            discover(
                |pos| if pos == p(2, 0) {
                    Err(())
                } else {
                    Ok(blocks.get(&pos).copied())
                },
                p(0, 0)
            )
            .unwrap_err(),
            Error::Unloaded
        );
    }
    #[test]
    fn physical_device_orientation_is_stable() {
        assert_eq!(neighbor(p(1, 2), 0).unwrap().y, 79);
        assert_eq!(neighbor(p(1, 2), 5), Some(p(2, 2)));
        assert!(neighbor(p(1, 2), 7).is_none());
    }

    #[test]
    fn placement_uses_source_clicked_face_and_oriented_screen_rules() {
        for role in [
            Role::Importer,
            Role::Exporter,
            Role::External,
            Role::Destructor,
            Role::Detector,
            Role::Wireless,
            Role::Autocrafter,
        ] {
            for clicked in 0..6 {
                assert_eq!(placement_face(role, clicked, 0.0, 0.0), Some(clicked));
            }
        }
        for role in [
            Role::Grid,
            Role::Drive,
            Role::CraftingGrid,
            Role::PatternGrid,
            Role::Monitor,
        ] {
            for (yaw, expected) in [(0., 2), (90., 5), (180., 3), (-90., 4)] {
                assert_eq!(placement_face(role, 1, yaw, 65.), Some(expected));
            }
            assert_eq!(placement_face(role, 2, 0., 66.), Some(1));
            assert_eq!(placement_face(role, 2, 0., -66.), Some(0));
        }
    }

    #[test]
    fn operating_faces_and_transmitter_sides_do_not_bridge_networks() {
        for role in [
            Role::Drive,
            Role::Grid,
            Role::CraftingGrid,
            Role::PatternGrid,
            Role::Monitor,
            Role::Importer,
            Role::Exporter,
            Role::External,
            Role::Destructor,
            Role::Autocrafter,
            Role::Wireless,
            Role::Detector,
        ] {
            let face = if matches!(role, Role::Wireless | Role::Detector) {
                4
            } else {
                5
            };
            let blocks = HashMap::from([
                (p(0, 0), n(Role::Controller)),
                (
                    p(1, 0),
                    Node {
                        role,
                        face,
                        relay_open: false,
                        channel: None,
                    },
                ),
                (p(2, 0), n(Role::Controller)),
            ]);
            let found = discover(|pos| Ok(blocks.get(&pos).copied()), p(0, 0)).unwrap();
            assert!(found.nodes.contains_key(&p(1, 0)), "{role:?}");
            assert!(!found.nodes.contains_key(&p(2, 0)), "{role:?}");
            let isolated = discover(|pos| Ok(blocks.get(&pos).copied()), p(2, 0)).unwrap();
            assert_eq!(isolated.nodes.len(), 1, "{role:?}");
        }
    }

    #[test]
    fn autocrafter_front_can_connect_to_another_autocrafter() {
        let blocks = HashMap::from([
            (p(0, 0), n(Role::Controller)),
            (p(1, 0), n(Role::Autocrafter)),
            (
                p(2, 0),
                Node {
                    role: Role::Autocrafter,
                    face: 4,
                    relay_open: false,
                    channel: None,
                },
            ),
            (p(3, 0), n(Role::Cable)),
        ]);
        let found = discover(|pos| Ok(blocks.get(&pos).copied()), p(3, 0)).unwrap();
        assert_eq!(found.nodes.len(), 4);
    }

    #[test]
    fn chained_autocrafters_follow_each_facing_to_the_terminal_machine() {
        let blocks = HashMap::from([
            (p(0, 0), n(Role::Autocrafter)),
            (
                p(1, 0),
                Node {
                    role: Role::Autocrafter,
                    face: 3,
                    relay_open: false,
                    channel: None,
                },
            ),
            (p(1, 1), n(Role::Autocrafter)),
        ]);
        let probe = |pos| Ok(blocks.get(&pos).copied());
        assert_eq!(chaining_root(probe, p(0, 0)), Some(p(1, 1)));
        assert_eq!(chaining_root(probe, p(1, 0)), Some(p(1, 1)));
        assert_eq!(chaining_root(probe, p(1, 1)), Some(p(1, 1)));
        assert_eq!(chaining_root(probe, p(2, 0)), None);
        assert_eq!(chain_status(probe, p(0, 0)), (p(1, 1), ChainStatus::Member));
        assert_eq!(chain_status(probe, p(1, 1)), (p(1, 1), ChainStatus::Head));
    }

    #[test]
    fn chaining_is_bounded_and_fails_closed_at_unloaded_or_cyclic_sinks() {
        let mut blocks: HashMap<_, _> = (0..8).map(|x| (p(x, 0), n(Role::Autocrafter))).collect();
        assert_eq!(
            chaining_root(|pos| Ok(blocks.get(&pos).copied()), p(0, 0)),
            Some(p(7, 0))
        );
        blocks.insert(p(8, 0), n(Role::Autocrafter));
        assert_eq!(
            chaining_root(|pos| Ok(blocks.get(&pos).copied()), p(0, 0)),
            None
        );
        assert_eq!(
            chaining_root(|pos| Ok(blocks.get(&pos).copied()), p(1, 0)),
            Some(p(8, 0))
        );
        blocks.insert(
            p(1, 0),
            Node {
                role: Role::Autocrafter,
                face: 4,
                relay_open: false,
                channel: None,
            },
        );
        assert_eq!(
            chaining_root(|pos| Ok(blocks.get(&pos).copied()), p(0, 0)),
            None
        );
        assert_eq!(
            chaining_root(
                |pos| if pos == p(1, 0) {
                    Err(())
                } else {
                    Ok(blocks.get(&pos).copied())
                },
                p(0, 0)
            ),
            None
        );
    }
}
