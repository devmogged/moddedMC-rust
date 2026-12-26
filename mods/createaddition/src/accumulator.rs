//! 1.7.2 modular accumulator: stationary controller topology and FE storage.
//! Source: ModularAccumulatorBlockEntity and CAConnectivityHandler.
//! Formation and splitting require every affected member to be loaded. Missing
//! chunks never imply missing parts. Energy settlement guards both the
//! controller and the exposed member of the multiblock.

use crate::{energy_storage::EnergyStore, release_saved_fields::SavedFields as Charge};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, State, World},
    effects::{self, Effects},
    entities::{self, EntitiesExtension},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    multi_entity_cas::Participant,
    saved_data::{self, Key, SavedData},
    services::stationary_energy::settlement,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Mutex, OnceLock, PoisonError},
};

const ID: &str = "createaddition:modular_accumulator";
const MAX_STORAGE_DIMENSION: u8 = 8;
type Tag = HashMap<String, Value>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static STATES: OnceLock<HashSet<u32>> = OnceLock::new();
static DATA: OnceLock<SavedData> = OnceLock::new();
static MOUNTED: OnceLock<moddedmc_api::services::create_mounted_energy::MountedEnergy> =
    OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static WORLDS: Mutex<Option<HashMap<usize, Runtime>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Accumulator {
    width: u8,
    height: u8,
    energy: i32,
}
impl Accumulator {
    fn single(energy: i32) -> Self {
        Self {
            width: 1,
            height: 1,
            energy,
        }
    }
    fn volume(self) -> usize {
        usize::from(self.width).pow(2) * usize::from(self.height)
    }
    fn capacity(self) -> i32 {
        self.capacity_with(crate::config::get().accumulator_capacity)
    }
    fn capacity_with(self, capacity_per_block: i32) -> i32 {
        (self.volume() as i32).saturating_mul(capacity_per_block)
    }
    fn valid(self) -> bool {
        (1..=MAX_STORAGE_DIMENSION).contains(&self.width)
            && (1..=MAX_STORAGE_DIMENSION).contains(&self.height)
            && self.energy >= 0
    }
    fn from_tag(tag: &Tag) -> Option<Self> {
        if tag.contains_key("Controller") {
            return None;
        }
        let number = |key: &str, default| match tag.get(key) {
            None => Some(default),
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        };
        let energy = match tag.get("EnergyContent") {
            None => 0,
            Some(Value::Compound(energy)) => match energy.get("energy") {
                None => 0,
                Some(Value::Int(n)) => *n,
                _ => return None,
            },
            _ => return None,
        };
        let mut result = Self {
            width: u8::try_from(number("Size", 1)?).ok()?,
            height: u8::try_from(number("Height", 1)?).ok()?,
            energy,
        };
        result.energy = result.energy.min(result.capacity());
        result.valid().then_some(result)
    }
    fn write(self, tag: &mut Tag) {
        tag.remove("Controller");
        tag.remove("Uninitialized");
        tag.insert("Size".into(), Value::Int(i32::from(self.width)));
        tag.insert("Height".into(), Value::Int(i32::from(self.height)));
        tag.insert("EnergyCapacity".into(), Value::Int(self.capacity()));
        let mut content = match tag.remove("EnergyContent") {
            Some(Value::Compound(data)) => data,
            _ => Tag::new(),
        };
        Charge {
            charge: self.energy,
        }
        .write_to(&mut content);
        tag.insert("EnergyContent".into(), Value::Compound(content));
    }
    fn transfer(&mut self, amount: i32, receive: bool, simulate: bool) -> i32 {
        self.transfer_with(amount, receive, simulate, crate::config::get())
    }
    fn transfer_with(
        &mut self,
        amount: i32,
        receive: bool,
        simulate: bool,
        settings: &crate::config::Settings,
    ) -> i32 {
        let mut store = EnergyStore {
            capacity: self.capacity_with(settings.accumulator_capacity),
            max_receive: settings.accumulator_max_input,
            max_extract: settings.accumulator_max_output,
            energy: self.energy,
        };
        let n = if receive {
            store.receive(amount, simulate)
        } else {
            store.extract(amount, simulate)
        };
        self.energy = store.energy;
        n
    }
}

fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    p.offset(x, y, z)
}
fn xyz(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn pos([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}
fn part_order(p: Pos) -> (i32, i32, i32) {
    (p.y, p.x, p.z)
}
fn parts(origin: Pos, width: u8, height: u8) -> impl Iterator<Item = Pos> {
    let w = i32::from(width);
    (0..i32::from(height))
        .flat_map(move |y| (0..w).flat_map(move |x| (0..w).map(move |z| offset(origin, x, y, z))))
}
fn contains(origin: Pos, a: Accumulator, p: Pos) -> bool {
    (origin.x..origin.x + i32::from(a.width)).contains(&p.x)
        && (origin.z..origin.z + i32::from(a.width)).contains(&p.z)
        && (origin.y..origin.y + i32::from(a.height)).contains(&p.y)
}

fn outlet_sides(part_y: i32, base_y: i32, height: u8) -> [(i32, bool); 2] {
    // ModularAccumulatorBlockEntity.tickOutput in 1.7.2 services TOP first.
    [
        (1, part_y == base_y + i32::from(height) - 1),
        (-1, part_y == base_y),
    ]
}

fn controller_from_tag(tag: &Tag, here: Pos) -> Option<Pos> {
    match tag.get("Controller") {
        None => Some(here),
        Some(Value::IntArray(a)) => {
            let &[x, y, z] = a.as_ref() else { return None };
            Some(Pos { x, y, z })
        }
        _ => None,
    }
}
fn member_tag(tag: &mut Tag, controller: Pos) {
    for key in [
        "Size",
        "Height",
        "EnergyContent",
        "EnergyCapacity",
        "Uninitialized",
    ] {
        tag.remove(key);
    }
    tag.insert(
        "Controller".into(),
        Value::IntArray(IntArray::new(xyz(controller).to_vec())),
    );
}
fn state(top: bool, bottom: bool) -> Option<u32> {
    CONTENT
        .get()?
        .state(&format!("{ID}[bottom={bottom},top={top}]"))
}
fn states() -> &'static HashSet<u32> {
    STATES.get_or_init(|| {
        [true, false]
            .into_iter()
            .flat_map(|top| {
                [true, false]
                    .into_iter()
                    .filter_map(move |bottom| state(top, bottom))
            })
            .collect()
    })
}
pub(crate) fn is_accumulator(world: World<'_>, p: Pos) -> bool {
    let mut s = [content::UNLOADED_STATE];
    world.read(&[p], &mut s) && states().contains(&s[0])
}
fn snapshot(world: World<'_>, p: Pos) -> Option<(EntitySnapshot, Tag)> {
    let s = world.entity_snapshot(p)?;
    if !states().contains(&s.state) {
        return None;
    }
    let tag = fastnbt::from_bytes(&s.nbt).ok()?;
    Some((s, tag))
}
fn controller(world: World<'_>, p: Pos) -> Option<Pos> {
    controller_from_tag(&snapshot(world, p)?.1, p)
}
fn load(world: World<'_>, p: Pos) -> Option<Accumulator> {
    Accumulator::from_tag(&snapshot(world, p)?.1)
}
fn canonical(world: World<'_>, p: Pos) -> Option<(Pos, EntitySnapshot, Tag, Accumulator)> {
    let owner = controller(world, p)?;
    let (s, tag) = snapshot(world, owner)?;
    let a = Accumulator::from_tag(&tag)?;
    contains(owner, a, p).then_some((owner, s, tag, a))
}

// The released block reads a single-precision fill ratio from its shared FE
// capability, then Create floors the scaled double-precision signal.
fn comparator_level(energy: i32, capacity: i32) -> u8 {
    if energy <= 0 || capacity <= 0 {
        return 0;
    }
    crate::release_comparators::controller_signal(energy as u32, capacity as u32)
}

fn comparator_output(world: World<'_>, p: Pos, state: u32) -> u8 {
    if !states().contains(&state) {
        return 0;
    }
    canonical(world, p).map_or(0, |(_, _, _, a)| comparator_level(a.energy, a.capacity()))
}

fn refresh_comparator(
    levels: &mut HashMap<Pos, u8>,
    position: Pos,
    level: u8,
    notify: impl FnOnce() -> bool,
) {
    if levels.get(&position) != Some(&level) && notify() {
        levels.insert(position, level);
    }
}

/// Released ModularAccumulatorBlockItem.tryMultiPlace: extend a complete
/// top/bottom layer if the remaining cells are replaceable and affordable.
/// Otherwise let vanilla place the originally clicked block only.
fn layer_origin(owner: Pos, a: Accumulator, clicked: Pos, face: u8) -> Option<(Pos, i32)> {
    let step = match face {
        0 => -1,
        1 => 1,
        _ => return None,
    };
    if a.width == 1 || !contains(owner, a, clicked) {
        return None;
    }
    let y = if step < 0 {
        owner.y - 1
    } else {
        owner.y + i32::from(a.height)
    };
    (clicked.y + step == y).then_some((Pos { y, ..owner }, step))
}

pub(crate) fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !states().contains(&args.state) || !args.with_item {
        return None;
    }
    let data: Tag = fastnbt::from_bytes(&args.stack.read()?).ok()?;
    if !matches!(data.get("id"), Some(Value::String(id)) if id == ID) {
        return None;
    }
    let fallback = BlockUseResult::TryEmptyHand;
    let Some(player) = args.player else {
        return Some(fallback);
    };
    if args.sneaking
        || !player.may_build()
        || (0..9).any(|slot| {
            player.player_inventory_item(slot).as_deref() == Some("create:wand_of_symmetry")
        })
    {
        return Some(fallback);
    }
    let world = args.world;
    let Some((owner, _, _, a)) = canonical(world, args.position) else {
        return Some(fallback);
    };
    if blocked(world, owner) {
        return Some(fallback);
    }
    let Some((layer, step)) = layer_origin(owner, a, args.position, args.face) else {
        return Some(fallback);
    };
    let destination = offset(args.position, 0, step, 0);
    let positions: Vec<_> = parts(layer, a.width, 1).collect();
    let mut current = vec![content::UNLOADED_STATE; positions.len()];
    if !world.read(&positions, &mut current) {
        return Some(fallback);
    }
    let mut missing = Vec::new();
    for (p, state) in positions.into_iter().zip(current) {
        if states().contains(&state) {
            if p == destination {
                return Some(fallback);
            }
            continue;
        }
        if !world
            .block_movement_properties(p)
            .is_some_and(|p| p.replaceable)
        {
            return Some(fallback);
        }
        missing.push(p);
    }
    if !args.creative && args.stack.count() < missing.len() as u32 {
        return Some(fallback);
    }
    if !args.place_held_block(args.position, args.face) {
        return Some(BlockUseResult::Fail);
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    for p in missing.into_iter().filter(|p| *p != destination) {
        // The native placement path checks collision, border and permissions.
        // Spend only a block that the host actually placed.
        if args.place_held_block(offset(p, 0, -step, 0), args.face) && !args.creative {
            args.stack.shrink(1);
        }
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [
                f64::from(destination.x) + 0.5,
                f64::from(destination.y) + 0.5,
                f64::from(destination.z) + 0.5,
            ],
            "minecraft:block.metal.place",
            moddedmc_api::abi::SOUND_BLOCKS,
            1.0,
            1.2,
        );
    }
    Some(BlockUseResult::Success)
}

