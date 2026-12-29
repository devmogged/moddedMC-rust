//! Create stock frequencies, live inventory summaries and addressed requests.
//! Links contribute from all loaded dimensions without forcing chunk loads.
mod keeper_hat;
use crate::{
    CONTENT, DIRECTIONS, StateIds,
    belt_inventory::{count, with_count},
    belt_tunnel::{read, shift},
    directed_detector::orientation,
    filtering::{Compound, compound, same_item},
    logistics_categories::{self as categories, Categories, UNSORTED},
    logistics_network as network, logistics_packager as packager,
    processing_recipes::item_id,
};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement,
        ShapeBox, State, World,
    },
    entities::{ENTITY_LIVING, Entity},
    interaction::{
        BlockUseResult, ItemUse, ItemUsePhase, ItemUseResult, PreUseRay, UseBlock, UseMob,
        UseResult,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(crate) const LINK: &str = "create:stock_link";
pub(crate) const TICKER: &str = "create:stock_ticker";
pub(crate) const REQUESTER: &str = "create:redstone_requester";
const BLOCKS: [&str; 3] = [LINK, TICKER, REQUESTER];
const PREFIX: &str = "create:stock/";
use network::{Frequency, Location};
type Loaded = HashMap<usize, HashSet<Pos>>;
static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
static HAS_LOADED: AtomicBool = AtomicBool::new(false);
static STATES: OnceLock<HashMap<u32, StockState>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StockState {
    block: &'static str,
    facing: u8,
    face: u8,
    powered: bool,
    wet: bool,
}
impl StockState {
    fn variants(block: &'static str) -> Vec<Self> {
        let mut variants = Vec::new();
        for facing in 2..6 {
            for face in 0..3 {
                for powered in [false, true] {
                    for wet in [false, true] {
                        if block == TICKER && (face != 0 || powered || wet)
                            || block == REQUESTER
                                && (face != 0 || wet || facing == 3 || facing == 5)
                        {
                            continue;
                        }
                        variants.push(Self {
                            block,
                            facing,
                            face,
                            powered,
                            wet,
                        });
                    }
                }
            }
        }
        variants
    }
    fn properties(self) -> String {
        match self.block {
            LINK => format!(
                "face={},facing={},powered={},waterlogged={}",
                ["floor", "ceiling", "wall"][usize::from(self.face)],
                DIRECTIONS[usize::from(self.facing)],
                self.powered,
                self.wet
            ),
            TICKER => format!("facing={}", DIRECTIONS[usize::from(self.facing)]),
            _ => format!(
                "axis={},powered={}",
                if self.facing < 4 { "z" } else { "x" },
                self.powered
            ),
        }
    }
    fn selector(self) -> String {
        format!("{}[{}]", self.block, self.properties())
    }
    fn id(self) -> Option<u32> {
        CONTENT.get()?.state(&self.selector())
    }
    fn outward(self) -> u8 {
        match self.face {
            0 => 1,
            1 => 0,
            _ => self.facing,
        }
    }
    fn model(self) -> String {
        let powered = if self.powered { "_powered" } else { "" };
        match self.block {
            LINK => format!(
                "create:block/stock_link/block_{}{powered}",
                if self.face == 2 {
                    "horizontal"
                } else {
                    "vertical"
                }
            ),
            TICKER => "create:block/stock_ticker".into(),
            _ => format!("create:block/redstone_requester/block{powered}"),
        }
    }
    fn rotation(self) -> [f32; 4] {
        match self.block {
            LINK => orientation(
                if self.face == 1 { 180 } else { 0 },
                [0, 0, 180, 0, 90, 270][usize::from(self.facing)],
            ),
            TICKER => orientation(0, [0, 0, 0, 180, 270, 90][usize::from(self.facing)]),
            _ => orientation(0, if self.facing < 4 { 0 } else { 90 }),
        }
    }
    fn shape(self) -> Vec<ShapeBox> {
        if self.block == TICKER {
            return vec![
                ShapeBox {
                    min: [1, 0, 1],
                    max: [15, 4, 15],
                },
                ShapeBox {
                    min: [2, 0, 2],
                    max: [14, 16, 14],
                },
            ];
        }
        if self.block != LINK {
            return vec![ShapeBox {
                min: [0, 0, 0],
                max: [16, 16, 16],
            }];
        }
        let (min, max) = match self.outward() {
            0 => ([1, 11, 1], [15, 16, 15]),
            1 => ([1, 0, 1], [15, 5, 15]),
            2 => ([1, 1, 11], [15, 15, 16]),
            3 => ([1, 1, 0], [15, 15, 5]),
            4 => ([11, 1, 1], [16, 15, 15]),
            _ => ([0, 1, 1], [5, 15, 15]),
        };
        vec![ShapeBox { min, max }]
    }
}
fn state(id: u32) -> Option<StockState> {
    STATES.get()?.get(&id).copied()
}
pub(crate) fn is_ticker(id: u32) -> bool {
    state(id).is_some_and(|s| s.block == TICKER)
}
fn entity_id(block: &str) -> &str {
    if block == LINK {
        "create:packager_link"
    } else if block == crate::logistics_factory::ID {
        "create:factory_panel"
    } else {
        block
    }
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for block in BLOCKS {
        let variants: Vec<_> = StockState::variants(block)
            .into_iter()
            .map(|s| (s, s.properties(), s.model(), s.shape()))
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(s, props, model, shape)| State {
                properties: props,
                physical: "minecraft:iron_block",
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                orientation: s.rotation(),
                shape,
            })
            .collect();
        let model = format!("create:item/{}", block.trim_start_matches("create:"));
        content.add_block(
            registry,
            &Block {
                id: block,
                display_name: match block {
                    LINK => "Stock Link",
                    TICKER => "Stock Ticker",
                    _ => "Redstone Requester",
                },
                entity: entity_id(block),
                item_model: &model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            block,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: None,
                map_color: None,
            },
        )?;
    }
    Ok(())
}
pub(crate) fn add_states(content: Content, ids: &mut StateIds) {
    let mut map = HashMap::new();
    for block in BLOCKS {
        for s in StockState::variants(block) {
            ids.add(content, block, &s.properties(), None);
            if let Some(id) = s.id() {
                map.insert(id, s);
            }
        }
    }
    let _ = STATES.set(map);
}
fn power(world: World<'_>, pos: Pos, s: StockState) -> u8 {
    (0..6)
        .filter(|&d| s.block != LINK || d ^ 1 != s.outward())
        .map(|d| world.signal(shift(pos, d), d))
        .max()
        .unwrap_or(0)
}
pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let mut s = state(args.state)?;
    let look = crate::nearest_looking_direction(args.yaw, 0.);
    s.facing = look ^ 1;
    if s.block == LINK {
        let outward = args.face ^ 1;
        s.face = match outward {
            0 => 1,
            1 => 0,
            _ => 2,
        };
        if s.face == 2 {
            s.facing = outward;
        } else if s.face == 1 {
            s.facing ^= 1;
        }
        s.wet = crate::states()?.wet(read(args.world, args.position));
        s.powered = power(args.world, args.position, s) > 0;
    } else if s.block == TICKER {
        if args.sneak {
            s.facing ^= 1;
        }
    } else {
        s.facing = if look < 4 { 2 } else { 4 };
        s.powered = args.world.has_neighbor_signal(args.position);
    }
    s.id()
}
pub(crate) fn uuid() -> Frequency {
    let mut a = RandomState::new().build_hasher();
    let mut b = RandomState::new().build_hasher();
    a.write_u64(NONCE.load(Ordering::Relaxed));
    b.write_u64(NONCE.fetch_add(1, Ordering::Relaxed));
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.finish().to_be_bytes());
    bytes[8..].copy_from_slice(&b.finish().to_be_bytes());
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    std::array::from_fn(|i| {
        i32::from_be_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("four bytes"))
    })
}
pub(crate) fn order_id() -> i32 {
    loop {
        let id = uuid()[0];
        if id != -1 {
            return id;
        }
    }
}
pub(crate) fn uuid_field(fields: &Compound, name: &str) -> Option<Frequency> {
    let Value::IntArray(freq) = fields.get(name)? else {
        return None;
    };
    let freq: Frequency = (&freq[..]).try_into().ok()?;
    (freq != [0; 4]).then_some(freq)
}
pub(crate) fn frequency(fields: &Compound) -> Option<Frequency> {
    uuid_field(fields, "Freq")
}
pub(crate) fn set_freq(fields: &mut Compound, freq: Frequency) {
    fields.insert("Freq".into(), Value::IntArray(IntArray::new(freq.to_vec())));
}
fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, StockState, Compound)> {
    let before = world.entity_snapshot(pos)?;
    let s = state(before.state)?;
    let fields = fastnbt::from_bytes(&before.nbt).ok()?;
    Some((before, s, fields))
}
fn save(world: World<'_>, pos: Pos, before: &EntitySnapshot, fields: &Compound) -> bool {
    fastnbt::to_bytes(fields)
        .is_ok_and(|bytes| bytes.len() <= 60_000 && world.compare_entity(pos, before, &bytes))
}
fn initialized(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, StockState, Compound)> {
    let (before, s, mut fields) = snapshot(world, pos)?;
    if frequency(&fields).is_some() {
        return Some((before, s, fields));
    }
    set_freq(&mut fields, uuid());
    if !save(world, pos, &before, &fields) {
        return None;
    }
    snapshot(world, pos)
}
pub(crate) fn has_link(world: World<'_>, pos: Pos) -> bool {
    (0..6).any(|d| {
        state(read(world, shift(pos, d))).is_some_and(|s| s.block == LINK && s.outward() == d)
    })
}

