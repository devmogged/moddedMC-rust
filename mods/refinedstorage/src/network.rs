//! One controller per connected network, with only loaded cable and device nodes.
//! Matches Refined Storage's network graph ownership and never merges competing
//! controller domains. The loaded-world graph is rebuilt on demand.

use moddedmc_api::Pos;
use std::collections::{HashMap, VecDeque};

pub(crate) const LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Controller,
    Cable,
    Drive,
    DiskInterface,
    Interface,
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
            | Role::Interface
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
        Role::Interface => 0,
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

/// Pairs are validated against the live transmitter and receiver by the caller.
/// A bridge is traversable from either end but has one owning transmitter.
/// Probes up to 6 unvisited neighbors per BFS node in a single batch call.
pub fn discover_with_bridges_batched(
    probe_batch: impl FnMut(&[Pos], &mut Vec<Result<Option<Node>, ()>>),
    origin: Pos,
    bridges: &[(Pos, Pos)],
) -> Result<Network, Error> {
    let (nodes, controller) = component_batched(probe_batch, origin, bridges)?;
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

/// Follow the exact same physical face, color, relay and loaded-cell rules for
/// a segment whose sole Controller may live across a paid Network Card.
pub(crate) fn component(
    mut probe: impl FnMut(Pos) -> Result<Option<Node>, ()>,
    origin: Pos,
    bridges: &[(Pos, Pos)],
) -> Result<(HashMap<Pos, Node>, Option<Pos>), Error> {
    component_batched(
        |positions, out| {
            out.clear();
            for &pos in positions {
                out.push(probe(pos));
            }
        },
        origin,
        bridges,
    )
}

pub(crate) fn component_batched(
    mut probe_batch: impl FnMut(&[Pos], &mut Vec<Result<Option<Node>, ()>>),
    origin: Pos,
    bridges: &[(Pos, Pos)],
) -> Result<(HashMap<Pos, Node>, Option<Pos>), Error> {
    let mut batch_out = Vec::with_capacity(6);
    probe_batch(&[origin], &mut batch_out);
    let initial = batch_out
        .first()
        .copied()
        .unwrap_or(Err(()))
        .map_err(|_| Error::Unloaded)?
        .ok_or(Error::MissingController)?;
    let mut nodes = HashMap::from([(origin, initial)]);
    let mut probes = HashMap::new();
    let mut queue = VecDeque::from([origin]);
    let mut controller = None;
    let mut to_probe = [origin; 6];
    let mut pending = [(0u8, origin); 6];
    while let Some(pos) = queue.pop_front() {
        let node = nodes[&pos];
        if nodes.len() > LIMIT {
            return Err(Error::TooLarge);
        }
        if node.role == Role::Controller && controller.replace(pos).is_some() {
            return Err(Error::MultipleControllers);
        }
        let mut probe_len = 0usize;
        let mut pending_len = 0usize;
        for face in 0..6u8 {
            if !node.permits(face, None) {
                continue;
            }
            let Some(adjacent) = neighbor(pos, face) else {
                continue;
            };
            if nodes.contains_key(&adjacent) {
                continue;
            }
            pending[pending_len] = (face, adjacent);
            pending_len += 1;
            if !probes.contains_key(&adjacent) {
                to_probe[probe_len] = adjacent;
                probe_len += 1;
            }
        }
        if probe_len > 0 {
            probe_batch(&to_probe[..probe_len], &mut batch_out);
        }
        let mut probe_idx = 0usize;
        for &(face, adjacent) in &pending[..pending_len] {
            if nodes.contains_key(&adjacent) {
                continue;
            }
            let other = if let Some(&cached) = probes.get(&adjacent) {
                cached
            } else {
                let probed = batch_out
                    .get(probe_idx)
                    .copied()
                    .unwrap_or(Err(()))
                    .map_err(|_| Error::Unloaded)?;
                probe_idx += 1;
                probes.insert(adjacent, probed);
                probed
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
            if let std::collections::hash_map::Entry::Vacant(entry) = nodes.entry(other) {
                probe_batch(&[other], &mut batch_out);
                if let Some(Ok(Some(other_node))) = batch_out.first().copied()
                    && other_node.role == expected
                {
                    entry.insert(other_node);
                    queue.push_back(other);
                }
            }
        }
    }
    Ok((nodes, controller))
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