pub fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    api.require_dynamic_comparator_output()?;
    api.require_extension(content::WorldExtension::ComparatorOutputUpdate)?;
    api.require_extension(content::WorldExtension::CompareTransition)?;
    api.require_extension(content::WorldExtension::ContentEntityTransaction)?;
    api.require_extension(content::WorldExtension::Dimension)?;
    api.require_extension(content::WorldExtension::MovementProperties)?;
    interaction::require()?.require_extension(InteractionExtension::PlaceHeldBlock)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    let _ = EFFECTS.set(effects::require()?);
    let _ = CONTENT.set(api);
    let _ = DATA.set(saved_data::require()?);
    let _ = MOUNTED.set(moddedmc_api::services::create_mounted_energy::require()?);
    Ok(())
}
pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let rows = [
        (true, true, "single"),
        (true, false, "top"),
        (false, true, "bottom"),
        (false, false, "middle"),
    ];
    let props: Vec<_> = rows
        .iter()
        .map(|(top, bottom, _)| format!("bottom={bottom},top={top}"))
        .collect();
    let models: Vec<_> = rows
        .iter()
        .map(|(_, _, part)| format!("createaddition:block/modular_accumulator/block_{part}"))
        .collect();
    let states: Vec<_> = props
        .iter()
        .zip(&models)
        .map(|(properties, model)| State {
            properties,
            physical: "minecraft:gold_block",
            model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Modular Accumulator",
            entity: ID,
            item_model: "createaddition:item/modular_accumulator",
            states: &states,
        },
        None,
    )?;
    c.on_comparator_output(registry, &[ID], comparator_output)?;
    let settings = crate::config::get();
    if !MOUNTED
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .declare_storage(
            ID,
            moddedmc_api::services::create_mounted_energy::StorageSpec {
                capacity_per_block: settings.accumulator_capacity,
                max_width: MAX_STORAGE_DIMENSION,
                max_height: MAX_STORAGE_DIMENSION,
            },
        )
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    let key = DATA
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "accumulator_splits")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Split {
    origin: [i32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed: Option<Accumulator>,
}
#[derive(Default)]
struct Runtime {
    splits: HashMap<Pos, Option<Accumulator>>,
    loaded: HashSet<Pos>,
    charge_audio: HashMap<Pos, ChargeAudio>,
    comparator_levels: HashMap<Pos, u8>,
    dirty: bool,
    healthy: bool,
}

#[derive(Default)]
struct ChargeAudio {
    last_energy: i32,
    until: u64,
    published: Option<crate::ambient::Source>,
}
type Saved = BTreeMap<String, Vec<Split>>;
fn read_saved(world: World<'_>) -> Option<Saved> {
    match DATA.get()?.read(&world, *KEY.get()?) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(BTreeMap::new()),
    }
}
impl Runtime {
    fn open(world: World<'_>) -> Self {
        let mut result = Self::default();
        let Some(dim) = world.dimension_id() else {
            return result;
        };
        let Some(all) = read_saved(world) else {
            moddedmc_api::error("createaddition invalid accumulator split data");
            return result;
        };
        if let Some(records) = all.get(dim) {
            for r in records {
                if r.removed.is_some_and(|a| !a.valid()) {
                    return result;
                }
                result.splits.insert(pos(r.origin), r.removed);
            }
        }
        result.healthy = true;
        result
    }
    fn save(&mut self, world: World<'_>) {
        if !self.dirty || !self.healthy {
            return;
        }
        let Some(dim) = world.dimension_id() else {
            return;
        };
        let Some(mut all) = read_saved(world) else {
            return;
        };
        let mut records: Vec<_> = self
            .splits
            .iter()
            .map(|(&origin, &removed)| Split {
                origin: xyz(origin),
                removed,
            })
            .collect();
        records.sort_by_key(|r| r.origin);
        all.insert(dim.into(), records);
        if let Ok(bytes) = fastnbt::to_bytes(&all)
            && DATA
                .get()
                .unwrap()
                .write(&world, *KEY.get().unwrap(), &bytes)
        {
            self.dirty = false;
        }
    }
}
fn with_runtime<T>(world: World<'_>, f: impl FnOnce(&mut Runtime) -> T) -> T {
    let mut map = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    f(map
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_insert_with(|| Runtime::open(world)))
}
fn blocked(world: World<'_>, owner: Pos) -> bool {
    with_runtime(world, |r| !r.healthy || r.splits.contains_key(&owner))
}
pub fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason == content::MOVED_STATE_CHANGED
        || !states().contains(&event.previous)
        || states().contains(&event.state)
    {
        return;
    }
    // Replacement is notified after the block state changes but before the
    // old entity is removed. The transactional snapshot rejects that state
    // mismatch; read the outgoing entity without attempting a write to it.
    let Some(tag) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Tag>(&bytes).ok())
    else {
        return;
    };
    let Some(owner) = controller_from_tag(&tag, event.position) else {
        return;
    };
    let removed = if owner == event.position {
        let Some(a) = Accumulator::from_tag(&tag) else {
            return;
        };
        if a.volume() == 1 {
            return;
        }
        Some(a)
    } else {
        None
    };
    with_runtime(world, |r| {
        let entry = r.splits.entry(owner).or_default();
        if removed.is_some() {
            *entry = removed
        }
        r.dirty = true;
        r.save(world);
    });
}

