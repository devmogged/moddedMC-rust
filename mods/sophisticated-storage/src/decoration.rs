//! Decoration Table: finite physical slots, fractional dye credit, recoverable output.
//! Stock named-color and uniform-material results share one journal.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    inventory_menu::{self, Access, Control, ManagedChange, ManagedSlots, Validity},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, SlotEdit, StackEdit},
};

use crate::{
    API, BLOCK_REACH_SQUARED, MENU, STORAGE_ACCESS, barrel_material, barrel_material_brush, blocks,
    cooking,
    decoration_parts::{self, DyePlan, NO_TINT},
    filters,
    inventory::{Compound, Inventory, decode_stack},
    pages::control_stack,
};

const MENU_MARKER: u64 = (1 << 62) | (1 << 61);
const MENU_MASK: u64 = 7 << 61;
const SLOTS: usize = 45;
const MATERIAL_SAMPLE: usize = 4;
const PHYSICAL_SLOTS: [usize; 11] = [0, 1, 2, 3, 4, 5, 6, 7, 25, 26, 43];
const PHYSICAL: usize = PHYSICAL_SLOTS.len();
const FACE_MODE: usize = 44;
const FACE_MODE_DATA: &str = "sophisticatedstorage:decoration_face_mode";
const FACE_INHERIT_DATA: &str = "sophisticatedstorage:decoration_face_inheritance";
// Release PartSlot order mapped to the barrel's compact face indices.
const FACE_INDICES: [usize; 7] = [6, 5, 1, 3, 4, 0, 2];
const FACE_NAMES: [&str; 7] = [
    "Top inner trim",
    "Top trim",
    "Side trim",
    "Bottom trim",
    "Top core",
    "Side core",
    "Bottom core",
];
const RESULT: usize = 8;
const MAIN: usize = 9;
const ACCENT: usize = 27;
const CREDIT: &str = "sophisticatedstorage:decoration_credit";
const MATERIAL_CREDIT: &str = "sophisticatedstorage:decoration_material_credit";
const SELECTION: &str = "sophisticatedstorage:decoration_selection";
pub(crate) const TINTS: &str = "sophisticatedstorage:decoration_tints";
pub(crate) const PAINTBRUSH: &str = "sophisticatedstorage:paintbrush";
pub(crate) const CUSTOM: &str = "minecraft:custom_data";
pub(crate) const DYE_TAGS: [&str; 3] = ["c:dyes/red", "c:dyes/green", "c:dyes/blue"];
pub(crate) const DYES: [(&str, &str, i32); 16] = [
    ("white", "White", 0xf9fffe),
    ("orange", "Orange", 0xf9801d),
    ("magenta", "Magenta", 0xc74ebd),
    ("light_blue", "Light Blue", 0x3ab3da),
    ("yellow", "Yellow", 0xfed83d),
    ("lime", "Lime", 0x80c71f),
    ("pink", "Pink", 0xf38baa),
    ("gray", "Gray", 0x474f52),
    ("light_gray", "Light Gray", 0x9d9d97),
    ("cyan", "Cyan", 0x169c9c),
    ("purple", "Purple", 0x8932b8),
    ("blue", "Blue", 0x3c44aa),
    ("brown", "Brown", 0x835432),
    ("green", "Green", 0x5e7c16),
    ("red", "Red", 0xb02e26),
    ("black", "Black", 0x1d1d21),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    pos: Pos,
    incarnation: u64,
}

impl Target {
    fn id(self) -> Option<u64> {
        (self.incarnation != 0 && self.incarnation < (1 << 61))
            .then_some(MENU_MARKER | self.incarnation)
    }

    fn encode(self) -> [u8; 24] {
        let mut out = [0; 24];
        out[..4].copy_from_slice(b"DECO");
        out[4..8].copy_from_slice(&self.pos.x.to_le_bytes());
        out[8..12].copy_from_slice(&self.pos.y.to_le_bytes());
        out[12..16].copy_from_slice(&self.pos.z.to_le_bytes());
        out[16..24].copy_from_slice(&self.incarnation.to_le_bytes());
        out
    }

    fn decode(input: &[u8]) -> Option<Self> {
        if input.len() != 24 || input.get(..4)? != b"DECO" {
            return None;
        }
        Some(Self {
            pos: Pos {
                x: i32::from_le_bytes(input.get(4..8)?.try_into().ok()?),
                y: i32::from_le_bytes(input.get(8..12)?.try_into().ok()?),
                z: i32::from_le_bytes(input.get(12..16)?.try_into().ok()?),
            },
            incarnation: u64::from_le_bytes(input.get(16..24)?.try_into().ok()?),
        })
    }

    fn reachable(self, player: &Player<'_>) -> bool {
        let at = player.position();
        let dx = at.x - f64::from(self.pos.x) - 0.5;
        let dy = at.y - f64::from(self.pos.y) - 0.5;
        let dz = at.z - f64::from(self.pos.z) - 0.5;
        dx * dx + dy * dy + dz * dz <= BLOCK_REACH_SQUARED
    }

    fn read(self, world: World<'_>) -> Option<(EntitySnapshot, Inventory)> {
        let saved = world.entity_snapshot(self.pos)?;
        if self.incarnation != saved.incarnation || !is_state(saved.state) {
            return None;
        }
        let inv = Inventory::read(&saved.nbt, PHYSICAL)?;
        (filters::item_id(inv.entity_data()) == Some(crate::release_catalog::DECORATION_TABLE))
            .then_some((saved, inv))
    }
}

#[derive(Clone)]
struct OpenView {
    target: Target,
    displayed_state: u32,
    displayed: Vec<u8>,
}

type Views = HashMap<(usize, u64), OpenView>;
type Refreshes = HashSet<(usize, u64)>;
static VIEWS: LazyLock<Mutex<Views>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static REFRESH: LazyLock<Mutex<Refreshes>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static HAS_REFRESH: AtomicBool = AtomicBool::new(false);
static STATES: OnceLock<[u32; 4]> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::tags::require()?;
    player_transactions::require_archive_transfers()?;
    inventory_menu::require_cursor()?;
    inventory_menu::require_result_actions()?;
    multi_entity_cas::require_menu()?;
    Ok(())
}

pub(crate) fn is_menu(inventory: u64) -> bool {
    inventory & MENU_MASK == MENU_MARKER
}