type StockSample = Vec<(Value, i32)>;
type MonitorCache = HashMap<(usize, Frequency), std::sync::Arc<StockSample>>;
static MONITOR_SUMMARIES: LazyLock<Mutex<MonitorCache>> = LazyLock::new(Mutex::default);
static HAS_MONITOR_SUMMARIES: AtomicBool = AtomicBool::new(false);

fn invalidate_summaries() {
    if !HAS_MONITOR_SUMMARIES.swap(false, Ordering::AcqRel) {
        return;
    }
    MONITOR_SUMMARIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}
struct Observation {
    items: StockSample,
    sources: HashSet<Pos>,
}
type InventoryIdentity = (Pos, Option<Pos>);
#[derive(Default)]
struct Observations {
    inventories: HashMap<(usize, InventoryIdentity), Observation>,
    sources: HashMap<(usize, Pos), InventoryIdentity>,
}
impl Observations {
    fn forget_source(&mut self, world: usize, pos: Pos) {
        if let Some(identity) = self.sources.remove(&(world, pos))
            && let Some(observation) = self.inventories.get_mut(&(world, identity))
        {
            observation.sources.remove(&pos);
            if observation.sources.is_empty() {
                self.inventories.remove(&(world, identity));
            }
        }
    }

    fn observe(
        &mut self,
        world: usize,
        pos: Pos,
        identity: InventoryIdentity,
        items: StockSample,
    ) -> Option<StockSample> {
        if self.sources.get(&(world, pos)) != Some(&identity) {
            self.forget_source(world, pos);
            self.sources.insert((world, pos), identity);
        }
        match self.inventories.entry((world, identity)) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Observation {
                    items,
                    sources: HashSet::from([pos]),
                });
                None
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let observation = entry.get_mut();
                observation.sources.insert(pos);
                Some(std::mem::replace(&mut observation.items, items))
            }
        }
    }

    fn forget_inventory(&mut self, world: usize, identity: InventoryIdentity) {
        if let Some(observation) = self.inventories.remove(&(world, identity)) {
            for pos in observation.sources {
                self.sources.remove(&(world, pos));
            }
        }
    }
}
static OBSERVATIONS: LazyLock<Mutex<Observations>> = LazyLock::new(Mutex::default);

fn accumulate(totals: &mut StockSample, item: &Value, amount: i32) {
    if let Some((_, n)) = totals
        .iter_mut()
        .find(|(sample, _)| same_item(sample, item, true))
    {
        *n = n.saturating_add(amount);
    } else {
        totals.push((with_count(item, 1), amount));
    }
}