fn same_tag(actual: &Tag, expected: &Tag) -> bool {
    actual.len() == expected.len()
        && actual.iter().all(|(key, value)| {
            expected
                .get(key)
                .is_some_and(|other| same_value(value, other))
        })
}

fn same_value(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Compound(actual), Value::Compound(expected)) => same_tag(actual, expected),
        (Value::List(actual), Value::List(expected)) => {
            actual.len() == expected.len()
                && actual.iter().zip(expected).all(|(a, b)| same_value(a, b))
        }
        (Value::Float(actual), Value::Float(expected)) => actual.to_bits() == expected.to_bits(),
        (Value::Double(actual), Value::Double(expected)) => actual.to_bits() == expected.to_bits(),
        _ => actual == expected,
    }
}

fn match_written_member(
    current: &EntitySnapshot,
    old: &EntitySnapshot,
    state: u32,
    expected: &Tag,
) -> bool {
    // Host snapshots canonicalize compound keys; the encoded mutation may
    // have a different key order. Check the full typed compound, not its wire
    // order, and leave state/incarnation as exact identity guards.
    current.incarnation == old.incarnation
        && current.state == state
        && fastnbt::from_bytes::<Tag>(&current.nbt).is_ok_and(|tag| same_tag(&tag, expected))
}

fn matches_written_member(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    state: u32,
    expected: &Tag,
) -> bool {
    world
        .entity_snapshot(pos)
        .is_some_and(|current| match_written_member(&current, old, state, expected))
}

/// Each affected entity is preflighted and compare-written. Preserve unrelated
/// NBT; rollback only our exact writes if a later member changes underneath us.
fn update_groups(world: World<'_>, groups: &[(Pos, Accumulator)]) -> bool {
    struct Change {
        p: Pos,
        old: EntitySnapshot,
        new: Vec<u8>,
        written_tag: Tag,
        state: u32,
    }
    let mut changes = Vec::new();
    let mut seen = HashSet::new();
    for &(owner, a) in groups {
        if !a.valid() {
            return false;
        }
        for p in parts(owner, a.width, a.height) {
            if !seen.insert(p) {
                return false;
            }
            let Some((old, mut tag)) = snapshot(world, p) else {
                return false;
            };
            if p == owner {
                a.write(&mut tag)
            } else {
                member_tag(&mut tag, owner)
            }
            tag.insert(
                "LastKnownPos".into(),
                Value::IntArray(IntArray::new(xyz(p).to_vec())),
            );
            let Some(state) = state(p.y == owner.y + i32::from(a.height) - 1, p.y == owner.y)
            else {
                return false;
            };
            let Ok(new) = fastnbt::to_bytes(&tag) else {
                return false;
            };
            changes.push(Change {
                p,
                old,
                new,
                written_tag: tag,
                state,
            });
        }
    }
    // Record each step separately. A member with accepted NBT but refused
    // state publication still has an NBT write to undo.
    let mut written = Vec::with_capacity(changes.len());
    let mut successful = 0;
    for c in &changes {
        if !world.compare_entity(c.p, &c.old, &c.new) {
            break;
        }
        written.push((c, c.old.state));
        if c.old.state != c.state {
            // The member may have moved or been replaced since its NBT edit.
            // Never publish the old accumulator projection into another block.
            if !matches_written_member(world, c.p, &c.old, c.old.state, &c.written_tag)
                || !world.compare_transition(
                    BlockUpdate {
                        position: c.p,
                        state: c.state,
                        flags: content::UPDATE_CLIENTS,
                    },
                    c.old.state,
                    None,
                )
            {
                break;
            }
            if let Some((_, published)) = written.last_mut() {
                *published = c.state;
            }
            // The transition itself checks state, not entity generation. Pin
            // the same edited incarnation before considering the cell complete.
            if !matches_written_member(world, c.p, &c.old, c.state, &c.written_tag) {
                break;
            }
        }
        successful += 1;
    }
    if successful == changes.len() {
        return true;
    }

    for (c, published) in written.into_iter().rev() {
        let restored_state = matches_written_member(world, c.p, &c.old, published, &c.written_tag)
            && (published == c.old.state
                || world.compare_transition(
                    BlockUpdate {
                        position: c.p,
                        state: c.old.state,
                        flags: content::UPDATE_CLIENTS,
                    },
                    published,
                    None,
                ));
        if !restored_state
            || !world.entity_snapshot(c.p).is_some_and(|current| {
                match_written_member(&current, &c.old, c.old.state, &c.written_tag)
                    && world.compare_entity(c.p, &current, &c.old.nbt)
            })
        {
            moddedmc_api::error("createaddition accumulator rollback failed");
        }
    }
    false
}
fn live_members(world: World<'_>, owner: Pos, a: Accumulator) -> Option<Vec<Pos>> {
    let positions: Vec<_> = parts(owner, a.width, a.height).collect();
    let mut block_states = vec![content::UNLOADED_STATE; positions.len()];
    if !world.read(&positions, &mut block_states) || block_states.contains(&content::UNLOADED_STATE)
    {
        return None;
    }
    let mut members = Vec::new();
    for (p, s) in positions.into_iter().zip(block_states) {
        if states().contains(&s) && controller(world, p)? == owner {
            members.push(p)
        }
    }
    Some(members)
}
/// Source split iteration is y,x,z, excluding the controller until last.
/// Any energy exceeding the surviving blocks' capacity is lost with removal.
fn distribute(energy: i32, owner: Pos, survivors: &[Pos]) -> Vec<(Pos, Accumulator)> {
    let capacity_per_block = crate::config::get().accumulator_capacity;
    let mut remaining = energy.max(0);
    let mut ordered = survivors.to_vec();
    ordered.sort_by_key(|&p| (p == owner, part_order(p)));
    ordered
        .into_iter()
        .map(|p| {
            let stored = remaining.min(capacity_per_block);
            remaining -= stored;
            (p, Accumulator::single(stored))
        })
        .collect()
}
fn split(world: World<'_>, owner: Pos, removed: Option<Accumulator>) -> Option<Vec<Pos>> {
    let a = match removed {
        Some(a) => a,
        None => {
            let mut s = [content::UNLOADED_STATE];
            if !world.read(&[owner], &mut s) || s[0] == content::UNLOADED_STATE {
                return None;
            }
            if !states().contains(&s[0]) {
                return Some(vec![]);
            }
            load(world, owner)?
        }
    };
    let mut members = live_members(world, owner, a)?;
    if removed.is_some() {
        members.retain(|&p| p != owner)
    }
    let groups = distribute(a.energy, owner, &members);
    (groups.is_empty() || update_groups(world, &groups)).then_some(members)
}

