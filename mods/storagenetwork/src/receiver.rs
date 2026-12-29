//! A receiver is a second entry point into a root's network. Only the
//! receiver owns its binding. The loaded index is rebuilt from block events.

use crate::{
    RUNTIME, Runtime, blocks, chunkload, comparator,
    filter::Upgrade,
    picker,
    stack::Stack,
    topology::{self, Error, Network, Role, Segment},
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos,
    abi::MAX_BLOCK_ENTITY_BYTES,
    content::{self, ContentEvent, World, loaded_worlds},
    entities::Entity,
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

pub const ID: &str = crate::release_machine_owners::RECEIVER[0];
// The native persisted receiver has one singleton upgrade, not a stackable bank.
const _: () = assert!(crate::release_layouts::RECEIVER_UPGRADE_LIMIT == 1);
type Compound = HashMap<String, Value>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Address {
    pub dimension: String,
    pub pos: Pos,
}

impl Address {
    pub fn new(dimension: &str, pos: Pos) -> Self {
        Self {
            dimension: dimension.into(),
            pos,
        }
    }

    fn label(&self) -> String {
        let Pos { x, y, z } = self.pos;
        format!("{} ({x}, {y}, {z})", self.dimension)
    }

    fn data(&self) -> Option<Vec<u8>> {
        crate::encode_binding(None, &self.dimension, self.pos)
    }

    pub fn active(&self, api: Runtime) -> bool {
        loaded_worlds::require().is_ok_and(|worlds| {
            worlds.with_world(&self.dimension, |world| {
                crate::is_entry_point(api, world, self.pos, true)
            }) == Some(true)
        })
    }
}

fn stamp(mut item: Stack, master: &Address) -> Option<Vec<u8>> {
    let Value::Compound(parts) = item.key.get_mut("components")? else {
        return None;
    };
    let Value::Compound(custom) = parts
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let data = master.data()?.into_iter().map(|byte| byte as i8).collect();
    custom.insert(
        "moddedmc:data".into(),
        Value::ByteArray(ByteArray::new(data)),
    );
    let label = format!("Bound to {}", master.label());
    if let Value::List(lines) = parts
        .entry("minecraft:lore".into())
        .or_insert_with(|| Value::List(Vec::new()))
    {
        if matches!(lines.first(), Some(Value::String(_))) {
            lines.push(Value::String(label));
        } else if matches!(lines.first(), None | Some(Value::Compound(_))) {
            lines.push(fastnbt::nbt!({"text": label, "color": "aqua", "italic": 0i8}));
        }
    }
    item.with_count(item.count)
}

pub fn bind(ctx: &mut UseBlock<'_>, held: Stack) -> BlockUseResult {
    if picker::binding(&held).is_some() {
        ctx.action_bar("This Network Receiver is already bound");
        return BlockUseResult::Success;
    }
    let Some(dimension) = ctx.world.dimension_id() else {
        return BlockUseResult::Fail;
    };
    let master = Address::new(dimension, ctx.position);
    if stamp(held, &master).is_some_and(|item| ctx.stack.write(&item)) {
        ctx.action_bar(&format!("Network Receiver bound to {}", master.label()));
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub fn placed(event: &mut BlockItemPlaced<'_>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    if !blocks::kind(api.content, event.state).is_some_and(|(def, _)| def.id == ID) {
        return;
    }
    let Some((dimension, pos)) = Stack::parse(event.original)
        .filter(|stack| stack.id == ID)
        .and_then(|stack| picker::binding(&stack))
    else {
        return;
    };
    let Some(snapshot) = event
        .world
        .entity_snapshot(event.position)
        .filter(|s| s.state == event.state)
    else {
        return;
    };
    let Some(mut fields) = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok() else {
        return;
    };
    let Some(master) = crate::encode_binding(None, &dimension, pos)
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return;
    };
    fields.insert("boundMaster".into(), master);
    if !fastnbt::to_bytes(&fields).is_ok_and(|bytes| {
        event
            .world
            .compare_entity(event.position, &snapshot, &bytes)
    }) {
        moddedmc_api::error("storagenetwork: could not save the Network Receiver binding");
    }
}

pub fn master(nbt: &[u8]) -> Option<Address> {
    let fields: Compound = fastnbt::from_bytes(nbt).ok()?;
    let bytes = fastnbt::to_bytes(fields.get("boundMaster")?).ok()?;
    let (dimension, pos) = crate::decode_binding(&bytes)?;
    Some(Address { dimension, pos })
}

pub fn at(api: Runtime, world: World<'_>, pos: Pos) -> Option<Address> {
    let snapshot = world.entity_snapshot(pos)?;
    (blocks::kind(api.content, snapshot.state)?.0.id == ID).then(|| master(&snapshot.nbt))?
}

#[derive(PartialEq, Eq)]
pub struct Panel {
    root: Option<Address>,
    active: bool,
}

impl Panel {
    pub fn read(api: Runtime, nbt: &[u8]) -> Self {
        let root = master(nbt);
        let active = root.as_ref().is_some_and(|root| root.active(api));
        Self { root, active }
    }

    pub fn marker(&self) -> Option<Vec<u8>> {
        let (key, text) = match (&self.root, self.active) {
            (None, _) => ("unbound", "Unbound"),
            (_, true) => ("active", "Active"),
            (_, false) => ("dormant", "Dormant (Root unloaded)"),
        };
        let mut state = Compound::from([(key.into(), Value::String(text.into()))]);
        let mut name = text.to_owned();
        if let Some(root) = &self.root {
            let Pos { x, y, z } = root.pos;
            let address = format!("[{x}, {y}, {z}, {}]", root.dimension);
            name = format!("{text} {address}");
            state.insert("address".into(), Value::String(address));
        }
        // Without the optional screen art the stock menu shows the same information on hover.
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {
                "minecraft:custom_name": name,
                "minecraft:custom_data": {"moddedmc:screen_state": Value::Compound(state)}
            }
        }))
        .ok()
    }
}