pub(crate) fn sample_packager(world: World<'_>, pos: Pos) -> Option<StockSample> {
    let Some((identity, inventory)) = packager::stock_identity(world, pos)
        .and_then(|identity| Some((identity, packager::stock_items(world, pos)?)))
    else {
        OBSERVATIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_source(world.id(), pos);
        return None;
    };
    let mut items = Vec::new();
    for item in inventory {
        accumulate(&mut items, &item, count(&item));
    }
    let old = OBSERVATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .observe(world.id(), pos, identity, items.clone());
    if old.as_ref() != Some(&items) {
        invalidate_summaries();
    }
    if let Some(old) = old.filter(|o| *o != items) {
        // Every adjacent packager sees the same underlying inventory. Credit
        // each distinct global network once, and each local restocker once.
        let mut packagers = HashSet::new();
        for half in std::iter::once(identity.0).chain(identity.1) {
            for d in 0..6 {
                let p = shift(half, d);
                if packager::is_packager(read(world, p))
                    && packager::stock_identity(world, p) == Some(identity)
                {
                    packagers.insert(p);
                }
            }
        }
        let mut frequencies = HashSet::new();
        for &p in &packagers {
            for d in 0..6 {
                if let Some((_, s, fields)) = snapshot(world, shift(p, d))
                    && s.block == LINK
                    && s.outward() == d
                    && let Some(freq) = frequency(&fields)
                {
                    frequencies.insert(freq);
                }
            }
        }
        for (item, amount) in &items {
            let previous = old
                .iter()
                .find(|(sample, _)| same_item(sample, item, true))
                .map_or(0, |(_, n)| *n);
            let arrived = amount.saturating_sub(previous);
            if arrived > 0 {
                for &freq in &frequencies {
                    network::arrived(world, freq, item, arrived);
                }
                for &p in &packagers {
                    crate::logistics_factory::arrived(world, p, item, arrived);
                }
            }
        }
    }
    Some(items)
}
fn loaded_positions(world: World<'_>) -> Vec<Pos> {
    if !HAS_LOADED.load(Ordering::Acquire) {
        return Vec::new();
    }
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|worlds| worlds.get(&world.id()))
        .map(|s| s.iter().copied().collect())
        .unwrap_or_default()
}
pub(crate) fn unavailable_links(world: World<'_>, freq: Frequency) -> Option<usize> {
    Some(
        network::links(world, freq)?
            .into_iter()
            .filter(|link| {
                !link
                    .visit(world, |world, pos| {
                        snapshot(world, pos).is_some_and(|(_, s, fields)| {
                            s.block == LINK && frequency(&fields) == Some(freq)
                        })
                    })
                    .unwrap_or(false)
            })
            .count(),
    )
}
pub(crate) fn sources(world: World<'_>, freq: Frequency) -> Vec<Location> {
    // Include live local links before their first saved membership reconciliation.
    let mut links: HashSet<_> = network::links(world, freq)
        .unwrap_or_default()
        .into_iter()
        .collect();
    links.extend(
        loaded_positions(world)
            .into_iter()
            .filter_map(|pos| Location::local(world, pos)),
    );
    let mut candidates = Vec::new();
    for link in links {
        if let Some(Some((power, pos, identity))) = link.visit(world, |world, pos| {
            let (_, s, fields) = snapshot(world, pos)?;
            if s.block != LINK || frequency(&fields) != Some(freq) {
                return None;
            }
            let power = power(world, pos, s);
            let target = shift(pos, s.outward() ^ 1);
            (power < 15).then_some((power, target, packager::stock_identity(world, target)?))
        }) {
            candidates.push((power, link.at(pos), identity));
        }
    }
    candidates.sort_unstable_by(|(power_a, a, _), (power_b, b, _)| {
        (power_a, &a.dimension, a.pos.x, a.pos.y, a.pos.z).cmp(&(
            power_b,
            &b.dimension,
            b.pos.x,
            b.pos.y,
            b.pos.z,
        ))
    });
    let mut targets = HashSet::new();
    candidates
        .into_iter()
        .filter_map(|(_, source, identity)| {
            targets
                .insert((source.dimension.clone(), identity))
                .then_some(source)
        })
        .collect()
}
pub(crate) fn summary(world: World<'_>, freq: Frequency) -> Vec<(Value, i32)> {
    let mut totals: Vec<(Value, i32)> = Vec::new();
    for source in sources(world, freq) {
        for (item, n) in source
            .visit(world, sample_packager)
            .flatten()
            .unwrap_or_default()
        {
            accumulate(&mut totals, &item, n);
        }
    }
    totals.sort_by_key(|(item, n)| {
        (
            std::cmp::Reverse(*n),
            item_id(item).unwrap_or("").to_owned(),
        )
    });
    totals
}
/// Factory panels share an accurate summary within a tick; stock requests
/// still plan against the live inventory, and observed mutations invalidate it.
pub(crate) fn monitor_summary(world: World<'_>, freq: Frequency) -> std::sync::Arc<StockSample> {
    let key = (world.id(), freq);
    if let Some(value) = MONITOR_SUMMARIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .cloned()
    {
        return value;
    }
    let value = std::sync::Arc::new(summary(world, freq));
    MONITOR_SUMMARIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, value.clone());
    HAS_MONITOR_SUMMARIES.store(true, Ordering::Release);
    value
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) item_stack: Value,
    pub(crate) count: i32,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Entries {
    pub(crate) entries: Vec<Entry>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Order {
    pub(crate) ordered_stacks: Entries,
    #[serde(default)]
    pub(crate) ordered_crafts: Vec<Value>,
}
fn decode_order(value: &Value) -> Option<Order> {
    let bytes = fastnbt::to_bytes(value).ok()?;
    fastnbt::from_bytes(&bytes).ok().or_else(|| {
        Some(Order {
            ordered_stacks: fastnbt::from_bytes(&bytes).ok()?,
            ordered_crafts: Vec::new(),
        })
    })
}
pub(crate) fn issue(
    world: World<'_>,
    freq: Frequency,
    order: &Order,
    address: &str,
    partial: bool,
    limit: usize,
) -> bool {
    issue_with(
        world,
        freq,
        order,
        address,
        partial,
        limit,
        (|| true, || {}),
    )
}

pub(crate) fn issue_authorized(
    world: World<'_>,
    freq: Frequency,
    order: &Order,
    address: &str,
    authorize: impl FnOnce() -> bool,
    compensate: impl FnOnce(),
) -> bool {
    issue_with(
        world,
        freq,
        order,
        address,
        false,
        50,
        (authorize, compensate),
    )
}

fn issue_with(
    world: World<'_>,
    freq: Frequency,
    order: &Order,
    address: &str,
    partial: bool,
    limit: usize,
    (authorize, compensate): (impl FnOnce() -> bool, impl FnOnce()),
) -> bool {
    let requests: Vec<_> = order
        .ordered_stacks
        .entries
        .iter()
        .map(|entry| (entry.item_stack.clone(), entry.count))
        .collect();
    let Ok(bytes) = fastnbt::to_bytes(order) else {
        return false;
    };
    let Ok(context) = fastnbt::from_bytes(&bytes) else {
        return false;
    };
    let id = order_id();
    packager::request_stock_authorized(
        world,
        &sources(world, freq),
        packager::StockRequest {
            items: &requests,
            address,
            order_id: id,
            order_context: &context,
            allow_partial: partial,
            queue_limit: limit,
        },
        authorize,
        compensate,
    )
}
fn text_field<'a>(fields: &'a Compound, key: &str) -> &'a str {
    if let Some(Value::String(value)) = fields.get(key) {
        value
    } else {
        ""
    }
}
fn bool_field(fields: &Compound, key: &str) -> bool {
    matches!(fields.get(key), Some(Value::Byte(1)))
}