#[derive(Debug)]
struct Shape {
    width: u8,
    height: u8,
    owners: Vec<Pos>,
}
impl Shape {
    fn volume(&self) -> usize {
        usize::from(self.width).pow(2) * usize::from(self.height)
    }
}
struct Search<'a> {
    world: World<'a>,
    splits: &'a HashMap<Pos, Option<Accumulator>>,
    owners: HashMap<Pos, Option<Pos>>,
    accumulators: HashMap<Pos, Option<Accumulator>>,
}
impl<'a> Search<'a> {
    fn new(world: World<'a>, splits: &'a HashMap<Pos, Option<Accumulator>>) -> Self {
        Self {
            world,
            splits,
            owners: HashMap::new(),
            accumulators: HashMap::new(),
        }
    }
    fn owner(&mut self, p: Pos) -> Option<Pos> {
        *self
            .owners
            .entry(p)
            .or_insert_with(|| controller(self.world, p))
    }
    fn acc(&mut self, p: Pos) -> Option<Accumulator> {
        if self.splits.contains_key(&p) {
            return None;
        }
        *self
            .accumulators
            .entry(p)
            .or_insert_with(|| load(self.world, p))
    }
    fn shape(&mut self, origin: Pos, width: u8) -> Shape {
        let max_height = crate::config::get().accumulator_max_height as u8;
        let mut result = Shape {
            width,
            height: 0,
            owners: Vec::new(),
        };
        let w = i32::from(width);
        let mut seen = HashSet::new();
        for y in 0..max_height {
            let mut layer = Vec::new();
            for p in parts(offset(origin, 0, i32::from(y), 0), width, 1) {
                let Some(owner) = self.owner(p) else {
                    return result;
                };
                let Some(a) = self.acc(owner) else {
                    return result;
                };
                let ow = i32::from(a.width);
                if !contains(owner, a, p)
                    || owner.x < origin.x
                    || owner.z < origin.z
                    || owner.x + ow > origin.x + w
                    || owner.z + ow > origin.z + w
                    || (owner != origin && a.width == width && a.height >= max_height)
                {
                    return result;
                }
                if seen.insert(owner) {
                    layer.push(owner)
                }
            }
            result.owners.extend(layer);
            result.height += 1;
        }
        result
    }
    fn best(&mut self, origin: Pos) -> Option<Shape> {
        if self.owner(origin)? != origin {
            return None;
        }
        let a = self.acc(origin)?;
        (1..=crate::config::get().accumulator_max_width as u8)
            .map(|w| self.shape(origin, w))
            .max_by_key(Shape::volume)
            .filter(|s| s.volume() > a.volume() || (s.volume() == a.volume() && s.width > a.width))
    }
}
/// Repartition affected groups without duplicating a controller's shared FE.
/// Split only as needed, reserve capacity for unselected survivors, and
/// conserve FE for normal formation (no removal).
fn merge(world: World<'_>, origin: Pos, shape: &Shape) -> Option<Vec<(Pos, Accumulator)>> {
    let capacity_per_block = crate::config::get().accumulator_capacity;
    let selected: HashSet<_> = parts(origin, shape.width, shape.height).collect();
    let mut joined = Accumulator {
        width: shape.width,
        height: shape.height,
        energy: 0,
    };
    let mut groups = Vec::new();
    let mut covered = HashSet::new();
    for &owner in &shape.owners {
        let a = load(world, owner)?;
        let members = live_members(world, owner, a)?;
        if members.len() != a.volume() {
            return None;
        }
        let mut remaining = Vec::new();
        for p in members {
            if selected.contains(&p) {
                if !covered.insert(p) {
                    return None;
                }
            } else {
                remaining.push(p)
            }
        }
        let capacity_left = (remaining.len() as i32).saturating_mul(capacity_per_block);
        let take = (a.energy - capacity_left)
            .max(0)
            .min(((a.volume() - remaining.len()) as i32).saturating_mul(capacity_per_block));
        let residual = a.energy - take;
        if residual > capacity_left {
            return None;
        }
        joined.energy = joined.energy.checked_add(take)?;
        groups.extend(distribute(residual, owner, &remaining));
    }
    if covered != selected || joined.energy > joined.capacity() {
        return None;
    }
    groups.push((origin, joined));
    Some(groups)
}
fn form(world: World<'_>, splits: &HashMap<Pos, Option<Accumulator>>, seeds: Vec<Pos>) {
    let max_width = crate::config::get().accumulator_max_width;
    let mut search = Search::new(world, splits);
    let mut candidates = Vec::new();
    let mut scored = HashSet::new();
    for seed in seeds {
        let mut queue = VecDeque::from([seed]);
        let mut visited = HashSet::new();
        while let Some(p) = queue.pop_front() {
            if !visited.insert(p) || search.owner(p).is_none() {
                continue;
            }
            if scored.insert(p)
                && let Some(s) = search.best(p)
            {
                candidates.push((p, s.volume()))
            }
            for next in [
                offset(p, -1, 0, 0),
                offset(p, 0, -1, 0),
                offset(p, 0, 0, -1),
            ] {
                if seed.x - next.x < max_width && seed.z - next.z < max_width {
                    queue.push_back(next)
                }
            }
        }
    }
    candidates.sort_by_key(|&(p, v)| (std::cmp::Reverse(v), part_order(p)));
    for (origin, _) in candidates {
        if let Some(shape) = search.best(origin)
            && let Some(groups) = merge(world, origin, &shape)
            && update_groups(world, &groups)
        {
            search.owners.clear();
            search.accumulators.clear();
        }
    }
}