pub(crate) fn is_state(state: u32) -> bool {
    if let Some(states) = STATES.get() {
        return states.contains(&state);
    }
    let Some(api) = API.get() else { return false };
    let ids = ["north", "east", "south", "west"].map(|facing| {
        api.content.state(&format!(
            "{}[facing={facing}]",
            crate::release_catalog::DECORATION_TABLE
        ))
    });
    if let [Some(north), Some(east), Some(south), Some(west)] = ids {
        return STATES
            .get_or_init(|| [north, east, south, west])
            .contains(&state);
    }
    api.content
        .describe_state(state)
        .is_some_and(|id| id.split('[').next() == Some(crate::release_catalog::DECORATION_TABLE))
}

fn accepted(slot: usize, raw: &[u8]) -> Option<bool> {
    let stack = decode_stack(raw)?;
    let id = filters::item_id(&stack)?;
    Some(match slot {
        // Optional Backpacks workpiece is matched by exact item ID; no hard dependency.
        0 => {
            id == PAINTBRUSH
                || id == sleeping::ITEM
                || barrel_material_brush::simple_holder_item(id)
                || blocks::STORAGE.iter().any(|block| block.id == id)
        }
        slot if PHYSICAL_SLOTS[MATERIAL_SAMPLE..].contains(&slot) => {
            barrel_material::sample(raw).is_some()
        }
        1..MATERIAL_SAMPLE => {
            moddedmc_api::tags::require()
                .ok()?
                .contains("item", DYE_TAGS[slot - 1], id)
        }
        _ => false,
    })
}

pub(crate) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> Option<bool> {
    Target::decode(context)?;
    Some(accepted(usize::from(slot), stack).unwrap_or(false))
}

pub(crate) fn routes(context: &[u8], stack: &[u8]) -> Option<u64> {
    Target::decode(context)?;
    // The release checks the first decorative slot, then quick-moves over
    // the full decorative range in forward order. All seven real sample
    // cells are filtered by the managed view; uniform costing still reads
    // only the primary cell and never spends parked secondary samples.
    if accepted(MATERIAL_SAMPLE, stack) == Some(true) {
        return Some(material_routes());
    }
    Some((0..MATERIAL_SAMPLE).fold(0, |mask, i| {
        mask | (u64::from(accepted(i, stack) == Some(true)) << i)
    }))
}

fn material_routes() -> u64 {
    PHYSICAL_SLOTS[MATERIAL_SAMPLE..]
        .iter()
        .fold(0, |mask, &slot| mask | (1 << slot))
}

pub(crate) fn array<const N: usize>(
    data: &Compound,
    key: &str,
    empty: [i32; N],
) -> Option<[i32; N]> {
    match data.get(key) {
        None => Some(empty),
        Some(Value::IntArray(values)) => values.iter().copied().collect::<Vec<_>>().try_into().ok(),
        _ => None,
    }
}

pub(crate) fn colors(data: &Compound, key: &str) -> Option<[i32; 2]> {
    let values = array(data, key, [NO_TINT; 2])?;
    values
        .iter()
        .all(|n| (NO_TINT..=0x00ff_ffff).contains(n))
        .then_some(values)
}

pub(crate) fn set_array<const N: usize>(data: &mut Compound, key: &str, values: [i32; N]) {
    data.insert(
        key.into(),
        Value::IntArray(fastnbt::IntArray::new(values.to_vec())),
    );
}

pub(crate) fn compound_at_mut<'a>(root: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match root
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(data) => Some(data),
        _ => None,
    }
}

pub(crate) fn item_colors(item: &Compound) -> Option<[i32; 2]> {
    let Some(components) = item.get("components") else {
        return Some([NO_TINT; 2]);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let Some(custom) = components.get(CUSTOM) else {
        return Some([NO_TINT; 2]);
    };
    let Value::Compound(data) = custom else {
        return None;
    };
    colors(data, TINTS)
}

pub(crate) fn tint_item(item: &mut Compound, tints: [i32; 2]) -> Option<()> {
    let comps = compound_at_mut(item, "components")?;
    let data = compound_at_mut(comps, CUSTOM)?;
    set_array(data, TINTS, tints);
    Some(())
}

pub(crate) fn placed(event: &mut BlockItemPlaced<'_>) {
    let apply = || {
        blocks::storage(event.state)?;
        let item = decode_stack(event.original)?;
        let tints = item_colors(&item)?;
        if tints == [NO_TINT; 2] {
            return None;
        }
        let saved = event.world.entity_snapshot(event.position)?;
        blocks::storage(saved.state)?;
        let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
        set_array(&mut data, TINTS, tints);
        let bytes = fastnbt::to_bytes(&data).ok()?;
        event
            .world
            .compare_entity(event.position, &saved, &bytes)
            .then_some(())
    };
    let _ = apply();
}

pub(crate) fn decorate_drop(stack: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    let data: Compound = fastnbt::from_bytes(saved).ok()?;
    let tints = colors(&data, TINTS)?;
    let mut item = decode_stack(stack)?;
    let materials = crate::barrel_material::decorate_drop(&mut item, &data).is_some();
    if tints != [NO_TINT; 2] {
        tint_item(&mut item, tints)?;
    } else if !materials {
        return None;
    }
    cooking::bytes(&item)
}

pub(crate) fn break_contents(saved: &EntitySnapshot) -> Option<Vec<Vec<u8>>> {
    let inv = Inventory::read(&saved.nbt, PHYSICAL)?;
    Some(
        inv.page_stacks(0..PHYSICAL)?
            .into_iter()
            .flatten()
            .collect(),
    )
}

pub(crate) fn table_drop() -> Option<Vec<u8>> {
    cooking::bytes(&Compound::from([
        (
            "id".into(),
            Value::String(crate::release_catalog::DECORATION_TABLE.into()),
        ),
        ("count".into(), Value::Int(1)),
    ]))
}

/// The release's brush stencil is configured, not painted: table dye slots
/// and table credit are untouched, and an unset channel retains its old value.
fn program_brush(before: [i32; 2], selected: [i32; 2], credit: [u8; 3]) -> Option<DyePlan> {
    if selected == [NO_TINT; 2]
        || selected == before
        || credit
            .into_iter()
            .any(|n| n >= decoration_parts::ITEM_PARTS)
    {
        return None;
    }
    let colors = std::array::from_fn(|i| {
        if selected[i] == NO_TINT {
            before[i]
        } else {
            selected[i]
        }
    });
    Some(DyePlan {
        colors,
        parts: [0; 3],
        dye_items: [0; 3],
        remaining_credit: credit,
    })
}

enum ResultPayment {
    Dye(DyePlan),
    BrushSample,
    Material {
        debits: [u32; 7],
        credits: BTreeMap<&'static str, u32>,
    },
}

fn face_mode(data: &Compound) -> Option<bool> {
    match data.get(FACE_MODE_DATA) {
        None | Some(Value::Byte(0)) => Some(false),
        Some(Value::Byte(1)) => Some(true),
        _ => None,
    }
}

fn face_mask(data: &Compound) -> Option<u8> {
    match data.get(FACE_INHERIT_DATA) {
        None => Some(0x7f),
        Some(Value::Int(n)) if (0..=0x7f).contains(n) => Some(*n as u8),
        _ => None,
    }
}

fn face_selection<'a>(raw: [Option<&'a str>; 7], inherit: u8) -> barrel_material::Leaves<'a> {
    let mut selected = [None; 7];
    // The trim chain branches at the top trim: bottom trim inherits side
    // trim, while top core inherits top trim before continuing to side/core.
    for (face, index) in FACE_INDICES.into_iter().enumerate() {
        let source = [None, Some(6), Some(5), Some(1), Some(5), Some(4), Some(0)][face];
        selected[index] = raw[face].or_else(|| {
            (inherit & (1 << face) != 0)
                .then(|| source.and_then(|source| selected[source]))
                .flatten()
        });
    }
    selected
}