pub fn accepts(raw: &[u8]) -> bool {
    Stack::parse(raw).is_some_and(|s| {
        s.count == u32::from(crate::release_layouts::RECEIVER_UPGRADE_LIMIT)
            && s.id == Upgrade::Chunkload.id()
    })
}

pub fn upgrade(nbt: &[u8]) -> Option<Option<Vec<u8>>> {
    let fields: Compound = fastnbt::from_bytes(nbt).ok()?;
    let Some(saved) = fields.get("upgrades") else {
        return Some(None);
    };
    let bytes = fastnbt::to_bytes(saved).ok()?;
    accepts(&bytes).then_some(Some(bytes))
}

pub fn set_upgrade(nbt: &[u8], stack: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut fields: Compound = fastnbt::from_bytes(nbt).ok()?;
    if let Some(raw) = stack {
        if !accepts(raw) {
            return None;
        }
        fields.insert("upgrades".into(), fastnbt::from_bytes(raw).ok()?);
    } else {
        fields.remove("upgrades");
    }
    let result = fastnbt::to_bytes(&fields).ok()?;
    (result.len() <= MAX_BLOCK_ENTITY_BYTES).then_some(result)
}

pub fn changed(world: World<'_>, pos: Pos) {
    if let Some(api) = RUNTIME.get() {
        chunkload::refresh(*api, world, pos);
    }
}

pub fn silk_touch(player: Entity<'_>) -> bool {
    let Some(item) = player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_stack(slot))
        .and_then(|raw| Stack::parse(&raw))
    else {
        return false;
    };
    let Some(Value::Compound(components)) = item.key.get("components") else {
        return false;
    };
    let Some(Value::Compound(levels)) = components.get("minecraft:enchantments") else {
        return false;
    };
    matches!(levels.get("minecraft:silk_touch"), Some(Value::Int(1..)))
}

pub fn stamped_drop(master: &Address) -> Option<Vec<u8>> {
    stamp(Stack::parse(&crate::indicator(ID)?)?, master)
}

#[derive(Default)]
struct Receivers {
    by_master: HashMap<Address, HashSet<Address>>,
    bound: HashMap<Address, Address>,
    pending: HashMap<String, HashSet<Pos>>,
}