pub fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let (loaded, mut charge_audio, mut comparator_levels) = with_runtime(world, |r| {
        if !r.healthy {
            return (Vec::new(), HashMap::new(), HashMap::new());
        }
        let mut seeds = Vec::new();
        for event in events {
            if event.reason == content::UNLOADED {
                r.loaded.remove(&event.position);
                r.charge_audio.remove(&event.position);
                r.comparator_levels.remove(&event.position);
                continue;
            }
            if !matches!(
                event.reason,
                content::STATE_CHANGED | content::LOADED | content::MOVED_STATE_CHANGED
            ) {
                continue;
            }
            if !states().contains(&event.previous) && !states().contains(&event.state) {
                continue;
            }
            if is_accumulator(world, event.position) {
                r.loaded.insert(event.position);
                if event.reason == content::LOADED || !states().contains(&event.previous) {
                    // Initialize standalone cells and normalize saved controllers
                    // after a capacity setting change. Members have a Controller
                    // tag and cannot be decoded as standalone accumulators.
                    if let Some((s, mut tag)) = snapshot(world, event.position)
                        && let Some(a) = Accumulator::from_tag(&tag)
                    {
                        let original = tag.clone();
                        a.write(&mut tag);
                        if tag != original
                            && let Ok(bytes) = fastnbt::to_bytes(&tag)
                        {
                            world.compare_entity(event.position, &s, &bytes);
                        }
                    }
                }
                if event.reason == content::LOADED || !states().contains(&event.previous) {
                    seeds.push(event.position)
                }
            } else {
                r.loaded.remove(&event.position);
                r.charge_audio.remove(&event.position);
                r.comparator_levels.remove(&event.position);
            }
        }
        if r.dirty || !seeds.is_empty() || time.is_multiple_of(20) {
            let mut owners: Vec<_> = r.splits.keys().copied().collect();
            owners.sort_by_key(|&p| part_order(p));
            for owner in owners {
                if let Some(parts) = split(world, owner, r.splits[&owner]) {
                    r.splits.remove(&owner);
                    r.dirty = true;
                    seeds.extend(parts);
                }
            }
        }
        r.save(world);
        form(world, &r.splits, seeds);
        let mut positions: Vec<_> = r.loaded.iter().copied().collect();
        positions.sort_by_key(|&p| part_order(p));
        (
            positions,
            std::mem::take(&mut r.charge_audio),
            std::mem::take(&mut r.comparator_levels),
        )
    });
    // Source actively sends only from the top and bottom of each column.
    // Release the topology mutex before entering other machine handlers.
    for p in loaded {
        let accumulator = canonical(world, p);
        let level = accumulator
            .as_ref()
            .map_or(0, |(_, _, _, a)| comparator_level(a.energy, a.capacity()));
        refresh_comparator(&mut comparator_levels, p, level, || {
            world.update_comparator_output(p)
        });
        if let Some((owner, _, _, a)) = &accumulator
            && *owner == p
            && crate::config::get().audio_enabled
        {
            let audio = charge_audio.entry(p).or_default();
            if audio.last_energy != a.energy {
                audio.last_energy = a.energy;
                audio.until = time.saturating_add(20);
            }
            let pitch = match a.volume() {
                0..=3 => 1.25,
                4..=8 => 1.,
                _ => 0.75,
            };
            crate::ambient::update(
                world,
                p,
                &mut audio.published,
                (time < audio.until).then_some(crate::ambient::Source::Charge(pitch)),
            );
        } else if let Some(mut audio) = charge_audio.remove(&p) {
            crate::ambient::update(world, p, &mut audio.published, None);
        }
        let Some((owner, _, _, a)) = accumulator else {
            continue;
        };
        if blocked(world, owner) {
            continue;
        }
        for (side, edge) in outlet_sides(p.y, owner.y, a.height) {
            if !edge {
                continue;
            }
            let other = offset(p, 0, side, 0);
            // An adjacent accumulator can be a different bank (for example
            // above a column at its configured height cap). The release
            // asks that outlet's actual energy capability. Never route
            // back into our own physical store or guess an unready owner.
            if is_accumulator(world, other)
                && canonical(world, other)
                    .is_none_or(|(target_owner, _, _, _)| target_owner == owner)
            {
                continue;
            }
            let face = if side < 0 { 1 } else { 0 };
            crate::machines::move_energy(
                world,
                p,
                face ^ 1,
                other,
                face,
                crate::config::get().accumulator_max_output,
            );
        }
    }
    if !charge_audio.is_empty() || !comparator_levels.is_empty() {
        with_runtime(world, |r| {
            r.charge_audio = charge_audio;
            r.comparator_levels = comparator_levels;
        });
    }
}
pub(crate) fn display_energy(world: World<'_>, p: Pos) -> Option<(i32, i32)> {
    let (_, _, _, a) = canonical(world, p)?;
    Some((a.energy, a.capacity()))
}