type MaterialSamples = [Option<(&'static str, u32)>; 7];

fn material_samples(inv: &Inventory, faces: bool) -> Option<MaterialSamples> {
    let mut samples = [None; 7];
    let count = if faces { 7 } else { 1 };
    for (index, slot) in samples.iter_mut().take(count).enumerate() {
        if let Some((count, raw)) = inv.preview(MATERIAL_SAMPLE + index) {
            *slot = Some((barrel_material::sample(&raw)?, count));
        }
    }
    Some(samples)
}

fn material_payment(
    data: &Compound,
    samples: MaterialSamples,
    costs: BTreeMap<&'static str, u32>,
) -> Option<ResultPayment> {
    let prior_credit = match data.get(MATERIAL_CREDIT) {
        None => None,
        Some(Value::Compound(data)) => Some(data),
        _ => return None,
    };
    let mut debits = [0; 7];
    let mut credits = BTreeMap::new();
    for (id, needed) in costs {
        let credit = match prior_credit.and_then(|data| data.get(id)) {
            None => 0,
            Some(Value::Int(value)) => u32::try_from(*value).ok()?,
            Some(_) => return None,
        };
        let (mut blocks, credit) = barrel_material_brush::payment(needed, credit)?;
        for (index, sample) in samples.iter().enumerate() {
            if let Some((sample, count)) = sample
                && *sample == id
            {
                debits[index] = blocks.min(*count);
                blocks -= debits[index];
            }
        }
        if blocks != 0 {
            return None;
        }
        credits.insert(id, credit);
    }
    Some(ResultPayment::Material { debits, credits })
}

fn material_result(
    inv: &Inventory,
    mut item: Compound,
    samples: MaterialSamples,
    faces: bool,
) -> Option<(Compound, ResultPayment)> {
    let item_id = filters::item_id(&item)?;
    let costs = if barrel_material_brush::simple_holder_item(item_id) {
        if faces {
            return None;
        }
        let (id, _) = samples[0]?;
        match barrel_material::custom(&item)?.and_then(|d| d.get(barrel_material_brush::SIMPLE)) {
            Some(Value::String(prior)) if prior.as_str() == id => return None,
            Some(Value::String(prior)) if barrel_material::approved(prior) => {}
            Some(_) => return None,
            None => {}
        }
        let parts = compound_at_mut(compound_at_mut(&mut item, "components")?, CUSTOM)?;
        parts.insert(
            barrel_material_brush::SIMPLE.into(),
            Value::String(id.into()),
        );
        BTreeMap::from([(id, barrel_material_brush::PARTS_PER_BLOCK)])
    } else {
        let brush = item_id == PAINTBRUSH;
        if !brush
            && (item_colors(&item)? != [NO_TINT; 2]
                || !blocks::STORAGE.iter().any(|b| {
                    b.id == item_id && b.family == blocks::Family::Barrel && !b.is_limited()
                }))
        {
            return None;
        }
        let selected = if faces {
            face_selection(
                samples.map(|s| s.map(|(id, _)| id)),
                face_mask(inv.entity_data())?,
            )
        } else {
            [Some(samples[0]?.0); 7]
        };
        let previous = match barrel_material::custom(&item)?
            .and_then(|data| data.get(barrel_material::MATERIALS))
        {
            None => [None; 7],
            Some(Value::Compound(map)) => barrel_material::inflate(map)?,
            Some(_) => return None,
        };
        let applied = if brush {
            selected
        } else {
            std::array::from_fn(|i| selected[i].or(previous[i]))
        };
        if previous == applied || applied.iter().all(Option::is_none) {
            return None;
        }
        let costs = barrel_material_brush::costs(previous, selected);
        let applied = barrel_material::compact(applied);
        barrel_material::write_item(&mut item, applied)?;
        if brush {
            tint_item(&mut item, [NO_TINT; 2])?;
            return Some((item, ResultPayment::BrushSample));
        }
        costs
    };
    Some((item, material_payment(inv.entity_data(), samples, costs)?))
}
// The shared table selection survives workpiece changes. Sleeping Upgrades do
// not accept material or accent inputs: parked samples must remain untouched.
mod sleeping {
    use super::*;

    pub(super) const ITEM: &str = "sophisticatedbackpacks:sleeping_upgrade";
    pub(super) const PREVIEW: &str = "sophisticatedbackpacks:sleeping_bag_preview";
    const COLOR: &str = "sophisticatedbackpacks:sleeping_bag_color";
    const DEPLOYMENT: &str = "sophisticatedbackpacks:sleeping_bag_deployment";
    // The Backpacks port uses the same default when it unfolds an unpainted bag.
    pub(super) const DEFAULT_COLOR: i32 = 7_308_696;

    pub(super) fn color(item: &Compound) -> Option<i32> {
        let data = barrel_material::custom(item)?;
        if data.is_some_and(|d| d.contains_key(DEPLOYMENT)) {
            return None;
        }
        match data.and_then(|d| d.get(COLOR)) {
            None => Some(DEFAULT_COLOR),
            Some(Value::Int(rgb)) => Some(rgb & 0x00ff_ffff),
            _ => None,
        }
    }

    pub(super) fn preview_stack(rgb: i32) -> Option<Vec<u8>> {
        let argb = rgb | 0xff00_0000_u32 as i32;
        let stack = fastnbt::nbt!({
            "id": PREVIEW,
            "count": 1i32,
            "components": { "minecraft:custom_model_data": { "colors": [argb] } }
        });
        fastnbt::to_bytes(&stack).ok()
    }

    pub(super) fn finish(
        mut item: Compound,
        selection: [i32; 2],
        credit: [u8; 3],
        stock: [u32; 3],
    ) -> Option<(Compound, ResultPayment)> {
        let quote =
            decoration_parts::single_main(color(&item)?, selection[0], credit, stock).ok()?;
        let components = compound_at_mut(&mut item, "components")?;
        components.remove("!minecraft:custom_data");
        compound_at_mut(components, CUSTOM)?.insert(COLOR.into(), Value::Int(quote.colors[0]));
        Some((item, ResultPayment::Dye(quote)))
    }
}

fn sleeping_workpiece(inv: &Inventory) -> Option<Compound> {
    let (_, raw) = inv.preview(0)?;
    let stack = decode_stack(&raw)?;
    (filters::item_id(&stack)? == sleeping::ITEM).then_some(stack)
}

fn table_stock(inv: &Inventory) -> [u32; 3] {
    std::array::from_fn(|i| {
        inv.preview(i + 1)
            .filter(|(_, dye)| accepted(i + 1, dye) == Some(true))
            .map_or(0, |(count, _)| count)
    })
}

fn preview(inv: &Inventory) -> Option<(Compound, ResultPayment)> {
    let (_, source) = inv.preview(0)?;
    if accepted(0, &source) != Some(true) {
        return None;
    }
    let mut item = decode_stack(&source)?;
    let id = filters::item_id(&item)?;
    let is_sleeping = id == sleeping::ITEM;
    if !is_sleeping {
        let faces = face_mode(inv.entity_data())?;
        let samples = material_samples(inv, faces)?;
        if faces || samples[0].is_some() {
            return material_result(inv, item, samples, faces);
        }
    }
    let credit = array(inv.entity_data(), CREDIT, [0; 3])?;
    let credit = credit.map(|n| u8::try_from(n).unwrap_or(u8::MAX));
    let selected = colors(inv.entity_data(), SELECTION)?;
    if is_sleeping {
        return sleeping::finish(item, selected, credit, table_stock(inv));
    }
    let before = item_colors(&item)?;
    let brush = id == PAINTBRUSH;
    if !brush
        && (barrel_material_brush::simple_holder_item(id)
            || barrel_material::custom(&item)?
                .is_some_and(|data| data.contains_key(barrel_material::MATERIALS)))
    {
        return None;
    }
    let plan = if brush {
        program_brush(before, selected, credit)?
    } else {
        decoration_parts::plan(before, selected, [true; 2], credit, table_stock(inv)).ok()?
    };
    tint_item(&mut item, plan.colors)?;
    if brush {
        compound_at_mut(compound_at_mut(&mut item, "components")?, CUSTOM)?
            .remove(crate::barrel_material::MATERIALS);
    }
    Some((item, ResultPayment::Dye(plan)))
}

fn material_slot_count(source: &Compound) -> usize {
    let Some(id) = filters::item_id(source) else {
        return 0;
    };
    if barrel_material_brush::simple_holder_item(id) {
        return 1;
    }
    if id == PAINTBRUSH
        || (item_colors(source) == Some([NO_TINT; 2])
            && blocks::STORAGE.iter().any(|block| {
                block.id == id && block.family == blocks::Family::Barrel && !block.is_limited()
            }))
    {
        7
    } else {
        0
    }
}

fn access(inv: &Inventory) -> [Access; SLOTS] {
    let count = inv
        .preview(0)
        .and_then(|(_, raw)| decode_stack(&raw))
        .map_or(0, |source| material_slot_count(&source));
    let mut out = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    for (index, slot) in PHYSICAL_SLOTS.into_iter().enumerate() {
        out[slot] = if index < MATERIAL_SAMPLE + count {
            STORAGE_ACCESS
        } else {
            // Changing the workpiece must not strand an already-saved sample
            // from the previously active material layout.
            Access {
                take: true,
                insert: false,
            }
        };
    }
    out
}

fn projection(inv: &Inventory, sleeping_preview_registered: bool) -> Option<Vec<Option<Vec<u8>>>> {
    let mut out = vec![None; SLOTS];
    for (slot, stack) in PHYSICAL_SLOTS
        .into_iter()
        .zip(inv.page_stacks(0..PHYSICAL)?)
    {
        out[slot] = stack;
    }
    for (i, (dye, name, _)) in DYES.into_iter().enumerate() {
        let item = format!("minecraft:{dye}_dye");
        out[MAIN + i] = Some(control_stack(&item, &format!("Main: {name}"))?);
        out[ACCENT + i] = Some(control_stack(&item, &format!("Accent: {name}"))?);
    }
    let faces = face_mode(inv.entity_data())?;
    out[FACE_MODE] = Some(control_stack(
        "minecraft:item_frame",
        if faces {
            "Use uniform material or dyes"
        } else {
            "Edit individual barrel faces"
        },
    )?);
    if let Some(item) = sleeping_workpiece(inv) {
        let original = sleeping::color(&item);
        out[FACE_MODE] = if sleeping_preview_registered {
            original.and_then(|original| {
                let selected = colors(inv.entity_data(), SELECTION)?[0];
                sleeping::preview_stack(if selected == NO_TINT {
                    original
                } else {
                    selected
                })
            })
        } else {
            None
        };
        out[ACCENT..ACCENT + DYES.len()].fill(None);
        if original.is_none() {
            out[MAIN..MAIN + DYES.len()].fill(None);
        }
    } else if faces {
        out[MAIN..MAIN + DYES.len()].fill(None);
        out[ACCENT..ACCENT + DYES.len()].fill(None);
        let mask = face_mask(inv.entity_data())?;
        for (face, name) in FACE_NAMES.into_iter().enumerate() {
            let status = if mask & (1 << face) != 0 {
                "inherit"
            } else {
                "no inheritance"
            };
            out[MAIN + face] = Some(control_stack(
                "minecraft:lever",
                &format!(
                    "{name}: {status} (sample slot {})",
                    PHYSICAL_SLOTS[MATERIAL_SAMPLE + face] + 1
                ),
            )?);
        }
    }
    out[RESULT] = preview(inv).and_then(|(result, _)| cooking::bytes(&result));
    Some(out)
}

fn controls() -> Vec<Control> {
    [RESULT, FACE_MODE]
        .into_iter()
        .chain(MAIN..MAIN + DYES.len())
        .chain(ACCENT..ACCENT + DYES.len())
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect()
}

fn open(world: World<'_>, player: &Player<'_>, target: Target) -> Option<()> {
    let api = API.get()?;
    let menu = *MENU.get()?;
    let id = target.id()?;
    if !target.reachable(player) {
        return None;
    }
    let (saved, inv) = target.read(world)?;
    let preview_registered = api.stacks.registry_id(sleeping::PREVIEW).is_some();
    let stacks = projection(&inv, preview_registered)?;
    if api.menus.is_open(world, menu, id)
        && observed(world, id).is_some_and(|old| !same_as_displayed(&old, &saved))
    {
        refresh(world, id)?;
    }
    if !api.menus.open(
        player,
        menu,
        id,
        "Decoration Table",
        ManagedSlots {
            world,
            access: &access(&inv),
            controls: &controls(),
            context: &target.encode(),
        },
        || Some(stacks),
    ) {
        return None;
    }
    VIEWS.lock().ok()?.insert(
        (world.id(), id),
        OpenView {
            target,
            displayed_state: saved.state,
            displayed: saved.nbt,
        },
    );
    inventory_menu::require_result_actions()
        .ok()?
        .allow(player, menu, id, 1 << RESULT)
        .then_some(())
}

pub(crate) fn use_block(event: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !is_state(event.state) {
        return None;
    }
    if !event.main_hand || event.sneaking && event.with_item {
        return Some(BlockUseResult::Pass);
    }
    if event.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let result = (|| {
        let player = event.player?.as_player()?;
        let saved = event.world.entity_snapshot(event.position)?;
        if saved.state != event.state {
            return None;
        }
        open(
            event.world,
            &player,
            Target {
                pos: event.position,
                incarnation: saved.incarnation,
            },
        )
    })();
    Some(if result.is_some() {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    Target::decode(event.context).is_some_and(|target| {
        target.id() == Some(event.inventory)
            && target.reachable(&event.player)
            && target.read(event.world).is_some()
    })
}

fn refresh_later(world: World<'_>, id: u64) {
    if let Ok(mut pending) = REFRESH.lock() {
        pending.insert((world.id(), id));
        HAS_REFRESH.store(true, Ordering::Relaxed);
    }
}

fn dormant_sample_edit(before: Option<&[u8]>, after: Option<&[u8]>) -> bool {
    if before == after || after.is_none() {
        return true;
    }
    let Some((before, after)) = before
        .and_then(decode_stack)
        .zip(after.and_then(decode_stack))
    else {
        return false;
    };
    let Some((old_count, new_count)) = cooking::count(&before).zip(cooking::count(&after)) else {
        return false;
    };
    new_count < old_count && crate::workstation::same_item(&before, &after)
}

pub(crate) fn change(mut event: ManagedChange<'_>) {
    let mut edit = || -> Option<()> {
        let target = Target::decode(event.context)?;
        let id = target.id()?;
        let world = event.change.world;
        if event.change.inventory != id
            || event.change.slots().len() != SLOTS
            || event.change.overflow().len() != 0
        {
            return None;
        }
        let (saved, mut inv) = target.read(world)?;
        let prior: Vec<_> = event.change.before_slots()?.collect();
        let next: Vec<_> = event.change.slots().collect();
        if prior.len() != SLOTS
            || !inv.matches_page(
                0..PHYSICAL,
                PHYSICAL_SLOTS.into_iter().map(|slot| prior[slot]),
            )
        {
            return None;
        }
        let current_access = access(&inv);
        for slot in 0..SLOTS {
            if prior[slot] == next[slot] {
                continue;
            }
            if !PHYSICAL_SLOTS.contains(&slot) {
                return None;
            }
            if current_access[slot].insert {
                if next[slot].is_some_and(|raw| accepted(slot, raw) != Some(true)) {
                    return None;
                }
            } else if !dormant_sample_edit(prior[slot], next[slot]) {
                // The live source can have changed before the viewer refresh.
                // Never admit an inactive insert, even from a former layout.
                return None;
            }
        }
        inv.replace_page(
            0..PHYSICAL,
            PHYSICAL_SLOTS.into_iter().map(|slot| next[slot]),
        )?;
        let bytes = inv.encode()?;
        event
            .commit_block_entity(target.pos, &saved, &bytes)
            .then_some(())?;
        refresh_later(world, id);
        Some(())
    };
    let _ = edit();
}

fn observed(world: World<'_>, key: u64) -> Option<OpenView> {
    VIEWS.lock().ok()?.get(&(world.id(), key)).cloned()
}

fn same_as_displayed(view: &OpenView, saved: &EntitySnapshot) -> bool {
    view.displayed_state == saved.state && view.displayed == saved.nbt
}

fn refresh(world: World<'_>, id: u64) -> Option<()> {
    let view = observed(world, id)?;
    let api = API.get()?;
    let menu = *MENU.get()?;
    if !api.menus.is_open(world, menu, id) {
        VIEWS.lock().ok()?.remove(&(world.id(), id));
        return None;
    }
    let (saved, inv) = view.target.read(world)?;
    let preview_registered = api.stacks.registry_id(sleeping::PREVIEW).is_some();
    let stacks = projection(&inv, preview_registered)?;
    if !api
        .menus
        .mutate(world, menu, id, &access(&inv), &stacks, || {
            world
                .entity_snapshot(view.target.pos)
                .is_some_and(|current| {
                    current.state == saved.state
                        && current.incarnation == saved.incarnation
                        && current.nbt == saved.nbt
                })
        })
    {
        refresh_later(world, id);
        return None;
    }
    VIEWS.lock().ok()?.insert(
        (world.id(), id),
        OpenView {
            target: view.target,
            displayed_state: saved.state,
            displayed: saved.nbt,
        },
    );
    Some(())
}

pub(crate) fn tick(world: World<'_>, time: u64) {
    if HAS_REFRESH.load(Ordering::Relaxed) {
        let ready = REFRESH
            .lock()
            .ok()
            .map(|mut queue| {
                let current = queue
                    .iter()
                    .filter(|(id, _)| *id == world.id())
                    .copied()
                    .collect::<Vec<_>>();
                for key in &current {
                    queue.remove(key);
                }
                HAS_REFRESH.store(!queue.is_empty(), Ordering::Relaxed);
                current
            })
            .unwrap_or_default();
        for (_, id) in ready {
            let _ = refresh(world, id);
        }
    }
    if time.is_multiple_of(200) {
        let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
            return;
        };
        let ids = VIEWS
            .lock()
            .ok()
            .map(|views| {
                views
                    .keys()
                    .filter_map(|&(world_id, id)| (world_id == world.id()).then_some(id))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for id in ids {
            if !api.menus.is_open(world, menu, id)
                && let Ok(mut views) = VIEWS.lock()
            {
                views.remove(&(world.id(), id));
            }
        }
    }
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    tag: u64,
    id: u64,
    quick: bool,
) -> Option<()> {
    let open = observed(world, id)?;
    if !open.target.reachable(player) {
        return None;
    }
    let menu = *MENU.get()?;
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, id)?;
    let (saved, mut inv) = open.target.read(world)?;
    if !same_as_displayed(&open, &saved) {
        refresh_later(world, id);
        return None;
    }
    let slot = usize::try_from(tag).ok()?;
    if slot == RESULT {
        result(
            world,
            menu,
            entity,
            id,
            open.target,
            &saved,
            &mut inv,
            &cursor,
            quick,
        )?;
    } else {
        if quick || !cursor.is_empty() {
            return None;
        }
        let sleeping = sleeping_workpiece(&inv);
        if let Some(item) = &sleeping
            && (!(MAIN..MAIN + DYES.len()).contains(&slot) || sleeping::color(item).is_none())
        {
            return None;
        }
        if slot == FACE_MODE {
            let mode = face_mode(inv.entity_data())?;
            inv.entity_data_mut()
                .insert(FACE_MODE_DATA.into(), Value::Byte(i8::from(!mode)));
        } else if sleeping.is_none() && face_mode(inv.entity_data())? {
            let face = slot.checked_sub(MAIN).filter(|&i| i < FACE_INDICES.len())?;
            let mut mask = face_mask(inv.entity_data())?;
            mask ^= 1 << face;
            inv.entity_data_mut()
                .insert(FACE_INHERIT_DATA.into(), Value::Int(i32::from(mask)));
        } else {
            let (component, swatch) =
                if let Some(i) = slot.checked_sub(MAIN).filter(|i| *i < DYES.len()) {
                    (0, i)
                } else {
                    (1, slot.checked_sub(ACCENT).filter(|i| *i < DYES.len())?)
                };
            let mut colors = colors(inv.entity_data(), SELECTION)?;
            let value = DYES[swatch].2;
            colors[component] = if colors[component] == value {
                NO_TINT
            } else {
                value
            };
            set_array(inv.entity_data_mut(), SELECTION, colors);
        }
        let replacement = inv.encode()?;
        world
            .compare_entity(open.target.pos, &saved, &replacement)
            .then_some(())?;
    }
    refresh_later(world, id);
    Some(())
}

#[allow(clippy::too_many_arguments)]
fn result(
    world: World<'_>,
    menu: inventory_menu::MenuKind,
    entity: Entity<'_>,
    id: u64,
    target: Target,
    saved: &EntitySnapshot,
    inv: &mut Inventory,
    cursor: &[u8],
    quick: bool,
) -> Option<()> {
    let (item, plan) = preview(inv)?;

    let raw = cooking::bytes(&item)?;
    let native = API.get()?.stacks.info(&raw)?.max_count;
    let inventory = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(entity)?;
    if cursor != inventory.cursor || native == 0 {
        return None;
    }
    let mut player_after = inventory.slots.clone();
    let cursor_after = if quick {
        if crate::workstation::player_insert(&mut player_after, &item, native, None)? != 0 {
            return None;
        }
        cursor.to_vec()
    } else {
        let count = if cursor.is_empty() {
            1
        } else {
            let existing = decode_stack(cursor)?;
            if !crate::workstation::same_item(&existing, &item) {
                return None;
            }
            cooking::count(&existing)?.checked_add(1)?
        };
        if count > native {
            return None;
        }
        cooking::bytes(&crate::workstation::amount(&item, count)?)?
    };
    let (_, source) = inv.preview(0)?;
    inv.take(0, 1, Some(&source))?;
    match plan {
        ResultPayment::BrushSample => {}
        ResultPayment::Dye(plan) => {
            debug_assert!(plan.parts.iter().sum::<u8>() <= decoration_parts::ITEM_PARTS);
            debug_assert!(plan.parts != [0; 3] || filters::item_id(&item) == Some(PAINTBRUSH));
            for (i, units) in plan.dye_items.into_iter().enumerate() {
                if units > 0 {
                    let (_, dye) = inv.preview(i + 1)?;
                    inv.take(i + 1, u32::from(units), Some(&dye))?;
                }
            }
            set_array(
                inv.entity_data_mut(),
                CREDIT,
                plan.remaining_credit.map(i32::from),
            );
        }
        ResultPayment::Material { debits, credits } => {
            for (index, blocks) in debits.into_iter().enumerate() {
                if blocks > 0 {
                    let slot = MATERIAL_SAMPLE + index;
                    let (_, sample) = inv.preview(slot)?;
                    inv.take(slot, blocks, Some(&sample))?;
                }
            }
            let data = compound_at_mut(inv.entity_data_mut(), MATERIAL_CREDIT)?;
            for (id, credit) in credits {
                if credit == 0 {
                    data.remove(id);
                } else {
                    data.insert(id.into(), Value::Int(credit as i32));
                }
            }
        }
    }
    let replacement = inv.encode()?;
    let slots = inventory
        .slots
        .iter()
        .zip(&player_after)
        .enumerate()
        .filter(|(i, (before, after))| *i == usize::from(inventory.selected) || before != after)
        .map(|(i, (before, after))| SlotEdit {
            slot: i as u32,
            expected: before,
            replacement: after,
        })
        .collect::<Vec<_>>();
    multi_entity_cas::require_menu()
        .ok()?
        .compare(
            world,
            entity,
            multi_entity_cas::MenuEdit {
                menu: (menu, id),
                selected: inventory.selected,
                cursor: StackEdit {
                    expected: cursor,
                    replacement: &cursor_after,
                },
                slots: &slots,
                cells: &[Participant {
                    position: target.pos,
                    expected: saved,
                    replacement: &replacement,
                }],
                archive: None,
                drops: &[],
            },
        )
        .then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bed_workpiece(data: Compound) -> Compound {
        Compound::from([
            ("id".into(), Value::String(sleeping::ITEM.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([
                    ("minecraft:item_name".into(), Value::String("keep".into())),
                    (CUSTOM.into(), Value::Compound(data)),
                ])),
            ),
        ])
    }

    #[test]
    fn sleeping_upgrade_pays_all_24_parts_on_main_and_preserves_its_components() {
        let item = bed_workpiece(Compound::from([("Marker".into(), Value::Int(42701))]));
        assert_eq!(accepted(0, &cooking::bytes(&item).unwrap()), Some(true));
        assert_eq!(material_slot_count(&item), 0);
        let (actual, ResultPayment::Dye(plan)) =
            sleeping::finish(item.clone(), [0x00ff00, 0xff0000], [0; 3], [0, 1, 0]).unwrap()
        else {
            panic!("expected a paid tint");
        };
        let mut want = item.clone();
        compound_at_mut(compound_at_mut(&mut want, "components").unwrap(), CUSTOM)
            .unwrap()
            .insert(
                "sophisticatedbackpacks:sleeping_bag_color".into(),
                Value::Int(0x00ff00),
            );
        assert_eq!(actual, want);
        assert_eq!(plan.colors, [0x00ff00, NO_TINT]);
        assert_eq!(plan.parts, [0, 24, 0]);
        assert_eq!(plan.dye_items, [0, 1, 0]);
        assert_eq!(plan.remaining_credit, [0; 3]);
        assert!(sleeping::finish(actual, [0x00ff00, 0], [0; 3], [1; 3]).is_none());
        assert!(sleeping::finish(item.clone(), [NO_TINT, 1], [0; 3], [1; 3]).is_none());
        assert!(
            sleeping::finish(item.clone(), [sleeping::DEFAULT_COLOR, 1], [0; 3], [1; 3]).is_none()
        );
        assert!(sleeping::finish(item, [0x00ff00, 1], [0, 23, 0], [1, 0, 1]).is_none());
    }

    #[test]
    fn sleeping_upgrade_refuses_deployed_or_malformed_color_without_replacing_state() {
        for (key, value) in [
            (
                "sophisticatedbackpacks:sleeping_bag_deployment",
                Value::Compound(Compound::new()),
            ),
            (
                "sophisticatedbackpacks:sleeping_bag_color",
                Value::String("red".into()),
            ),
        ] {
            let item = bed_workpiece(Compound::from([(key.into(), value)]));
            assert!(sleeping::finish(item, [0xff0000, NO_TINT], [0; 3], [1; 3]).is_none());
        }
    }

    #[test]
    fn programming_brush_keeps_saved_parts_and_unset_channel_without_dye_debit() {
        let quote = program_brush([0xff0000, 0x0000ff], [0x00ff00, NO_TINT], [7, 10, 0]).unwrap();
        assert_eq!(quote.colors, [0x00ff00, 0x0000ff]);
        assert_eq!(quote.remaining_credit, [7, 10, 0]);
        assert_eq!(quote.parts, [0; 3]);
        assert_eq!(quote.dye_items, [0; 3]);
        assert!(program_brush(quote.colors, quote.colors, [7, 10, 0]).is_none());
        assert!(program_brush(quote.colors, [NO_TINT; 2], [7, 10, 0]).is_none());
    }

    #[test]
    fn tint_round_trip_keeps_unrelated_item_components_and_exact_source_count() {
        let mut stack = Compound::from([
            (
                "id".into(),
                Value::String("sophisticatedstorage:barrel".into()),
            ),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([
                    ("minecraft:item_name".into(), Value::String("kept".into())),
                    (
                        CUSTOM.into(),
                        Value::Compound(Compound::from([("Marker".into(), Value::Int(42101))])),
                    ),
                ])),
            ),
        ]);
        let before = stack.clone();
        let tints = [DYES[14].2, DYES[11].2];
        assert_eq!(item_colors(&stack), Some([NO_TINT; 2]));
        tint_item(&mut stack, tints).unwrap();
        assert_eq!(item_colors(&stack), Some(tints));
        let mut saved = Compound::new();
        set_array(&mut saved, TINTS, tints);
        let raw = decorate_drop(
            &cooking::bytes(&before).unwrap(),
            &cooking::bytes(&saved).unwrap(),
        )
        .unwrap();
        assert_eq!(decode_stack(&raw), Some(stack));
    }
}

#[cfg(test)]
mod face_tests {
    use super::*;

    #[test]
    fn dormant_samples_allow_only_exact_custody_reductions() {
        let raw = |count, mark| {
            cooking::bytes(&Compound::from([
                ("id".into(), Value::String("minecraft:stone".into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        CUSTOM.into(),
                        Value::Compound(Compound::from([("Sample".into(), Value::Int(mark))])),
                    )])),
                ),
            ]))
            .unwrap()
        };
        let before = raw(2, 31);
        let smaller = raw(1, 31);
        let substituted = raw(1, 32);
        let larger = raw(3, 31);
        assert!(dormant_sample_edit(Some(&before), Some(&smaller)));
        assert!(dormant_sample_edit(Some(&before), None));
        assert!(!dormant_sample_edit(Some(&before), Some(&substituted)));
        assert!(!dormant_sample_edit(Some(&before), Some(&larger)));
        assert!(!dormant_sample_edit(None, Some(&smaller)));
    }

    #[test]
    fn material_range_follows_the_live_workpiece_decorator() {
        let item = |id: &str| Compound::from([("id".into(), Value::String(id.into()))]);
        assert_eq!(material_slot_count(&Compound::new()), 0);
        assert_eq!(material_slot_count(&item("minecraft:stone")), 0);
        assert_eq!(
            material_slot_count(&item("sophisticatedstorage:storage_io")),
            1
        );
        assert_eq!(material_slot_count(&item(PAINTBRUSH)), 7);
        let mut barrel = item("sophisticatedstorage:barrel");
        assert_eq!(material_slot_count(&barrel), 7);
        tint_item(&mut barrel, [0xb02e26, NO_TINT]).unwrap();
        assert_eq!(material_slot_count(&barrel), 0);
    }

    #[test]
    fn quick_move_targets_all_seven_physical_samples_and_no_controls() {
        let mask = material_routes();
        assert_eq!(mask.count_ones(), 7);
        assert_eq!(
            (0..SLOTS)
                .filter(|&slot| mask & (1 << slot) != 0)
                .collect::<Vec<_>>(),
            [4, 5, 6, 7, 25, 26, 43]
        );
        assert!(
            controls()
                .iter()
                .all(|control| mask & (1 << control.slot) == 0)
        );
    }

    #[test]
    fn explicit_trim_wins_and_blocked_inheritance_stops_its_branch() {
        let selected = face_selection(
            [
                Some("minecraft:stone"),
                Some("minecraft:bricks"),
                None,
                None,
                None,
                None,
                None,
            ],
            0x7f ^ 4,
        );
        assert_eq!(
            selected,
            [
                Some("minecraft:bricks"),
                None,
                Some("minecraft:bricks"),
                None,
                Some("minecraft:bricks"),
                Some("minecraft:bricks"),
                Some("minecraft:stone"),
            ]
        );
    }

    #[test]
    fn independent_material_credit_does_not_pay_from_other_samples() {
        let mut ledger = Compound::new();
        ledger.insert("minecraft:stone".into(), Value::Int(23));
        let data = Compound::from([(MATERIAL_CREDIT.into(), Value::Compound(ledger))]);
        let stock = [
            Some(("minecraft:stone", 1)),
            Some(("minecraft:bricks", 1)),
            None,
            None,
            None,
            None,
            None,
        ];
        let costs = BTreeMap::from([("minecraft:stone", 1), ("minecraft:bricks", 18)]);
        let Some(ResultPayment::Material { debits, credits }) =
            material_payment(&data, stock, costs.clone())
        else {
            unreachable!("the two independently funded materials must settle");
        };
        assert_eq!(debits, [0, 1, 0, 0, 0, 0, 0]);
        assert_eq!(
            credits,
            BTreeMap::from([("minecraft:stone", 22), ("minecraft:bricks", 6)])
        );
        assert!(
            material_payment(&data, [stock[0], None, None, None, None, None, None], costs)
                .is_none()
        );
    }
}