pub(crate) fn logistics_comparator(world: World<'_>, pos: Pos, state_id: u32) -> u8 {
    if crate::logistics_packager::is_package_machine(state_id) {
        return crate::logistics_packager::comparator(world, pos, state_id);
    }
    if crate::logistics_port::is_port(state_id) {
        return crate::logistics_port::comparator(world, pos, state_id);
    }
    if !state(state_id).is_some_and(|s| s.block == REQUESTER) {
        return 0;
    }
    snapshot(world, pos)
        .filter(|(before, _, _)| before.state == state_id)
        .map_or(0, |(_, _, fields)| {
            15 * u8::from(bool_field(&fields, "Success"))
        })
}
pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    keeper_hat::tick(world, time, events);
    packager::retry_stock_refunds(world);
    invalidate_summaries();
    if !events.is_empty() {
        let mut observations = OBSERVATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !observations.sources.is_empty() {
            for e in events {
                // The release's cached inventory summary lives on a loaded
                // Packager. Losing the last live observer ends its continuity.
                if e.reason == content::UNLOADED
                    || e.reason == content::LOADED
                    || !packager::is_packager(e.state)
                {
                    observations.forget_source(world.id(), e.position);
                }
            }
        }
        if !observations.inventories.is_empty() {
            let changed: HashSet<Pos> = events
                .iter()
                .filter(|e| {
                    e.reason == content::UNLOADED
                        || (e.reason == content::STATE_CHANGED && e.previous != e.state)
                })
                .map(|e| e.position)
                .collect();
            if !changed.is_empty() {
                let invalidated: Vec<_> = observations
                    .inventories
                    .keys()
                    .filter(|&&(id, (pos, other))| {
                        id == world.id()
                            && (changed.contains(&pos)
                                || other.is_some_and(|p| changed.contains(&p)))
                    })
                    .copied()
                    .collect();
                for (id, identity) in invalidated {
                    observations.forget_inventory(id, identity);
                }
            }
        }
    }
    if events.is_empty() && !HAS_LOADED.load(Ordering::Acquire) {
        return;
    }
    let positions = {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let worlds = loaded.get_or_insert_with(HashMap::new);
        let world_id = world.id();
        let list = if let Some(positions) = worlds.get_mut(&world_id) {
            for event in events {
                if event.reason == content::UNLOADED || state(event.state).is_none() {
                    positions.remove(&event.position);
                } else {
                    positions.insert(event.position);
                }
            }
            if positions.is_empty() {
                worlds.remove(&world_id);
                Vec::new()
            } else {
                positions.iter().copied().collect::<Vec<_>>()
            }
        } else if events.is_empty() {
            HAS_LOADED.store(!worlds.is_empty(), Ordering::Release);
            return;
        } else {
            let mut added = HashSet::new();
            for event in events {
                if event.reason != content::UNLOADED && state(event.state).is_some() {
                    added.insert(event.position);
                }
            }
            if added.is_empty() {
                Vec::new()
            } else {
                let list = added.iter().copied().collect::<Vec<_>>();
                worlds.insert(world_id, added);
                list
            }
        };
        HAS_LOADED.store(!worlds.is_empty(), Ordering::Release);
        if list.is_empty() && events.is_empty() {
            return;
        }
        list
    };
    let sync = time.is_multiple_of(20)
        || events.iter().any(|e| {
            state(e.state).is_some_and(|s| s.block == LINK) && e.reason != content::UNLOADED
        });
    let mut observed = Vec::new();
    let removed: Vec<_> = events
        .iter()
        .filter(|e| {
            e.reason != content::UNLOADED
                && state(e.previous).is_some_and(|s| s.block == LINK)
                && !state(e.state).is_some_and(|s| s.block == LINK)
        })
        .map(|e| e.position)
        .collect();
    let mut sampled = HashSet::new();
    for pos in positions {
        let Some((before, mut s, mut fields)) = initialized(world, pos) else {
            continue;
        };
        if s.block == TICKER {
            continue;
        }
        let actual = if s.block == LINK {
            power(world, pos, s)
        } else {
            u8::from(world.has_neighbor_signal(pos)) * 15
        };
        if s.block == LINK {
            if sync {
                sampled.insert(shift(pos, s.outward() ^ 1));
            }
            if sync && let Some(freq) = frequency(&fields) {
                observed.push((pos, freq, uuid_field(&fields, "PlacedBy")));
            }
            if fields.get("Power") != Some(&Value::Int(i32::from(actual))) {
                fields.insert("Power".into(), Value::Int(i32::from(actual)));
                let _ = save(world, pos, &before, &fields);
            }
        } else {
            let powered = actual > 0;
            if powered != bool_field(&fields, "Powered") {
                let success = powered
                    && fields
                        .get("EncodedRequest")
                        .and_then(decode_order)
                        .is_some_and(|order| {
                            frequency(&fields).is_some_and(|freq| {
                                issue(
                                    world,
                                    freq,
                                    &order,
                                    text_field(&fields, "EncodedAddress"),
                                    bool_field(&fields, "AllowPartial"),
                                    20,
                                )
                            })
                        });
                let output_changed = success != bool_field(&fields, "Success");
                fields.insert("Success".into(), Value::Byte(i8::from(success)));
                fields.insert("Powered".into(), Value::Byte(i8::from(powered)));
                if save(world, pos, &before, &fields) && output_changed {
                    let _ = world.update_comparator_output(pos);
                }
            }
        }
        if s.powered != (actual > 0) {
            s.powered = actual > 0;
            if let Some(id) = s.id() {
                world.write(&[BlockUpdate {
                    position: pos,
                    state: id,
                    flags: content::UPDATE_CLIENTS,
                }]);
            }
        }
    }
    network::reconcile(world, &observed, &removed);
    for pos in sampled {
        let _ = sample_packager(world, pos);
    }
    crate::logistics_checkout::tick(world);
}

pub(crate) fn player_placed(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
    id: u32,
) {
    if !state(id).is_some_and(|s| s.block == LINK) {
        return;
    }
    let Some((before, _, mut fields)) = initialized(world, pos) else {
        return;
    };
    let Some(freq) = frequency(&fields) else {
        return;
    };
    let owner = network::player_uuid(player);
    if let Some(owner) = owner {
        fields.insert(
            "PlacedBy".into(),
            Value::IntArray(IntArray::new(owner.to_vec())),
        );
        let _ = save(world, pos, &before, &fields);
    }
    network::reconcile(world, &[(pos, freq, owner)], &[]);
}

fn item_component(item: &mut Value) -> Option<&mut Compound> {
    let Value::Compound(fields) = item else {
        return None;
    };
    let Value::Compound(parts) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    Some(parts)
}
pub(crate) fn tuned_frequency(item: &Value) -> Option<Frequency> {
    frequency(compound(
        compound(compound(item)?.get("components")?)?.get("minecraft:block_entity_data")?,
    )?)
}
pub(crate) fn tune_item(ctx: &mut UseBlock<'_>, freq: Frequency) -> Option<BlockUseResult> {
    let mut item = fastnbt::from_bytes::<Value>(&ctx.stack.read()?).ok()?;
    let block = item_id(&item)
        .filter(|id| BLOCKS.contains(id) || *id == crate::logistics_factory::ID)?
        .to_owned();
    let parts = item_component(&mut item)?;
    let mut data = parts
        .get("minecraft:block_entity_data")
        .and_then(compound)
        .cloned()
        .unwrap_or_default();
    data.insert("id".into(), Value::String(entity_id(&block).into()));
    set_freq(&mut data, freq);
    parts.insert("minecraft:block_entity_data".into(), Value::Compound(data));
    if fastnbt::to_bytes(&item).is_ok_and(|bytes| ctx.stack.write(&bytes)) {
        ctx.action_bar("Stock network tuned");
    }
    Some(BlockUseResult::Success)
}
pub(crate) fn item_use(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.phase != ItemUsePhase::Start {
        return ItemUseResult::Pass;
    }
    let Some(mut item) = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return ItemUseResult::Pass;
    };
    let Some(parts) = item_component(&mut item) else {
        return ItemUseResult::Pass;
    };
    if parts.remove("minecraft:block_entity_data").is_none() {
        return ItemUseResult::Pass;
    }
    if fastnbt::to_bytes(&item).is_ok_and(|bytes| ctx.stack.write(&bytes)) {
        ctx.action_bar("Stock network cleared");
    }
    ItemUseResult::Handled
}
fn keeper(world: World<'_>, pos: Pos) -> bool {
    for d in 2..6 {
        let adjacent = shift(pos, d);
        if blaze_keeper(world, adjacent) || cooler_keeper(world, adjacent) {
            return true;
        }
        for seat in [adjacent, shift(adjacent, 0)] {
            if crate::seat::occupied(world, seat) {
                return true;
            }
        }
    }
    false
}

fn blaze_keeper(world: World<'_>, pos: Pos) -> bool {
    let id = read(world, pos);
    crate::blaze_burner::is_burner(id)
        && crate::blaze_burner::heat_for_state(id)
            .is_some_and(|heat| heat != crate::blaze_burner::Heat::None)
}

// CMR's StockTickerBlockEntityMixin admits its filled cooler at the same
// height. A bare empty cooler is a distinct logical block and has no keeper.
fn cooler_keeper(world: World<'_>, pos: Pos) -> bool {
    let id = read(world, pos);
    if !CONTENT
        .get()
        .and_then(|content| content.describe_state(id))
        .is_some_and(|selector| selector.split('[').next() == Some("cmr:snowman_cooler"))
    {
        return false;
    }
    world
        .entity_snapshot(pos)
        .is_some_and(|saved| saved.state == id)
}