pub(crate) fn energy_quote(world: World<'_>, p: Pos, receive: bool) -> Option<(Pos, i64)> {
    let (owner, _, _, a) = canonical(world, p)?;
    if blocked(world, owner) {
        return None;
    }
    let available = if receive {
        a.capacity().saturating_sub(a.energy)
    } else {
        a.energy
    };
    let limit = if receive {
        crate::config::get().accumulator_max_input
    } else {
        crate::config::get().accumulator_max_output
    };
    Some((owner, i64::from(available.min(limit).max(0))))
}

pub(crate) fn settle(
    world: World<'_>,
    request: settlement::Request,
    decision: settlement::Decision<'_>,
) -> Option<()> {
    let port = request.port;
    let (member, tag) = snapshot(world, port)?;
    let owner = controller_from_tag(&tag, port)?;
    if request.store.pos != owner || request.store.slot != 0 {
        return None;
    }
    {
        let worlds = WORLDS.try_lock().ok()?;
        let runtime = worlds.as_ref()?.get(&world.id())?;
        if !runtime.healthy || runtime.splits.contains_key(&owner) {
            return None;
        }
    }
    let (before, mut tag) = snapshot(world, owner)?;
    let mut a = Accumulator::from_tag(&tag)?;
    let amount = i32::try_from(request.amount).ok()?;
    if !contains(owner, a, port) || a.transfer(amount, request.receive, false) != amount {
        return None;
    }
    a.write(&mut tag);
    let bytes = fastnbt::to_bytes(&tag).ok()?;
    let cells = [
        Participant {
            position: owner,
            expected: &before,
            replacement: &bytes,
        },
        Participant {
            position: port,
            expected: &member,
            replacement: &member.nbt,
        },
    ];
    decision
        .commit(&cells[..if owner == port { 1 } else { 2 }], None)
        .then_some(())
}

pub(crate) fn extract_to(
    world: World<'_>,
    p: Pos,
    amount: i32,
    sink: moddedmc_api::services::stationary_energy::Sink<'_>,
) -> i64 {
    let Some((owner, before, _, original)) = canonical(world, p) else {
        return 0;
    };
    let reserved = transfer(world, p, amount, false, false);
    if reserved <= 0 {
        return 0;
    }
    let accepted = sink.accept(i64::from(reserved));
    let refund = reserved - accepted as i32;
    if refund > 0 {
        let restored = (|| {
            let (current_owner, snapshot, mut tag, mut a) = canonical(world, p)?;
            if current_owner != owner
                || snapshot.incarnation != before.incarnation
                || a.width != original.width
                || a.height != original.height
                || blocked(world, owner)
            {
                return None;
            }
            a.energy = a.energy.checked_add(refund)?;
            if a.energy > original.energy {
                return None;
            }
            a.write(&mut tag);
            let bytes = fastnbt::to_bytes(&tag).ok()?;
            world.compare_entity(owner, &snapshot, &bytes).then_some(())
        })();
        if restored.is_none() {
            moddedmc_api::error("createaddition accumulator extraction refund failed");
        }
    }
    accepted
}