#[cfg(test)]
mod sleeping_projection_tests {
    use super::*;

    const PREVIEW: &str = "sophisticatedbackpacks:sleeping_bag_preview";
    const COLOR: &str = "sophisticatedbackpacks:sleeping_bag_color";

    fn table(mut workpiece: Compound, selection: [i32; 2]) -> Inventory {
        workpiece.insert("Slot".into(), Value::Byte(0));
        let mut nbt = Compound::from([(
            "Items".into(),
            Value::List(vec![Value::Compound(workpiece)]),
        )]);
        set_array(&mut nbt, SELECTION, selection);
        Inventory::read(&fastnbt::to_bytes(&nbt).unwrap(), PHYSICAL).unwrap()
    }

    fn workpiece(extra: Compound) -> Compound {
        Compound::from([
            ("id".into(), Value::String(sleeping::ITEM.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(CUSTOM.into(), Value::Compound(extra))])),
            ),
        ])
    }

    fn assert_preview_color(stacks: &[Option<Vec<u8>>], rgb: i32) {
        let raw = stacks[FACE_MODE].as_deref().expect("sleeping bag preview");
        let item = decode_stack(raw).unwrap();
        assert_eq!(filters::item_id(&item), Some(PREVIEW));
        assert_eq!(item.get("count"), Some(&Value::Int(1)));
        let components = filters::compound(&item, "components").unwrap();
        assert_eq!(components.len(), 1);
        let model = filters::compound(components, "minecraft:custom_model_data").unwrap();
        assert_eq!(
            model.get("colors"),
            Some(&Value::List(vec![Value::Int(rgb | 0xff00_0000_u32 as i32)]))
        );
        assert!(stacks[RESULT].is_none(), "unpaid preview is not a result");
    }

    #[test]
    fn sleeping_projection_follows_color_without_spending_or_replacing_the_source() {
        for saved in [None, Some(0x0012_3456)] {
            let mut extra = Compound::from([("Marker".into(), Value::Int(42701))]);
            if let Some(rgb) = saved {
                extra.insert(COLOR.into(), Value::Int(rgb));
            }
            let item = workpiece(extra);
            let mut inv = table(item.clone(), [NO_TINT, 0x00ff_0000]);
            let source = inv.preview(0).unwrap();
            let original = saved.unwrap_or(sleeping::DEFAULT_COLOR);

            assert_preview_color(&projection(&inv, true).unwrap(), original);
            set_array(inv.entity_data_mut(), SELECTION, [0x00ff_0000, 0x0000_00ff]);
            assert_preview_color(&projection(&inv, true).unwrap(), 0x00ff_0000);
            set_array(inv.entity_data_mut(), SELECTION, [NO_TINT, 0x0000_00ff]);
            assert_preview_color(&projection(&inv, true).unwrap(), original);
            assert_eq!(inv.preview(0), Some(source));
            assert_eq!(array(inv.entity_data(), CREDIT, [0; 3]), Some([0; 3]));

            let (submitted, ResultPayment::Dye(payment)) =
                sleeping::finish(item, [0x0000_ff00, NO_TINT], [0; 3], [0, 1, 0]).unwrap()
            else {
                panic!("expected the separate paid upgrade");
            };
            assert_eq!(filters::item_id(&submitted), Some(sleeping::ITEM));
            assert_eq!(sleeping::color(&submitted), Some(0x0000_ff00));
            assert_eq!(payment.dye_items, [0, 1, 0]);
        }
    }

    #[test]
    fn sleeping_projection_skips_an_unregistered_preview_and_keeps_ordinary_controls() {
        let inv = table(workpiece(Compound::new()), [0x00ff_0000, NO_TINT]);
        assert!(projection(&inv, false).unwrap()[FACE_MODE].is_none());
        for (key, value) in [
            (COLOR, Value::String("bad".into())),
            (
                "sophisticatedbackpacks:sleeping_bag_deployment",
                Value::Compound(Compound::new()),
            ),
        ] {
            let inv = table(
                workpiece(Compound::from([(key.into(), value)])),
                [0x00ff_0000, NO_TINT],
            );
            assert!(projection(&inv, true).unwrap()[FACE_MODE].is_none());
            assert!(projection(&inv, true).unwrap()[RESULT].is_none());
        }

        let inv = table(
            Compound::from([
                ("id".into(), Value::String(PAINTBRUSH.into())),
                ("count".into(), Value::Int(1)),
            ]),
            [NO_TINT; 2],
        );
        let stacks = projection(&inv, true).unwrap();
        let face_control = stacks[FACE_MODE].as_deref().and_then(decode_stack).unwrap();
        assert_eq!(
            filters::item_id(&face_control),
            Some("minecraft:item_frame")
        );
    }

    #[test]
    fn sleeping_preview_slot_is_not_an_inventory_or_result_route() {
        let inv = table(workpiece(Compound::new()), [0x00ff_0000, NO_TINT]);
        let context = Target {
            pos: Pos { x: 0, y: 0, z: 0 },
            incarnation: 1,
        }
        .encode();
        let synthetic = control_stack(PREVIEW, "preview").unwrap();

        let policy = access(&inv)[FACE_MODE];
        assert!(!policy.take && !policy.insert);
        assert!(!PHYSICAL_SLOTS.contains(&FACE_MODE));
        assert_ne!(FACE_MODE, RESULT);
        assert_eq!(accepts(&context, FACE_MODE as u8, &synthetic), Some(false));
        assert_eq!(routes(&context, &synthetic).unwrap() & (1 << FACE_MODE), 0);
    }
}