// CMR's ordinary keeper interaction precedes fuel and empty-hand goggles
// removal. Treat its authenticated real block ray like the existing keeper
// route, not a click on the ticker itself (which can withdraw its till).
pub(crate) fn use_cooler_keeper(ctx: &PreUseRay<'_>) -> bool {
    let player = ctx.player;
    if !ctx.main_hand || ctx.sneaking || !ctx.may_build {
        return false;
    }
    let Some((pos, _)) = ctx.block else {
        return false;
    };
    if !cooler_keeper(ctx.world, pos)
        || player.is_simulated_player()
        || moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.game_mode(player))
            != Some(0)
        || player.player_inventory_item(40).is_some()
    {
        return false;
    }
    let Some(slot) = player.player_selected_slot().filter(|&slot| slot < 9) else {
        return false;
    };
    if ctx.stack_nbt.is_empty() {
        if player.player_inventory_item(slot).is_some() {
            return false;
        }
    } else {
        if player.player_inventory_stack(slot).as_deref() != Some(ctx.stack_nbt) {
            return false;
        }
        let Ok(stack) = fastnbt::from_bytes::<Value>(ctx.stack_nbt) else {
            return false;
        };
        if !matches!(
            item_id(&stack),
            Some("minecraft:snowball" | crate::logistics_shop::LIST)
        ) || count(&stack) <= 0
        {
            return false;
        }
    }
    let mut tickers = (2..6).filter_map(|side| {
        let adjacent = shift(pos, side);
        let (before, fields) = ticker_snapshot(ctx.world, adjacent)?;
        Some((adjacent, before, fields))
    });
    let Some((ticker, before, fields)) = tickers.next() else {
        return false;
    };
    if tickers.next().is_some() {
        return false;
    }
    interact_keeper(ctx.world, ticker, player, &before, &fields).is_some()
}

/// A living Blaze Burner beside a ticker acts as its keeper. Unlike clicking
/// the ticker itself, interacting with the keeper never withdraws its till.
pub(crate) fn use_blaze_keeper(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    if ctx.sneaking || !blaze_keeper(ctx.world, ctx.position) {
        return None;
    }
    let player = ctx.player.filter(|p| p.may_build())?;
    let (pos, before, fields) = (2..6).find_map(|side| {
        let pos = shift(ctx.position, side);
        let (before, fields) = ticker_snapshot(ctx.world, pos)?;
        Some((pos, before, fields))
    })?;
    interact_keeper(ctx.world, pos, player, &before, &fields)?;
    Some(BlockUseResult::Success)
}

