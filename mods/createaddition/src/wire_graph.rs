//! Release 1.7.2 dimension wire graph core (WireGraph, EnergyNetwork, IWireNode).
//! The world adapter must supply verified block/entity observations and persist
//! the dimension snapshot. Unload alone is never evidence of a missing endpoint.

use fastnbt::Value;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct BlockPos(pub i32, pub i32, pub i32);

impl BlockPos {
    fn offset(self, other: Self) -> Self {
        Self(
            self.0.wrapping_add(other.0),
            self.1.wrapping_add(other.1),
            self.2.wrapping_add(other.2),
        )
    }

    fn relative_to(self, origin: Self) -> Self {
        Self(
            self.0.wrapping_sub(origin.0),
            self.1.wrapping_sub(origin.1),
            self.2.wrapping_sub(origin.2),
        )
    }
    pub fn packed(self) -> i64 {
        ((i64::from(self.0) & 0x3ff_ffff) << 38)
            | ((i64::from(self.2) & 0x3ff_ffff) << 12)
            | (i64::from(self.1) & 0xfff)
    }

    pub fn unpacked(pos: i64) -> Self {
        Self(
            (pos >> 38) as i32,
            ((pos << 52) >> 52) as i32,
            ((pos << 26) >> 38) as i32,
        )
    }