pub(crate) fn transfer(
    world: World<'_>,
    p: Pos,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    let Some((owner, s, mut tag, mut a)) = canonical(world, p) else {
        return 0;
    };
    if blocked(world, owner) {
        return 0;
    }
    let n = a.transfer(amount, receive, simulate);
    if n == 0 || simulate {
        return n;
    }
    a.write(&mut tag);
    if fastnbt::to_bytes(&tag).is_ok_and(|new| world.compare_entity(owner, &s, &new)) {
        n
    } else {
        0
    }
}

#[cfg(test)]
mod comparator_tests {
    use super::*;

    #[test]
    fn released_nested_charge_writer_keeps_strict_accumulator_decoder_and_other_keys() {
        let mut tag = Tag::from([(
            "EnergyContent".into(),
            Value::Compound(Tag::from([
                ("energy".into(), Value::Int(9)),
                ("unrelated".into(), Value::Int(77)),
            ])),
        )]);
        let expected = Accumulator::single(1);
        expected.write(&mut tag);
        let Some(Value::Compound(content)) = tag.get("EnergyContent") else {
            panic!("missing accumulator energy");
        };
        assert_eq!(content.get("energy"), Some(&Value::Int(1)));
        assert_eq!(content.get("unrelated"), Some(&Value::Int(77)));
        assert_eq!(Accumulator::from_tag(&tag), Some(expected));

        let mut malformed = content.clone();
        malformed.insert("energy".into(), Value::Long(1));
        tag.insert("EnergyContent".into(), Value::Compound(malformed.clone()));
        assert!(Accumulator::from_tag(&tag).is_none());
        malformed.remove("energy");
        tag.insert("EnergyContent".into(), Value::Compound(malformed));
        assert_eq!(Accumulator::from_tag(&tag), Some(Accumulator::single(0)));
    }

    #[test]
    fn outlets_claim_the_upward_face_first_without_opening_middle_faces() {
        assert_eq!(outlet_sides(100, 100, 1), [(1, true), (-1, true)]);
        assert_eq!(outlet_sides(100, 100, 4), [(1, false), (-1, true)]);
        assert_eq!(outlet_sides(101, 100, 4), [(1, false), (-1, false)]);
        assert_eq!(outlet_sides(103, 100, 4), [(1, true), (-1, false)]);
    }

    #[test]
    fn topology_projection_rejects_replacements_but_accepts_nbt_key_order() {
        #[derive(Serialize)]
        struct Written {
            second: i32,
            first: i32,
        }
        #[derive(Serialize)]
        struct Canonical {
            first: i32,
            second: i32,
        }
        let staged = fastnbt::to_bytes(&Written {
            second: 2,
            first: 1,
        })
        .unwrap();
        let canonical = fastnbt::to_bytes(&Canonical {
            first: 1,
            second: 2,
        })
        .unwrap();
        assert_ne!(staged, canonical);
        let mut expected: Tag = fastnbt::from_bytes(&staged).unwrap();
        let old = EntitySnapshot {
            state: 3,
            incarnation: 41,
            nbt: vec![],
        };
        let mut current = EntitySnapshot {
            state: 4,
            incarnation: 41,
            nbt: canonical,
        };
        assert!(match_written_member(&current, &old, 4, &expected));
        assert!(!match_written_member(&current, &old, 3, &expected));
        expected.insert("second".into(), Value::Long(2));
        assert!(!match_written_member(&current, &old, 4, &expected));
        expected.insert("second".into(), Value::Int(2));
        assert!(!same_value(&Value::Float(-0.0), &Value::Float(0.0)));
        let nan = Value::Double(f64::from_bits(0x7ff8_0000_0000_0042));
        assert!(same_value(&nan, &nan));
        current.incarnation = 42;
        assert!(!match_written_member(&current, &old, 4, &expected));
    }

    #[test]
    fn matches_create_fraction_conversion_at_charge_boundaries() {
        let capacity = 8_000_000;
        assert_eq!(comparator_level(0, capacity), 0);
        assert_eq!(comparator_level(1, capacity), 1);
        assert_eq!(comparator_level(3_999_999, capacity), 7);
        assert_eq!(comparator_level(4_000_000, capacity), 8);
        assert_eq!(comparator_level(7_500_000, capacity), 14);
        assert_eq!(comparator_level(capacity, capacity), 15);
        assert_eq!(comparator_level(1, 0), 0);
    }

    #[test]
    fn notifies_zero_and_nonzero_edges_without_spam_and_retries_refusal() {
        let mut levels = HashMap::new();
        let p = Pos { x: 1, y: 2, z: 3 };
        let mut calls = 0;
        refresh_comparator(&mut levels, p, 0, || {
            calls += 1;
            true
        });
        refresh_comparator(&mut levels, p, 0, || panic!("duplicate notification"));
        refresh_comparator(&mut levels, p, 8, || {
            calls += 1;
            false
        });
        assert_eq!(levels.get(&p), Some(&0));
        refresh_comparator(&mut levels, p, 8, || {
            calls += 1;
            true
        });
        refresh_comparator(&mut levels, p, 0, || {
            calls += 1;
            true
        });
        assert_eq!(levels.get(&p), Some(&0));
        assert_eq!(calls, 4);
    }
}