/// StockTickerInteractionHandler.getStockTickerPosition: a seated living
/// target is a keeper only when exactly one horizontal neighbor, at its feet
/// or one block above, is a Stock Ticker. The pre-use hook leaves all other
/// entity interactions to their ordinary owners.
pub(crate) fn use_seated_keeper(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(player), Some(mob)) = (ctx.player, ctx.mob) else {
        return UseResult::Pass;
    };
    let Some(view) = mob.view().filter(|view| view.kind & ENTITY_LIVING != 0) else {
        return UseResult::Pass;
    };
    if !crate::seat::has_seat_root(ctx.world, mob) {
        return UseResult::Pass;
    }
    let [x, y, z] = view.position.map(|value| value.floor() as i32);
    let feet = Pos { x, y, z };
    let mut tickers = (2..6)
        .flat_map(|side| {
            let adjacent = shift(feet, side);
            [adjacent, shift(adjacent, 1)]
        })
        .filter(|&pos| is_ticker(read(ctx.world, pos)));
    let Some(pos) = tickers.next() else {
        return UseResult::Pass;
    };
    if tickers.next().is_some() {
        return UseResult::Pass;
    }
    let Some((before, fields)) = ticker_snapshot(ctx.world, pos) else {
        return UseResult::Pass;
    };
    if interact_keeper(ctx.world, pos, player, &before, &fields).is_some() {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn interact_keeper(
    world: World<'_>,
    pos: Pos,
    player: Entity<'_>,
    before: &EntitySnapshot,
    fields: &Compound,
) -> Option<()> {
    let freq = frequency(fields)?;
    let menu_player = player.as_player()?;
    if !network::may_interact(world, freq, player) {
        menu_player.action_bar("Stock network locked");
        return Some(());
    }
    let held = player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_stack(slot))
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    if let Some(item) = held.filter(|item| item_id(item) == Some(crate::logistics_shop::LIST)) {
        let _ = crate::logistics_checkout::enqueue_keeper(world, pos, player, before, freq, item);
    } else {
        open(&menu_player, world, pos, before, fields, None);
    }
    Some(())
}
pub(crate) fn shop_ticker(world: World<'_>, pos: Pos) -> Option<Frequency> {
    let (_, state, fields) = snapshot(world, pos)?;
    if state.block != TICKER || !keeper(world, pos) {
        return None;
    }
    frequency(&fields)
}
pub(crate) fn ticker_snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Compound)> {
    let (before, state, fields) = snapshot(world, pos)?;
    (state.block == TICKER).then_some((before, fields))
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED
        || !state(event.previous).is_some_and(|s| s.block == TICKER)
        || state(event.state).is_some_and(|s| s.block == TICKER)
    {
        return;
    }
    if let Some(fields) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
    {
        crate::logistics_checkout::drop_payments(world, event.position, &fields);
        if let (Some(stacks), Some(Value::List(filters))) =
            (crate::STACKS.get(), fields.get("Categories"))
        {
            let pos =
                [event.position.x, event.position.y, event.position.z].map(|v| f64::from(v) + 0.5);
            for filter in filters
                .iter()
                .filter(|filter| categories::valid_filter(filter))
            {
                if let Ok(bytes) = fastnbt::to_bytes(filter) {
                    let _ = stacks.spawn(world, pos, [0., 0.125, 0.], &bytes);
                }
            }
        }
    }
}
static NONCE: AtomicU64 = AtomicU64::new(1);
struct ShopProgram {
    dimension: String,
    pos: Pos,
    incarnation: u64,
    freq: Frequency,
    expires: u64,
    original: Value,
    request: crate::logistics_shop::RequestData,
}
static PROGRAMS: LazyLock<Mutex<HashMap<String, ShopProgram>>> = LazyLock::new(Mutex::default);
struct Session {
    nonce: u64,
    expires: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    freq: Frequency,
    items: Vec<(Value, i32)>,
    requester: bool,
    program: Option<Value>,
    cart: Order,
    address: String,
    partial: bool,
    original: Option<(Option<Value>, String, bool)>,
    page: usize,
    selected: Option<usize>,
    lock: Option<bool>,
    categories: Option<Categories>,
    category_screen: CategoryScreen,
    category_page: usize,
    category_selection: Option<i32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CategoryScreen {
    Stock,
    List,
    Detail(i32),
    Rename(i32),
}
impl Session {
    fn visible_items(&self) -> Vec<usize> {
        self.categories.as_ref().map_or_else(
            || (0..self.items.len()).collect(),
            |categories| categories.visible(&self.items, self.category_selection),
        )
    }
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
const PAGE_SIZE: usize = 10;
fn request_count(order: &Order, item: &Value) -> i32 {
    order
        .ordered_stacks
        .entries
        .iter()
        .find(|entry| same_item(&entry.item_stack, item, true))
        .map_or(0, |entry| entry.count)
}
fn change_count(order: &mut Order, item: &Value, delta: i32, limit: i32) {
    let old = request_count(order, item);
    let new = old.saturating_add(delta).clamp(0, limit);
    if let Some(index) = order
        .ordered_stacks
        .entries
        .iter()
        .position(|entry| same_item(&entry.item_stack, item, true))
    {
        if new == 0 {
            order.ordered_stacks.entries.remove(index);
        } else {
            order.ordered_stacks.entries[index].count = new;
        }
    } else if new > 0 && order.ordered_stacks.entries.len() < 64 {
        order.ordered_stacks.entries.push(Entry {
            item_stack: with_count(item, 1),
            count: new,
        });
    }
}
fn address_valid(address: &str) -> bool {
    crate::logistics_config::address_valid(address)
}
fn show(player: &Player<'_>, mut session: Session, address_editor: bool) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let action = |op: &str| format!("{PREFIX}{}/{op}", session.nonce);
    let button = |label: String, op: &str| MenuButton {
        label,
        tooltip: String::new(),
        action: action(op),
    };
    let mut buttons = Vec::new();
    let title = if session.requester {
        "Redstone Requester"
    } else {
        "Stock Ticker"
    };
    let body = if let Some(categories) = session.categories.as_ref()
        && session.category_screen != CategoryScreen::Stock
    {
        match session.category_screen {
            CategoryScreen::List => {
                let start = session.category_page.saturating_mul(PAGE_SIZE);
                for index in (0..categories.filters.len()).skip(start).take(PAGE_SIZE) {
                    let index = index as i32;
                    let suffix = if categories.hidden.contains(&index) {
                        " (hidden)"
                    } else {
                        ""
                    };
                    buttons.push(button(
                        format!("Category {}: {}{suffix}", index + 1, categories.name(index)),
                        &format!("category/{index}"),
                    ));
                }
                if session.category_page > 0 {
                    buttons.push(button("Previous categories".into(), "categories_previous"));
                }
                if start + PAGE_SIZE < categories.filters.len() {
                    buttons.push(button("Next categories".into(), "categories_next"));
                }
                let suffix = if categories.hidden.contains(&UNSORTED) {
                    " (hidden)"
                } else {
                    ""
                };
                buttons.push(button(format!("Unsorted{suffix}"), "category/-1"));
                if categories.filters.len() < categories::MAX_CATEGORIES {
                    buttons.push(button("Add held filter".into(), "category_add"));
                }
                buttons.push(button("All visible stock".into(), "categories_back"));
                "Ordered stock categories. Hold a configured filter to install it.".into()
            }
            CategoryScreen::Detail(index) => {
                let hidden = categories.hidden.contains(&index);
                if !hidden {
                    buttons.push(button("Browse category".into(), "category_browse"));
                }
                buttons.push(button(
                    if hidden {
                        "Show category".into()
                    } else {
                        "Hide category".into()
                    },
                    "category_toggle",
                ));
                if index != UNSORTED {
                    if index > 0 {
                        buttons.push(button("Move category up".into(), "category_move/-1"));
                    }
                    if (index as usize) + 1 < categories.filters.len() {
                        buttons.push(button("Move category down".into(), "category_move/1"));
                    }
                    buttons.push(button(
                        "Replace with held filter".into(),
                        "category_replace",
                    ));
                    buttons.push(button("Rename category".into(), "category_rename"));
                    buttons.push(button("Remove and return filter".into(), "category_remove"));
                }
                buttons.push(button("Back to categories".into(), "categories"));
                format!(
                    "{} | {}",
                    categories.name(index),
                    if hidden { "Hidden for you" } else { "Visible" }
                )
            }
            CategoryScreen::Rename(index) => {
                let set = action("category_name");
                let reset = action("category_reset_name");
                let back = action("category_name_back");
                buttons.push(button("Reset category name".into(), "category_reset_name"));
                buttons.push(button("Back".into(), "category_name_back"));
                buttons.push(MenuButton {
                        label: String::new(),
                        action: "moddedmc:pack_screen".into(),
                        tooltip: serde_json::json!({
                            "id":"create:logistics_config",
                            "state":{"title":"Stock category","current":categories.name(index),
                                "rows":[{"label":"Save category name","action":reset,"typed":set,"close":true},
                                    {"label":"Reset category name","action":reset,"close":true},
                                    {"label":"Back","action":back,"close":true}]},
                            "actions":{(set.clone()):true,(reset):false,(back):false},
                            "free_text_actions":[set]
                        }).to_string(),
                    });
                format!(
                    "Category name: {}. Use a named filter for a stock-client custom name.",
                    categories.name(index)
                )
            }
            CategoryScreen::Stock => unreachable!(),
        }
    } else if address_editor {
        let set = action("set_address");
        let clear = action("clear_address");
        let back = action("back");
        buttons.push(button("Clear address".into(), "clear_address"));
        buttons.push(button("Back".into(), "back"));
        buttons.push(MenuButton {
            label: String::new(),
            action: "moddedmc:pack_screen".into(),
            tooltip: serde_json::json!({
                "id":"create:logistics_config",
                "state":{"title":title,"current":format!("Address: {}",session.address),
                    "keyboard_rows":true,
                    "rows":[{"label":"Save typed address","action":clear,"typed":set,"free_text":true,"close":true},
                            {"label":"Clear address","action":clear,"close":true},
                            {"label":"Back","action":back,"close":true}]},
                "actions":{(set.clone()):true,(clear):false,(back):false},
                "free_text_actions":[set]
            })
            .to_string(),
        });
        format!("Destination: {}", session.address)
    } else if let Some(index) = session.selected {
        let Some((item, available)) = session.items.get(index) else {
            return;
        };
        let selected = request_count(&session.cart, item);
        for delta in [-64, -16, -1, 1, 16, 64] {
            buttons.push(button(format!("{delta:+}"), &format!("change/{delta}")));
        }
        buttons.push(button("Back to stock".into(), "back"));
        format!(
            "{} | Available: {available} | Requested: {selected}",
            item_id(item).unwrap_or("?")
        )
    } else {
        let visible = session.visible_items();
        let start = session.page.saturating_mul(PAGE_SIZE).min(visible.len());
        for &index in visible.iter().skip(start).take(PAGE_SIZE) {
            let (item, n) = &session.items[index];
            let requested = request_count(&session.cart, item);
            buttons.push(button(
                format!(
                    "{} x {n} [request {requested}]",
                    item_id(item).unwrap_or("?")
                ),
                &format!("select/{index}"),
            ));
        }
        if session.page > 0 {
            buttons.push(button("Previous page".into(), "previous"));
        }
        if start + PAGE_SIZE < visible.len() {
            buttons.push(button("Next page".into(), "next"));
        }
        buttons.push(button("Edit destination".into(), "address"));
        buttons.push(button("Clear order".into(), "clear"));
        if session.categories.is_some() {
            buttons.push(button("Categories".into(), "categories"));
        }
        if let Some(locked) = session.lock {
            buttons.push(button(
                format!("Network: {}", if locked { "locked" } else { "open" }),
                "lock",
            ));
        }
        if session.requester {
            buttons.push(button(
                format!(
                    "Partial requests: {}",
                    if session.partial {
                        "allowed"
                    } else {
                        "disabled"
                    }
                ),
                "toggle",
            ));
        }
        buttons.push(button(
            if session.requester {
                "Save request".into()
            } else if session.program.is_some() {
                "Program shop".into()
            } else {
                "Send request".into()
            },
            "confirm",
        ));
        let total = session
            .cart
            .ordered_stacks
            .entries
            .iter()
            .map(|e| i64::from(e.count))
            .sum::<i64>();
        let scope = session.category_selection.and_then(|index| {
            session
                .categories
                .as_ref()
                .map(|categories| categories.name(index))
        });
        format!(
            "Destination: {} | {} items in order{}",
            session.address,
            total,
            scope.map_or_else(String::new, |name| format!(" | {name}"))
        )
    };
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, s| s.expires > now);
    session.expires = now.saturating_add(1200);
    sessions.insert(player.name().into(), session);
    drop(sessions);
    player.show_menu(&Menu {
        title: title.into(),
        body,
        buttons,
    });
}
fn open(
    player: &Player<'_>,
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    fields: &Compound,
    program: Option<Value>,
) {
    let Some(freq) = frequency(fields) else {
        return;
    };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let requester = state(before.state).is_some_and(|s| s.block == REQUESTER);
    let mut items = summary(world, freq);
    let cart = if requester {
        fields
            .get("EncodedRequest")
            .and_then(decode_order)
            .unwrap_or_default()
    } else {
        Order::default()
    };
    for entry in &cart.ordered_stacks.entries {
        if !items
            .iter()
            .any(|(item, _)| same_item(item, &entry.item_stack, true))
        {
            items.push((entry.item_stack.clone(), 0));
        }
    }
    let address = text_field(
        fields,
        if requester {
            "EncodedAddress"
        } else {
            "PreviousAddress"
        },
    )
    .to_owned();
    let partial = bool_field(fields, "AllowPartial");
    let original = requester.then(|| {
        (
            fields.get("EncodedRequest").cloned(),
            address.clone(),
            partial,
        )
    });
    let categories = if requester {
        None
    } else {
        player
            .with_entity_context(|_, entity| network::player_uuid(entity))
            .flatten()
            .and_then(|owner| Categories::load(fields, owner))
    };
    show(
        player,
        Session {
            nonce: 0,
            expires: 0,
            dimension: dimension.into(),
            pos,
            incarnation: before.incarnation,
            freq,
            items,
            requester,
            program,
            cart,
            address,
            partial,
            original,
            page: 0,
            selected: None,
            lock: if requester {
                None
            } else {
                player
                    .with_entity_context(|world, entity| network::lock_state(world, freq, entity))
                    .flatten()
            },
            categories,
            category_screen: CategoryScreen::Stock,
            category_page: 0,
            category_selection: None,
        },
        false,
    );
}

fn held_category_filter(player: moddedmc_api::entities::Entity<'_>) -> Option<(u32, Value)> {
    let slot = player.player_selected_slot().filter(|slot| *slot < 9)?;
    let bytes = player.player_inventory_stack(slot)?;
    let item: Value = fastnbt::from_bytes(&bytes).ok()?;
    (count(&item) > 0 && categories::valid_filter(&with_count(&item, 1))).then_some((slot, item))
}

/// Operations apply only to the current screen and exact persisted category
/// preimage; each successful click issues a new nonce.
fn category_action(
    session: &mut Session,
    operation: &str,
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    before: &EntitySnapshot,
    fields: &mut Compound,
) -> Option<bool> {
    if operation != "categories"
        && !operation.starts_with("category")
        && !operation.starts_with("categories_")
    {
        return None;
    }
    let Some(owner) = network::player_uuid(player) else {
        return Some(false);
    };
    let Some(mut categories) = Categories::load(fields, owner) else {
        return Some(false);
    };
    if session.categories.as_ref() != Some(&categories) || session.requester {
        return Some(false);
    }
    let screen = session.category_screen;
    let mut take = None;
    let mut give = None;
    let mut changed = false;
    match operation {
        "categories" => {
            session.category_screen = CategoryScreen::List;
            session.selected = None;
        }
        "categories_back" if screen == CategoryScreen::List => {
            session.category_screen = CategoryScreen::Stock;
            session.category_selection = None;
            session.page = 0;
        }
        "categories_next" if screen == CategoryScreen::List => {
            session.category_page = (session.category_page + 1)
                .min(categories.filters.len().saturating_sub(1) / PAGE_SIZE);
        }
        "categories_previous" if screen == CategoryScreen::List => {
            session.category_page = session.category_page.saturating_sub(1);
        }
        "category_add"
            if screen == CategoryScreen::List
                && categories.filters.len() < categories::MAX_CATEGORIES =>
        {
            let Some((slot, item)) = held_category_filter(player) else {
                return Some(false);
            };
            categories.filters.push(with_count(&item, 1));
            take = Some((slot, item));
            changed = true;
            session.category_page = (categories.filters.len() - 1) / PAGE_SIZE;
        }
        _ if screen == CategoryScreen::List && operation.starts_with("category/") => {
            let Some(index) = operation
                .strip_prefix("category/")
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|&i| categories.contains(i))
            else {
                return Some(false);
            };
            session.category_screen = CategoryScreen::Detail(index);
        }
        _ if matches!(screen, CategoryScreen::Rename(_)) => {
            let CategoryScreen::Rename(index) = screen else {
                return Some(false);
            };
            if index < 0 || !categories.contains(index) {
                return Some(false);
            }
            if operation != "category_name_back" {
                let name = if operation == "category_reset_name" {
                    ""
                } else if let Some(name) = operation.strip_prefix("category_name/") {
                    name
                } else {
                    return Some(false);
                };
                if categories.rename(index, name).is_none() {
                    return Some(false);
                }
                if !fastnbt::to_bytes(&categories.filters[index as usize])
                    .ok()
                    .is_some_and(|bytes| {
                        crate::STACKS
                            .get()
                            .is_some_and(|stacks| stacks.info(&bytes).is_some())
                    })
                {
                    return Some(false);
                }
                changed = true;
            }
            session.category_screen = CategoryScreen::Detail(index);
        }
        _ => {
            let CategoryScreen::Detail(index) = screen else {
                return Some(false);
            };
            if !categories.contains(index) {
                return Some(false);
            }
            match operation {
                "category_browse" if !categories.hidden.contains(&index) => {
                    session.category_screen = CategoryScreen::Stock;
                    session.category_selection = Some(index);
                    session.page = 0;
                }
                "category_toggle" => {
                    if !categories.hidden.remove(&index) {
                        categories.hidden.insert(index);
                    }
                    if categories.write_hidden(fields, owner).is_none()
                        || !save(world, session.pos, before, fields)
                    {
                        return Some(false);
                    }
                    if session.category_selection == Some(index) {
                        session.category_selection = None;
                    }
                    session.page = 0;
                }
                "category_remove" if index != UNSORTED => {
                    give = Some(categories.filters.remove(index as usize));
                    changed = true;
                    session.category_screen = CategoryScreen::List;
                    session.category_page = session
                        .category_page
                        .min(categories.filters.len().saturating_sub(1) / PAGE_SIZE);
                }
                "category_replace" if index != UNSORTED => {
                    let Some((slot, item)) = held_category_filter(player) else {
                        return Some(false);
                    };
                    give = Some(std::mem::replace(
                        &mut categories.filters[index as usize],
                        with_count(&item, 1),
                    ));
                    take = Some((slot, item));
                    changed = true;
                }
                "category_rename" if index != UNSORTED => {
                    session.category_screen = CategoryScreen::Rename(index);
                }
                "category_move/-1" | "category_move/1" if index != UNSORTED => {
                    let next = index + if operation.ends_with("/-1") { -1 } else { 1 };
                    if next < 0 || !categories.contains(next) {
                        return Some(false);
                    }
                    categories.filters.swap(index as usize, next as usize);
                    session.category_screen = CategoryScreen::Detail(next);
                    changed = true;
                }
                _ => return Some(false),
            }
        }
    }
    if changed {
        categories.write_filters(fields);
        let ok = if take.is_some() || give.is_some() {
            crate::logistics_checkout::exchange_category(
                world,
                player,
                session.pos,
                before,
                fields,
                take.as_ref().map(|(slot, item)| (*slot, item)),
                give.as_ref(),
            )
        } else {
            save(world, session.pos, before, fields)
        };
        if !ok {
            return Some(false);
        }
        session.category_selection = None;
        session.page = 0;
    }
    session.categories = Some(categories);
    Some(true)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(PREFIX) else {
        return;
    };
    let Some((nonce, operation)) = action.split_once('/') else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        let Some(s) = sessions.remove(player.name()) else {
            return;
        };
        s
    };
    let success = player
        .with_entity_context(|world, entity| {
            let position = player.position();
            let distance = [
                position.x - f64::from(session.pos.x) - 0.5,
                position.y - f64::from(session.pos.y) - 0.5,
                position.z - f64::from(session.pos.z) - 0.5,
            ]
            .iter()
            .map(|n| n * n)
            .sum::<f64>();
            if !entity.may_build()
                || distance > 64.
                || world.dimension_id() != Some(session.dimension.as_str())
                || (!session.requester && !keeper(world, session.pos))
            {
                return false;
            }
            let Some((before, s, mut fields)) = snapshot(world, session.pos) else {
                return false;
            };
            if before.incarnation != session.incarnation
                || s.block != if session.requester { REQUESTER } else { TICKER }
                || frequency(&fields) != Some(session.freq)
                || !network::may_interact(world, session.freq, entity)
            {
                return false;
            }
            if let Some(ok) =
                category_action(&mut session, operation, world, entity, &before, &mut fields)
            {
                if ok {
                    show(player, session, false);
                }
                return ok;
            }
            if session.category_screen != CategoryScreen::Stock {
                return false;
            }
            if let Some(categories) = session.categories.as_ref()
                && network::player_uuid(entity)
                    .and_then(|owner| Categories::load(&fields, owner))
                    .as_ref()
                    != Some(categories)
            {
                return false;
            }
            if operation == "confirm" {
                if let Some(original) = session.program.take() {
                    let request = crate::logistics_shop::RequestData::new(
                        session.cart,
                        session.address,
                        session.pos,
                        session.dimension.clone(),
                    );
                    let mut pending = PROGRAMS.lock().unwrap_or_else(PoisonError::into_inner);
                    let now = moddedmc_api::tick_count();
                    pending.retain(|_, program| program.expires > now);
                    pending.insert(
                        player.name().into(),
                        ShopProgram {
                            dimension: session.dimension,
                            pos: session.pos,
                            incarnation: session.incarnation,
                            freq: session.freq,
                            expires: now.saturating_add(1200),
                            original,
                            request,
                        },
                    );
                    player.action_bar(
                        "Click the same stock ticker holding the cloth to apply the program",
                    );
                    return true;
                }
                if session.requester {
                    if session.original.as_ref()
                        != Some(&(
                            fields.get("EncodedRequest").cloned(),
                            text_field(&fields, "EncodedAddress").to_owned(),
                            bool_field(&fields, "AllowPartial"),
                        ))
                    {
                        return false;
                    }
                    let Some(value) = fastnbt::to_bytes(&session.cart)
                        .ok()
                        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
                    else {
                        return false;
                    };
                    fields.insert("EncodedRequest".into(), value);
                    fields.insert(
                        "EncodedAddress".into(),
                        Value::String(session.address.clone()),
                    );
                    fields.insert(
                        "AllowPartial".into(),
                        Value::Byte(i8::from(session.partial)),
                    );
                    return save(world, session.pos, &before, &fields);
                }
                if !issue(
                    world,
                    session.freq,
                    &session.cart,
                    &session.address,
                    false,
                    50,
                ) {
                    return false;
                }
                fields.insert(
                    "PreviousAddress".into(),
                    Value::String(session.address.clone()),
                );
                let _ = save(world, session.pos, &before, &fields);
                return true;
            }
            let mut address_editor = false;
            match operation {
                "back" => session.selected = None,
                "address" => {
                    session.selected = None;
                    address_editor = true;
                }
                "clear_address" => session.address.clear(),
                "clear" => session.cart = Order::default(),
                "lock" if !session.requester => {
                    let Some(locked) = network::toggle_lock(world, session.freq, entity) else {
                        return false;
                    };
                    session.lock = Some(locked);
                }
                "toggle" if session.requester => session.partial = !session.partial,
                "previous" => session.page = session.page.saturating_sub(1),
                "next" => {
                    session.page = (session.page + 1)
                        .min(session.visible_items().len().saturating_sub(1) / PAGE_SIZE)
                }
                _ if operation.starts_with("select/") => {
                    let Some(index) = operation
                        .strip_prefix("select/")
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&i| session.visible_items().contains(&i))
                    else {
                        return false;
                    };
                    session.selected = Some(index);
                }
                _ if operation.starts_with("change/") => {
                    let Some(delta) = operation
                        .strip_prefix("change/")
                        .and_then(|s| s.parse::<i32>().ok())
                        .filter(|d| [-64, -16, -1, 1, 16, 64].contains(d))
                    else {
                        return false;
                    };
                    let Some((item, n)) = session.selected.and_then(|i| session.items.get(i))
                    else {
                        return false;
                    };
                    change_count(
                        &mut session.cart,
                        item,
                        delta,
                        if session.requester {
                            4096
                        } else {
                            (*n).min(4096)
                        },
                    );
                    session.cart.ordered_crafts.clear();
                }
                _ if operation.starts_with("set_address/") => {
                    let Some(address) = operation
                        .strip_prefix("set_address/")
                        .filter(|s| address_valid(s))
                    else {
                        return false;
                    };
                    session.address = address.into();
                }
                _ => return false,
            }
            // The interaction has been validated before any new session is issued.
            show(player, session, address_editor);
            true
        })
        .unwrap_or(false);
    if !success {
        player.action_bar("Stock request unavailable");
    } else if operation == "confirm"
        && !PROGRAMS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(player.name())
    {
        player.action_bar("Stock order confirmed");
    }
}
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let s = state(ctx.state)?;
    let player = ctx.player?;
    if ctx.sneaking || !player.may_build() {
        return Some(BlockUseResult::Pass);
    }
    let (before, _, fields) = initialized(ctx.world, ctx.position)?;
    let freq = frequency(&fields)?;
    if !network::may_interact(ctx.world, freq, player) {
        ctx.action_bar("Stock network locked");
        return Some(BlockUseResult::Success);
    }
    if let Some(result) = tune_item(ctx, freq) {
        return Some(result);
    }
    if s.block == TICKER {
        let held = ctx
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
        if let Some(result) =
            crate::logistics_checkout::enqueue(ctx, &before, &fields, freq, held.as_ref())
        {
            return Some(result);
        }
    }
    if s.block == TICKER || s.block == REQUESTER {
        if s.block == TICKER && !keeper(ctx.world, ctx.position) {
            ctx.action_bar("Stock keeper missing");
        } else if let Some(player) = player.as_player() {
            let held = ctx
                .stack
                .read()
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
            let program = held.filter(|item| {
                s.block == TICKER
                    && ctx.main_hand
                    && item_id(item).is_some_and(crate::logistics_table::is_cloth)
            });
            if let Some(mut held) = program.clone() {
                let pending = PROGRAMS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(player.name());
                if let Some(pending) = pending
                    && pending.expires > moddedmc_api::tick_count()
                    && ctx.world.dimension_id() == Some(pending.dimension.as_str())
                    && ctx.position == pending.pos
                    && before.incarnation == pending.incarnation
                    && freq == pending.freq
                    && held == pending.original
                {
                    if pending.request.write_item(&mut held)
                        && fastnbt::to_bytes(&held).is_ok_and(|bytes| ctx.stack.write(&bytes))
                    {
                        ctx.action_bar("Shop programmed");
                    } else {
                        ctx.action_bar("Shop program could not be applied");
                    }
                    return Some(BlockUseResult::Success);
                }
            }
            open(&player, ctx.world, ctx.position, &before, &fields, program);
        }
        return Some(BlockUseResult::Success);
    }
    Some(BlockUseResult::Pass)
}