    fn within(self, other: Self, distance: i32) -> bool {
        let d = [
            self.0 as i64 - other.0 as i64,
            self.1 as i64 - other.1 as i64,
            self.2 as i64 - other.2 as i64,
        ];
        let limit = i64::from(distance);
        d.iter().all(|v| v.abs() <= limit) && d.iter().map(|v| v * v).sum::<i64>() <= limit * limit
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum WireType {
    Copper = 0,
    Gold = 1,
    Electrum = 2,
    Festive = 3,
}

impl WireType {
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Copper),
            1 => Some(Self::Gold),
            2 => Some(Self::Electrum),
            3 => Some(Self::Festive),
            _ => None,
        }
    }
    pub fn wire_drop(self) -> (&'static str, u8) {
        (
            match self {
                Self::Copper | Self::Festive => "createaddition:copper_wire",
                Self::Gold => "createaddition:gold_wire",
                Self::Electrum => "createaddition:electrum_wire",
            },
            4,
        )
    }
    pub fn spool(self) -> &'static str {
        match self {
            Self::Copper => "createaddition:copper_spool",
            Self::Gold => "createaddition:gold_spool",
            Self::Electrum => "createaddition:electrum_spool",
            Self::Festive => "createaddition:festive_spool",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeKind {
    Small,
    Large,
    Relay,
    /// The original graph stores only "connector", not the block subtype.
    SavedConnector,
}
impl NodeKind {
    pub fn count(self) -> u8 {
        match self {
            Self::Small => 4,
            Self::Large | Self::SavedConnector => 6,
            Self::Relay => 8,
        }
    }
    fn ports(self) -> u8 {
        if self == Self::Relay { 2 } else { 1 }
    }
    fn port(self, slot: u8) -> u8 {
        u8::from(self == Self::Relay && slot >= 4)
    }
    fn length(self) -> i32 {
        self.length_with(crate::config::get())
    }
    fn length_with(self, settings: &crate::config::Settings) -> i32 {
        if self == Self::Large {
            settings.large_connector_wire_length
        } else {
            settings.small_connector_wire_length
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Port(pub BlockPos, pub u8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WireEnd {
    pub other: BlockPos,
    pub slot: u8,
    pub wire: WireType,
}

#[derive(Clone, Debug)]
pub struct Vertex {
    pub kind: NodeKind,
    pub powered: bool,
    pub slots: BTreeMap<u8, WireEnd>,
    verified: bool,
    loaded: bool,
    relay_demand: i32,
    throughput: i32,
    relay_due: Option<i64>,
}

impl Vertex {
    pub fn new(kind: NodeKind, powered: bool) -> Self {
        Self {
            kind,
            powered,
            slots: BTreeMap::new(),
            verified: true,
            loaded: true,
            relay_demand: 0,
            throughput: 0,
            relay_due: None,
        }
    }

    /// Decode the actual block entity's LocalNode list. The graph cache uses
    /// absolute coordinates, whereas block entities store relative offsets.
    /// Reject malformed records rather than making up an endpoint.
    pub fn from_entity(
        kind: NodeKind,
        powered: bool,
        origin: BlockPos,
        data: &HashMap<String, Value>,
    ) -> Option<Self> {
        let mut result = Self::new(kind, powered);
        let integer = |fields: &HashMap<String, Value>, key: &str| match fields.get(key) {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        };
        if data.contains_key("node0") {
            for index in 0..kind.count() {
                let key = |prefix: &str| format!("{prefix}{index}");
                let Some(other) = integer(data, &key("node")) else {
                    continue;
                };
                if other == -1 {
                    continue;
                }
                let end = WireEnd {
                    other: BlockPos(
                        integer(data, &key("x"))?,
                        integer(data, &key("y"))?,
                        integer(data, &key("z"))?,
                    ),
                    slot: u8::try_from(other).ok().filter(|n| *n < 8)?,
                    wire: WireType::from_index(integer(data, &key("type"))?)?,
                };
                result.slots.insert(index, end);
            }
        } else if let Some(raw) = data.get("nodes") {
            let Value::List(nodes) = raw else { return None };
            for node in nodes {
                let Value::Compound(fields) = node else {
                    return None;
                };
                let index = u8::try_from(integer(fields, "id")?)
                    .ok()
                    .filter(|n| *n < kind.count())?;
                let end = WireEnd {
                    other: origin.offset(BlockPos(
                        integer(fields, "x")?,
                        integer(fields, "y")?,
                        integer(fields, "z")?,
                    )),
                    slot: u8::try_from(integer(fields, "other")?)
                        .ok()
                        .filter(|n| *n < 8)?,
                    wire: WireType::from_index(integer(fields, "type")?)?,
                };
                result.slots.insert(index, end);
            }
        }
        Some(result)
    }

    pub fn save_entity(&self, origin: BlockPos, data: &mut HashMap<String, Value>) {
        if data.contains_key("node0") {
            for index in 0..self.kind.count() {
                for prefix in ["node", "type", "x", "y", "z"] {
                    data.remove(&format!("{prefix}{index}"));
                }
            }
        }
        let nodes = self
            .slots
            .iter()
            .map(|(&index, end)| {
                let BlockPos(x, y, z) = end.other.relative_to(origin);
                Value::Compound(HashMap::from([
                    ("id".into(), Value::Int(i32::from(index))),
                    ("other".into(), Value::Int(i32::from(end.slot))),
                    ("type".into(), Value::Int(end.wire as i32)),
                    ("x".into(), Value::Int(x)),
                    ("y".into(), Value::Int(y)),
                    ("z".into(), Value::Int(z)),
                ]))
            })
            .collect();
        data.insert("nodes".into(), Value::List(nodes));
    }

    pub fn rotate_relative(&mut self, from: BlockPos, to: BlockPos, rotation: NodeRotation) {
        for end in self.slots.values_mut() {
            end.other = to.offset(rotation.apply(end.other.relative_to(from)));
        }
    }
}

/// Exact release NodeRotation.updateRelative transforms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeRotation {
    None,
    Y90,
    Y180,
    Y270,
    X90,
    X180,
    X270,
    Z90,
    Z180,
    Z270,
}
impl NodeRotation {
    /// Create's settlement hook uses right-handed turns; the Java add-on's
    /// named clockwise rotations use the opposite convention on each axis.
    pub fn from_create_turns(axis: u8, turns: u8) -> Option<Self> {
        Some(match (axis, turns) {
            (0..=2, 0) => Self::None,
            (0, 1) => Self::X270,
            (0, 2) => Self::X180,
            (0, 3) => Self::X90,
            (1, 1) => Self::Y270,
            (1, 2) => Self::Y180,
            (1, 3) => Self::Y90,
            (2, 1) => Self::Z270,
            (2, 2) => Self::Z180,
            (2, 3) => Self::Z90,
            _ => return None,
        })
    }

    pub fn apply(self, BlockPos(x, y, z): BlockPos) -> BlockPos {
        let (nx, ny, nz) = (x.wrapping_neg(), y.wrapping_neg(), z.wrapping_neg());
        match self {
            Self::None => BlockPos(x, y, z),
            Self::Y90 => BlockPos(nz, y, x),
            Self::Y180 => BlockPos(nx, y, nz),
            Self::Y270 => BlockPos(z, y, nx),
            Self::X90 => BlockPos(x, z, ny),
            Self::X180 => BlockPos(x, ny, nz),
            Self::X270 => BlockPos(x, nz, y),
            Self::Z90 => BlockPos(y, nx, z),
            Self::Z180 => BlockPos(nx, ny, z),
            Self::Z270 => BlockPos(ny, x, z),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EnergyNetwork {
    members: BTreeSet<Port>,
    input: i32,
    output: i32,
    retained: i32,
    in_demand: i32,
    out_demand: i32,
    saved_buffers: (i32, i32),
    pub pulled: i32,
    pub pushed: i32,
}

impl EnergyNetwork {
    pub fn max_buffer(&self) -> i32 {
        self.max_buffer_with(crate::config::get().connector_network_internal_buffer)
    }
    fn max_buffer_with(&self, configured_limit: i32) -> i32 {
        // Java int arithmetic, including the original demand-dependent limit.
        (self.members.len() as i32)
            .wrapping_mul(
                self.out_demand
                    .wrapping_add(self.in_demand.wrapping_mul(2))
                    .wrapping_add(10),
            )
            .min(configured_limit)
    }
    pub fn push(&mut self, amount: i32, simulate: bool) -> i32 {
        let n = self
            .max_buffer()
            .wrapping_sub(self.input)
            .min(amount)
            .max(0);
        if !simulate {
            self.input += n;
            self.pushed = self.pushed.wrapping_add(n);
        }
        n
    }
    pub fn pull(&mut self, amount: i32, simulate: bool) -> i32 {
        let n = amount.min(self.output).max(0);
        if !simulate {
            self.output -= n;
            self.pulled = self.pulled.wrapping_add(n);
        }
        n
    }
    pub(crate) fn refund_pull(&mut self, amount: i32) -> bool {
        if amount < 0 {
            return false;
        }
        let Some(output) = self.output.checked_add(amount) else {
            return false;
        };
        self.output = output;
        self.pulled = self.pulled.wrapping_sub(amount);
        true
    }
    /// Settle a lamp's tick only once its owning block entity accepts the
    /// timer update. The graph cannot drift between quote and debit because
    /// this call holds its mutable network reference for the whole operation.
    pub(crate) fn settle_light<T>(
        &mut self,
        consumption: i32,
        accept: impl FnOnce(bool) -> Option<T>,
    ) -> Option<T> {
        let quote = self.pull(consumption, true);
        let accepted = accept(quote > 0)?;
        self.demand(1);
        self.pull(quote, false);
        Some(accepted)
    }

    pub fn demand(&mut self, amount: i32) -> i32 {
        self.in_demand = self.in_demand.wrapping_add(amount);
        amount
    }
    pub fn previous_demand(&self) -> i32 {
        self.out_demand
    }
    pub fn stored(&self) -> (i32, i32) {
        (self.input, self.output)
    }
    fn tick(&mut self) {
        std::mem::swap(&mut self.input, &mut self.output);
        self.retained = self.output;
        self.out_demand = std::mem::take(&mut self.in_demand);
        self.pulled = 0;
        self.pushed = 0;
    }
    fn restore(&mut self, input: i32, output: i32) {
        self.input = self.input.wrapping_add(input);
        self.output = self.output.wrapping_add(output);
        self.retained = self.output;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectError {
    Invalid,
    Count,
    Long,
    Exists,
    RequiresHighCurrent,
    NoConnection,
}

#[derive(Default)]
pub struct WireGraph {
    vertices: BTreeMap<BlockPos, Vertex>,
    inbound: BTreeMap<BlockPos, BTreeSet<BlockPos>>,
    missing: BTreeSet<BlockPos>,
    dirty: BTreeSet<Port>,
    by_port: BTreeMap<Port, Port>,
    networks: BTreeMap<Port, EnergyNetwork>,
    relays: BTreeSet<BlockPos>,
    dangling: BTreeSet<BlockPos>,
    verification: BTreeSet<BlockPos>,
    verification_cursor: Option<BlockPos>,
    persistent_dirty: bool,
}

impl WireGraph {
    pub fn vertex(&self, pos: BlockPos) -> Option<&Vertex> {
        self.vertices.get(&pos)
    }

    pub(crate) fn positions(&self) -> impl Iterator<Item = BlockPos> + '_ {
        self.vertices.keys().copied()
    }

    pub(crate) fn stats(&self) -> (usize, usize, usize, usize) {
        (
            self.vertices.len(),
            self.vertices.values().filter(|v| v.loaded).count(),
            self.vertices.values().filter(|v| v.verified).count(),
            self.networks.len(),
        )
    }

    /// Retry all saved, unverified vertices, including those already queued.
    pub(crate) fn verify_all(&mut self) -> usize {
        let unverified = self
            .vertices
            .iter()
            .filter(|(_, v)| !v.verified)
            .map(|(p, _)| *p);
        let count = unverified.clone().count();
        self.verification.extend(unverified);
        self.verification_cursor = None;
        count
    }

    /// Reconstruct components from authoritative live vertices and preserve
    /// the released per-network anchor buffer restoration semantics.
    pub(crate) fn rebuild_loaded(&mut self, vertices: Vec<(BlockPos, Vertex)>) -> bool {
        self.rebuild();
        let mut next = Self::default();
        for (p, mut vertex) in vertices {
            if vertex.kind == NodeKind::Relay {
                vertex.relay_due = self.relay_due(p);
            }
            next.observe(p, vertex, true);
        }
        next.rebuild();
        // Fail closed if rebuilding from the available observations would
        // discard an existing buffer or require an unloaded disk observation.
        if !next.verification.is_empty() {
            return false;
        }
        for (&anchor, network) in &self.networks {
            if network.stored() == (0, 0) {
                continue;
            }
            let Some(target) = next.network(anchor) else {
                return false;
            };
            target.restore(network.input, network.output);
        }
        next.persistent_dirty = true;
        *self = next;
        true
    }

    /// Supply an authoritative world observation. Disk observations should use
    /// loaded=false; later live data replaces them. Saved graph entries are
    /// trusted for connectivity but not for proving a partner absent.
    pub fn observe(&mut self, pos: BlockPos, mut vertex: Vertex, loaded: bool) {
        vertex.verified = true;
        vertex.loaded = loaded;
        self.missing.remove(&pos);
        self.replace(pos, vertex);
    }

    fn replace(&mut self, pos: BlockPos, mut vertex: Vertex) {
        self.dangling.insert(pos);
        if let Some(sources) = self.inbound.get(&pos) {
            self.dangling.extend(sources);
        }
        if vertex.verified {
            self.verification.remove(&pos);
        } else {
            self.verification.insert(pos);
        }
        if let Some(old) = self.vertices.get_mut(&pos) {
            if old.kind.ports() == vertex.kind.ports() && old.slots == vertex.slots {
                self.persistent_dirty |=
                    old.kind == NodeKind::Relay && old.powered != vertex.powered;
                old.kind = vertex.kind;
                old.powered = vertex.powered;
                old.loaded = vertex.loaded;
                old.verified = vertex.verified;
                return;
            }
            vertex.relay_demand = old.relay_demand;
            vertex.throughput = old.throughput;
            if old.kind == NodeKind::Relay && vertex.kind == NodeKind::Relay {
                vertex.relay_due = old.relay_due;
            }
        }
        self.remove_vertex(pos);
        self.persistent_dirty = true;
        for port in 0..vertex.kind.ports() {
            self.dirty.insert(Port(pos, port));
        }
        for end in vertex.slots.values() {
            self.inbound.entry(end.other).or_default().insert(pos);
            if !self.missing.contains(&end.other)
                && !self.vertices.get(&end.other).is_some_and(|v| v.verified)
            {
                self.verification.insert(end.other);
            }
            self.mark_partner(*end);
        }
        if vertex.kind == NodeKind::Relay {
            self.relays.insert(pos);
        }
        self.vertices.insert(pos, vertex);
    }

    fn mark_partner(&mut self, end: WireEnd) {
        if let Some(v) = self.vertices.get(&end.other) {
            self.dirty.insert(Port(end.other, v.kind.port(end.slot)));
        }
    }

    fn remove_vertex(&mut self, pos: BlockPos) {
        if let Some(old) = self.vertices.remove(&pos) {
            self.persistent_dirty = true;
            for port in 0..old.kind.ports() {
                self.dirty.insert(Port(pos, port));
            }
            for end in old.slots.values() {
                if let Some(sources) = self.inbound.get_mut(&end.other) {
                    sources.remove(&pos);
                    if sources.is_empty() {
                        self.inbound.remove(&end.other);
                        if !self.vertices.contains_key(&end.other) {
                            self.verification.remove(&end.other);
                        }
                    }
                }
                self.mark_partner(*end);
            }
            self.relays.remove(&pos);
        }
    }

    pub fn unload(&mut self, pos: BlockPos) {
        if let Some(vertex) = self.vertices.get_mut(&pos) {
            vertex.loaded = false;
        }
    }

    pub fn mark_missing(&mut self, pos: BlockPos) {
        self.missing.insert(pos);
        self.verification.remove(&pos);
        if let Some(sources) = self.inbound.get(&pos) {
            self.dangling.extend(sources);
        }
        self.remove_vertex(pos);
    }

    pub fn set_powered(&mut self, pos: BlockPos, powered: bool) {
        if let Some(v) = self.vertices.get_mut(&pos) {
            self.persistent_dirty |= v.kind == NodeKind::Relay && v.powered != powered;
            v.powered = powered;
        }
    }

    pub fn relay_due(&self, pos: BlockPos) -> Option<i64> {
        self.vertices.get(&pos).and_then(|v| v.relay_due)
    }

    pub fn schedule_relay(&mut self, pos: BlockPos, due: i64) {
        if let Some(v) = self.vertices.get_mut(&pos)
            && v.kind == NodeKind::Relay
            && v.relay_due.is_none()
        {
            v.relay_due = Some(due);
            self.persistent_dirty = true;
        }
    }

    pub fn clear_relay_tick(&mut self, pos: BlockPos) {
        if let Some(v) = self.vertices.get_mut(&pos)
            && v.relay_due.take().is_some()
        {
            self.persistent_dirty = true;
        }
    }

    pub fn connect(
        &mut self,
        a: BlockPos,
        sa: u8,
        b: BlockPos,
        sb: u8,
        wire: WireType,
    ) -> Result<(), ConnectError> {
        let va = self
            .vertices
            .get(&a)
            .filter(|v| v.loaded)
            .ok_or(ConnectError::Invalid)?;
        let vb = self
            .vertices
            .get(&b)
            .filter(|v| v.loaded)
            .ok_or(ConnectError::Invalid)?;
        if a == b {
            return Err(ConnectError::Invalid);
        }
        if sa >= va.kind.count() || sb >= vb.kind.count() {
            return Err(ConnectError::Count);
        }
        if !a.within(b, va.kind.length().min(vb.kind.length())) {
            return Err(ConnectError::Long);
        }
        if va.slots.values().any(|s| s.other == b) || vb.slots.values().any(|s| s.other == a) {
            return Err(ConnectError::Exists);
        }
        if va.slots.contains_key(&sa) || vb.slots.contains_key(&sb) {
            return Err(ConnectError::Count);
        }
        if va.kind == NodeKind::Large
            && vb.kind == NodeKind::Large
            && matches!(wire, WireType::Copper | WireType::Festive)
        {
            return Err(ConnectError::RequiresHighCurrent);
        }
        let (mut va, mut vb) = (va.clone(), vb.clone());
        va.slots.insert(
            sa,
            WireEnd {
                other: b,
                slot: sb,
                wire,
            },
        );
        vb.slots.insert(
            sb,
            WireEnd {
                other: a,
                slot: sa,
                wire,
            },
        );
        self.replace(a, va);
        self.replace(b, vb);
        Ok(())
    }

    pub fn disconnect(&mut self, a: BlockPos, b: BlockPos) -> Result<WireType, ConnectError> {
        let va = self
            .vertices
            .get(&a)
            .filter(|v| v.loaded)
            .ok_or(ConnectError::Invalid)?;
        let vb = self
            .vertices
            .get(&b)
            .filter(|v| v.loaded)
            .ok_or(ConnectError::Invalid)?;
        if a == b {
            return Err(ConnectError::Invalid);
        }
        let (&slot, end) = va
            .slots
            .iter()
            .find(|(_, s)| s.other == b)
            .ok_or(ConnectError::NoConnection)?;
        if !self.reciprocal(a, slot, *end) {
            return Err(ConnectError::NoConnection);
        }
        let end = *end;
        let (mut va, mut vb) = (va.clone(), vb.clone());
        va.slots.remove(&slot);
        vb.slots.remove(&end.slot);
        self.replace(a, va);
        self.replace(b, vb);
        Ok(end.wire)
    }

    fn reciprocal(&self, pos: BlockPos, slot: u8, end: WireEnd) -> bool {
        self.vertices
            .get(&end.other)
            .and_then(|v| v.slots.get(&end.slot))
            .is_some_and(|back| back.other == pos && back.slot == slot)
    }

    /// Candidate positions for verification; unknown/unreadable chunks must
    /// remain unknown rather than being marked missing.
    pub fn unresolved(&self) -> BTreeSet<BlockPos> {
        self.verification.clone()
    }

    /// Round-robin verification avoids permanently starving later positions
    /// when the first batch belongs to chunks which are never loaded.
    pub fn next_unresolved(&mut self, limit: usize) -> Vec<BlockPos> {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut batch = Vec::new();
        if let Some(cursor) = self.verification_cursor {
            batch.extend(
                self.verification
                    .range((Excluded(cursor), Unbounded))
                    .take(limit)
                    .copied(),
            );
            batch.extend(
                self.verification
                    .range(..=cursor)
                    .take(limit.saturating_sub(batch.len()))
                    .copied(),
            );
        } else {
            batch.extend(self.verification.iter().take(limit).copied());
        }
        self.verification_cursor = batch.last().copied();
        batch
    }

    /// Return stale loaded slots for guarded removal by the world adapter.
    /// Unloaded cached slots are removed without dropping an item; their
    /// authoritative block entity is reconciled on its next observation.
    pub fn prune_dangling(&mut self) -> Vec<(BlockPos, u8, WireEnd)> {
        let mut stale = Vec::new();
        for pos in std::mem::take(&mut self.dangling) {
            let Some(v) = self.vertices.get(&pos) else {
                continue;
            };
            for (&slot, &end) in &v.slots {
                if !self.reciprocal(pos, slot, end)
                    && (self.missing.contains(&end.other)
                        || self
                            .vertices
                            .get(&end.other)
                            .is_some_and(|other| other.verified))
                {
                    stale.push((pos, slot, end, v.loaded));
                }
            }
        }
        let mut loaded = Vec::new();
        for (pos, slot, end, is_loaded) in stale {
            if is_loaded {
                loaded.push((pos, slot, end));
                // Until the guarded world write succeeds, keep the candidate.
                self.dangling.insert(pos);
            } else if let Some(mut v) = self.vertices.get(&pos).cloned() {
                v.slots.remove(&slot);
                v.verified = false;
                self.replace(pos, v);
            }
        }
        loaded
    }

    fn exists(&self, port: Port) -> bool {
        self.vertices
            .get(&port.0)
            .is_some_and(|v| port.1 < v.kind.ports())
    }

    fn walk(&self, seed: Port, visited: &mut BTreeSet<Port>) -> BTreeSet<Port> {
        let mut queue = VecDeque::from([seed]);
        let mut component = BTreeSet::new();
        visited.insert(seed);
        while let Some(port) = queue.pop_front() {
            component.insert(port);
            let vertex = &self.vertices[&port.0];
            for (&slot, &end) in &vertex.slots {
                if vertex.kind.port(slot) != port.1 || !self.reciprocal(port.0, slot, end) {
                    continue;
                }
                let next = Port(end.other, self.vertices[&end.other].kind.port(end.slot));
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        component
    }

    /// Rebuild only affected components. Keep unchanged networks (including
    /// demand and counters); splits give both buffers to the largest heir.
    pub fn rebuild(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        let mut seeds = std::mem::take(&mut self.dirty);
        let mut previous: BTreeSet<_> = seeds
            .iter()
            .filter_map(|p| self.by_port.get(p).copied())
            .collect();
        for key in &previous {
            seeds.extend(self.networks[key].members.iter().copied());
        }
        let mut visited = BTreeSet::new();
        let mut components = Vec::new();
        for seed in &seeds {
            if self.exists(*seed) && !visited.contains(seed) {
                components.push(self.walk(*seed, &mut visited));
            }
        }
        for port in &visited {
            if let Some(key) = self.by_port.get(port) {
                previous.insert(*key);
            }
        }
        let mut old = BTreeMap::new();
        for key in previous {
            if let Some(network) = self.networks.remove(&key) {
                for p in &network.members {
                    self.by_port.remove(p);
                }
                old.insert(key, network);
            }
        }
        for component in components {
            let key = *component.first().expect("nonempty component");
            let network = if old.get(&key).is_some_and(|n| n.members == component) {
                old.remove(&key).expect("unchanged network")
            } else {
                EnergyNetwork {
                    members: component,
                    ..Default::default()
                }
            };
            for p in &network.members {
                self.by_port.insert(*p, key);
            }
            self.networks.insert(key, network);
        }
        for (_, network) in old {
            let mut shares = BTreeMap::<Port, usize>::new();
            for p in &network.members {
                if let Some(key) = self.by_port.get(p) {
                    *shares.entry(*key).or_default() += 1;
                }
            }
            // Stable tie-break, since Java HashSet ordering is not specified.
            if let Some((key, _)) = shares
                .into_iter()
                .max_by_key(|(k, n)| (*n, std::cmp::Reverse(*k)))
            {
                self.networks
                    .get_mut(&key)
                    .expect("heir")
                    .restore(network.input, network.output);
            }
        }
    }

    pub fn network_key(&mut self, port: Port) -> Option<Port> {
        self.rebuild();
        self.by_port.get(&port).copied()
    }

    pub fn network(&mut self, port: Port) -> Option<&mut EnergyNetwork> {
        let key = self.network_key(port)?;
        self.networks.get_mut(&key)
    }

    /// A read-only capability quote cannot rebuild or redistribute buffers.
    /// If topology is dirty, wait for the authoritative graph tick.
    pub(crate) fn inspect_network(&self, port: Port) -> Option<(Port, &EnergyNetwork)> {
        if !self.dirty.is_empty() {
            return None;
        }
        let key = *self.by_port.get(&port)?;
        Some((key, self.networks.get(&key)?))
    }

    // Both endpoints belong to this graph. Resolve them here rather than
    // recursively entering the stationary-energy provider under its lock.
    pub fn transfer_between(
        &mut self,
        source: Port,
        target: Port,
        limit: i32,
        demand: bool,
    ) -> i32 {
        let (Some(source), Some(target)) = (self.network_key(source), self.network_key(target))
        else {
            return 0;
        };
        let accepted = self.networks.get_mut(&target).unwrap().push(limit, true);
        let source = self.networks.get_mut(&source).unwrap();
        if demand {
            source.demand(accepted);
        }
        let amount = source.pull(accepted, false);
        self.networks.get_mut(&target).unwrap().push(amount, false)
    }

    pub(crate) fn tick(&mut self, mut relay_authorized: impl FnMut(BlockPos) -> bool) {
        self.rebuild();
        for network in self.networks.values_mut() {
            network.tick();
        }
        for &pos in &self.relays {
            let bridge = self.vertices.get_mut(&pos).expect("relay");
            bridge.throughput = 0;
            if !bridge.powered || !relay_authorized(pos) {
                continue;
            }
            let (Some(&input), Some(&output)) = (
                self.by_port.get(&Port(pos, 0)),
                self.by_port.get(&Port(pos, 1)),
            ) else {
                continue;
            };
            // Exact release order: pull before push (excess can be lost if
            // output is full), and propagate last tick's downstream demand.
            let pulled = self
                .networks
                .get_mut(&input)
                .expect("input")
                .pull(bridge.relay_demand, false);
            let out = self.networks.get_mut(&output).expect("output");
            bridge.throughput = out.push(pulled, false);
            let demand = out.previous_demand();
            bridge.relay_demand = self.networks.get_mut(&input).expect("input").demand(demand);
        }
    }

    pub fn save(&mut self) -> Result<Vec<u8>, fastnbt::error::Error> {
        self.rebuild();
        self.encode(&[])
    }

    /// Serialize proposed buffers without exposing them to the live graph.
    pub(crate) fn encode(
        &self,
        proposals: &[(Port, EnergyNetwork)],
    ) -> Result<Vec<u8>, fastnbt::error::Error> {
        let vertices = self
            .vertices
            .iter()
            .map(|(&pos, v)| SavedVertex {
                pos: pos.packed(),
                kind: if v.kind == NodeKind::Relay {
                    "relay"
                } else {
                    "connector"
                }
                .to_owned(),
                powered: (v.kind == NodeKind::Relay).then_some(i8::from(v.powered)),
                relay_due: v.relay_due,
                slots: v
                    .slots
                    .iter()
                    .map(|(&index, end)| SavedSlot {
                        index: i32::from(index),
                        other: end.other.packed(),
                        other_index: i32::from(end.slot),
                        wire: end.wire as i32,
                    })
                    .collect(),
            })
            .collect();
        let buffers = self
            .networks
            .iter()
            .map(|(key, net)| {
                (
                    key,
                    proposals
                        .iter()
                        .find(|(owner, _)| owner == key)
                        .map_or(net, |(_, next)| next),
                )
            })
            .filter(|(_, n)| n.input > 0 || n.output > 0)
            .map(|(&key, n)| SavedBuffer {
                pos: key.0.packed(),
                port: i32::from(key.1),
                input: n.input,
                output: n.output,
            })
            .collect();
        fastnbt::to_bytes(&SavedGraph {
            version: 1,
            vertices,
            buffers,
        })
    }

    pub fn needs_save(&self) -> bool {
        self.persistent_dirty
            || self
                .networks
                .values()
                .any(|n| n.stored() != n.saved_buffers)
    }

    /// Call only after the host accepts the serialized graph.
    pub fn mark_saved(&mut self) {
        self.persistent_dirty = false;
        for n in self.networks.values_mut() {
            n.saved_buffers = n.stored();
        }
    }

    pub fn load(bytes: &[u8]) -> Result<Self, fastnbt::error::Error> {
        let saved: SavedGraph = fastnbt::from_bytes(bytes)?;
        let mut graph = Self::default();
        for vertex in saved.vertices {
            let kind = match vertex.kind.as_str() {
                "connector" => NodeKind::SavedConnector,
                "relay" => NodeKind::Relay,
                _ => continue,
            };
            let mut v = Vertex::new(kind, vertex.powered.unwrap_or(0) != 0);
            if kind == NodeKind::Relay {
                v.relay_due = vertex.relay_due;
            }
            v.loaded = false;
            v.verified = false;
            for slot in vertex.slots {
                let (Ok(index), Ok(other_index), Some(wire)) = (
                    u8::try_from(slot.index),
                    u8::try_from(slot.other_index),
                    WireType::from_index(slot.wire),
                ) else {
                    continue;
                };
                if index >= kind.count() || other_index >= 8 {
                    continue;
                }
                v.slots.insert(
                    index,
                    WireEnd {
                        other: BlockPos::unpacked(slot.other),
                        slot: other_index,
                        wire,
                    },
                );
            }
            graph.replace(BlockPos::unpacked(vertex.pos), v);
        }
        graph.rebuild();
        for buffer in saved.buffers {
            if let Ok(port) = u8::try_from(buffer.port)
                && let Some(network) = graph.network(Port(BlockPos::unpacked(buffer.pos), port))
            {
                network.restore(buffer.input, buffer.output);
            }
        }
        graph.mark_saved();
        Ok(graph)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SavedGraph {
    version: i32,
    vertices: Vec<SavedVertex>,
    buffers: Vec<SavedBuffer>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SavedVertex {
    pos: i64,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    powered: Option<i8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay_due: Option<i64>,
    slots: Vec<SavedSlot>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SavedSlot {
    index: i32,
    other: i64,
    other_index: i32,
    #[serde(rename = "Type")]
    wire: i32,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SavedBuffer {
    pos: i64,
    port: i32,
    #[serde(rename = "In")]
    input: i32,
    #[serde(rename = "Out")]
    output: i32,
}

#[cfg(test)]
mod light_settlement_tests {
    use super::*;

    #[test]
    fn refused_light_timer_does_not_debit_or_pretend_to_demand() {
        let mut net = EnergyNetwork {
            output: 11,
            ..Default::default()
        };
        assert_eq!(
            net.settle_light(20, |has| {
                assert!(has);
                None::<()>
            }),
            None
        );
        assert_eq!((net.output, net.pulled, net.in_demand), (11, 0, 0));
        assert_eq!(net.settle_light(20, |has| has.then_some(42)), Some(42));
        assert_eq!((net.output, net.pulled, net.in_demand), (0, 11, 1));
    }
}

#[cfg(test)]
mod relay_bridge_authority_tests {
    use super::*;

    fn powered_bridge(position: BlockPos) -> WireGraph {
        let mut graph = WireGraph::default();
        graph.observe(position, Vertex::new(NodeKind::Relay, true), true);
        graph.vertices.get_mut(&position).unwrap().relay_demand = 4;
        graph.network(Port(position, 0)).unwrap().restore(12, 0);
        graph.network(Port(position, 1)).unwrap().demand(20);
        graph
    }

    #[test]
    fn stale_loaded_bridge_cannot_forward_or_consume_a_single_tick() {
        let p = BlockPos(4, 64, 7);
        let mut refused = powered_bridge(p);
        refused.tick(|pos| {
            assert_eq!(pos, p);
            false
        });
        assert_eq!(refused.network(Port(p, 0)).unwrap().stored(), (0, 12));
        assert_eq!(refused.network(Port(p, 1)).unwrap().stored(), (0, 0));
        assert_eq!(refused.vertex(p).unwrap().throughput, 0);

        let mut live = powered_bridge(p);
        live.tick(|pos| pos == p);
        assert_eq!(live.network(Port(p, 0)).unwrap().stored(), (0, 8));
        assert_eq!(live.network(Port(p, 1)).unwrap().stored(), (4, 0));
        assert_eq!(live.vertex(p).unwrap().throughput, 4);
    }
}