impl Receivers {
    fn detach(&mut self, site: &Address) -> Option<Address> {
        let root = self.bound.remove(site)?;
        if let Some(sites) = self.by_master.get_mut(&root) {
            sites.remove(site);
            if sites.is_empty() {
                self.by_master.remove(&root);
            }
        }
        Some(root)
    }

    fn attach(&mut self, site: Address, root: Address) {
        self.detach(&site);
        self.by_master
            .entry(root.clone())
            .or_default()
            .insert(site.clone());
        self.bound.insert(site, root);
    }
}

static INDEX: LazyLock<Mutex<Receivers>> = LazyLock::new(|| Mutex::new(Receivers::default()));

/// A newly loaded Receiver can still be waiting for its first binding scan.
/// Until then an apparent lack of space is not enough to discard an item.
pub fn bindings_settled() -> bool {
    INDEX
        .lock()
        .is_ok_and(|index| index.pending.values().all(HashSet::is_empty))
}

fn seeds(root: &Address) -> Vec<Address> {
    let mut sites = INDEX
        .lock()
        .ok()
        .and_then(|index| {
            index
                .by_master
                .get(root)
                .map(|group| group.iter().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    sites.sort_by(|a, b| {
        a.dimension
            .cmp(&b.dimension)
            .then_with(|| (a.pos.x, a.pos.y, a.pos.z).cmp(&(b.pos.x, b.pos.y, b.pos.z)))
    });
    sites
}

pub fn tick(api: Runtime, world: World<'_>, refresh: bool, events: &[ContentEvent]) {
    if events.is_empty() && !refresh {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut changed = HashSet::new();
    let due = {
        let Ok(mut index) = INDEX.lock() else { return };
        for event in events {
            if event.reason == content::NEIGHBOR_CHANGED {
                continue;
            }
            let receiver =
                |state| blocks::kind(api.content, state).is_some_and(|(def, _)| def.id == ID);
            let loaded = event.reason != content::UNLOADED && receiver(event.state);
            if !loaded && !receiver(event.previous) {
                continue;
            }
            let site = Address::new(dimension, event.position);
            if let Some(old) = index.detach(&site) {
                changed.insert(old);
            }
            if loaded {
                index
                    .pending
                    .entry(dimension.into())
                    .or_default()
                    .insert(event.position);
            } else if let Some(positions) = index.pending.get_mut(dimension) {
                positions.remove(&event.position);
            }
        }
        refresh.then(|| index.pending.remove(dimension)).flatten()
    };
    for pos in due.into_iter().flatten() {
        if let Some(root) = at(api, world, pos)
            && let Ok(mut index) = INDEX.lock()
        {
            index.attach(Address::new(dimension, pos), root.clone());
            changed.insert(root);
        }
    }
    for root in changed {
        comparator::mark_root(&root);
    }
}

fn walk(
    api: Runtime,
    world: World<'_>,
    graph: &mut Segment,
    site: Pos,
    budget: &mut usize,
) -> Result<(), Error> {
    let mut probed = HashMap::<Pos, Option<topology::Node>>::new();
    let mut missing = [site; 6];
    let mut states = [content::UNLOADED_STATE; 6];
    topology::extend_batched(
        graph,
        |positions, out| {
            out.clear();
            let mut miss_len = 0usize;
            for &pos in positions {
                if !probed.contains_key(&pos) {
                    missing[miss_len] = pos;
                    miss_len += 1;
                }
            }
            if miss_len > 0 {
                if world.read(&missing[..miss_len], &mut states[..miss_len]) {
                    for (&pos, &state) in missing[..miss_len].iter().zip(&states[..miss_len]) {
                        probed.insert(pos, blocks::node(api.content, state));
                    }
                } else {
                    for &pos in &missing[..miss_len] {
                        probed.insert(pos, None);
                    }
                }
            }
            for &pos in positions {
                out.push(probed.get(&pos).copied().flatten());
            }
        },
        site,
        budget,
    )
}

/// Every loaded receiver seeds a walk from the master. Probe the live
/// attachment before use, including when the cached reverse link is stale.
pub fn graph(
    api: Runtime,
    world: World<'_>,
    origin: Pos,
    foreign_links: bool,
) -> Result<Network, Error> {
    let dimension = world.dimension_id().ok_or(Error::MissingTerminal)?;
    let mut budget = topology::MAX_NODES;
    let mut local = Segment::default();
    walk(api, world, &mut local, origin, &mut budget)?;
    let mut roots = HashSet::new();
    let mut receivers = Vec::new();
    for (&pos, node) in &local.nodes {
        match node.role {
            Role::Root => {
                roots.insert(Address::new(dimension, pos));
            }
            Role::Receiver => {
                if let Some(root) = at(api, world, pos)
                    && root.active(api)
                {
                    roots.insert(root);
                    receivers.push(pos);
                }
            }
            _ => {}
        }
    }
    if roots.len() > 1 {
        return Err(Error::MultipleRoots);
    }
    let root = roots.into_iter().next().ok_or(Error::MissingRoot)?;
    let mut by_dimension: BTreeMap<String, Vec<Pos>> = BTreeMap::new();
    if !local.nodes.contains_key(&root.pos) || root.dimension != dimension {
        by_dimension
            .entry(root.dimension.clone())
            .or_default()
            .push(root.pos);
    }
    let mut registered =
        receivers.is_empty() || root.dimension == dimension && local.nodes.contains_key(&root.pos);
    for seed in seeds(&root) {
        if seed.dimension == dimension && local.nodes.contains_key(&seed.pos) {
            registered |= receivers.contains(&seed.pos);
            continue;
        }
        by_dimension
            .entry(seed.dimension)
            .or_default()
            .push(seed.pos);
    }
    if !registered {
        return Err(Error::MissingRoot);
    }
    let mut remote = BTreeMap::new();
    for (name, sites) in by_dimension {
        let mut extend = |target: World<'_>, segment: &mut Segment| -> Result<(), Error> {
            for &pos in &sites {
                if name == root.dimension && pos == root.pos {
                    if !crate::is_entry_point(api, target, pos, true) {
                        return Err(Error::MissingRoot);
                    }
                } else if at(api, target, pos).as_ref() != Some(&root) {
                    continue;
                }
                walk(api, target, segment, pos, &mut budget)?;
            }
            // Never expose a second network via an adjacent bound cable.
            if segment.nodes.iter().any(|(pos, node)| match node.role {
                Role::Root => *pos != root.pos || name != root.dimension,
                Role::Receiver => {
                    at(api, target, *pos).is_some_and(|bound| bound != root && bound.active(api))
                }
                _ => false,
            }) {
                return Err(Error::MultipleRoots);
            }
            Ok(())
        };
        if name == dimension {
            extend(world, &mut local)?;
        } else {
            let mut segment = Segment::default();
            let Some(result) = loaded_worlds::require().ok().and_then(|worlds| {
                worlds.with_world(&name, |target| {
                    extend(target, &mut segment)?;
                    crate::connect(api, target, &mut segment, foreign_links);
                    Ok::<_, Error>(())
                })
            }) else {
                if name == root.dimension {
                    return Err(Error::MissingRoot);
                }
                local.missing_link = true;
                continue;
            };
            result?;
            if !segment.nodes.is_empty() {
                remote.insert(name, segment);
            }
        }
    }
    crate::connect(api, world, &mut local, false);
    Ok(Network {
        origin: dimension.into(),
        root,
        local,
        remote,
    })
}

#[test]
fn released_receiver_upgrade_limit_preserves_singleton_acceptance() -> Result<(), &'static str> {
    let raw = crate::indicator(Upgrade::Chunkload.id()).ok_or("chunkload item")?;
    let stack = Stack::parse(&raw).ok_or("chunkload stack")?;
    let doubled = stack.with_count(2).ok_or("two chunkload items")?;
    let wrong = crate::indicator("storagenetwork:stack_upgrade").ok_or("other upgrade")?;
    assert!(accepts(&raw));
    assert!(!accepts(&doubled));
    assert!(!accepts(&wrong));
    Ok(())
}
