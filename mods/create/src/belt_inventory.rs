//! Create 6.0.10's `BeltInventory`, `TransportedItemStack` and `ItemHandlerBeltSegment`: items
//! riding a belt chain, picked up from item entities and handed on, ejected or held at the end.
//!
//! Items are drawn with item displays, since a stock client has no belt renderer.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::SOUND_PLAYERS,
    entities::{ENTITY_ALIVE, Entity},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    services::{
        self,
        create_transport::{BELT_PRESENTATION, BeltPresentationTable},
    },
    stacks::{self, Displays, ItemBillboards, ItemDisplay, ItemStacks},
};
use serde::{Deserialize, Serialize};

use crate::{
    CRAFTING, DISPLAYS, EFFECTS, RESOURCES, STACKS, TAGS,
    belt_movement::{SPEED_DIVISOR, can_transport_objects, normalize},
    fan::{self, FanProcessingType, TransportedFanProcessing},
    kinetics::{Belt, FACES, Kind, Kinetics, Slope, face_axis, positive},
    processing_recipes::{ProcessingResult, RecipeBook, item_id},
};

/// `BeltInventory.tick`'s `spacing`.
const SPACING: f32 = 1.0;
/// `Direction.UP.get3DDataValue()`.
const UP: u8 = 1;
/// `ItemDisplayContext.FIXED`, which `BeltRenderer` draws items with.
const FIXED: u8 = 8;
const FIXED_BILLBOARD: u8 = 0;
const VERTICAL_BILLBOARD: u8 = 1;
const UPRIGHT_ANGLE: i32 = 180;
static BILLBOARDS: OnceLock<ItemBillboards> = OnceLock::new();
static UPRIGHT_REMAINDERS: AtomicBool = AtomicBool::new(false);

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: BeltPresentationTable = BeltPresentationTable {
        size: size_of::<BeltPresentationTable>(),
        enable_upright_remainders,
    };
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable service table lives for the process lifetime.
    unsafe { services.publish(reg, BELT_PRESENTATION, 1, (&raw const TABLE).cast()) }
}

extern "C" fn enable_upright_remainders() {
    UPRIGHT_REMAINDERS.store(true, Ordering::Relaxed);
}

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = BILLBOARDS.set(stacks::require_item_billboards()?);
    Ok(())
}
/// Ticks a display takes to reach each new position.
const DISPLAY_INTERPOLATION: i32 = 2;
/// Save moving items' positions this often even when nothing else changed.
const SAVE_INTERVAL: u32 = 20;
/// The host's custom block entity write limit is 64 KiB. Leave room for the
/// surrounding kinetic fields and for movement/processing metadata added later.
const MAX_INVENTORY_BYTES: usize = 60 * 1024;

/// `TransportedItemStack`, with its NBT field names.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TransportedItemStack {
    /// Vanilla saved `ItemStack`.
    pub item: Value,
    #[serde(default)]
    pub pos: f32,
    #[serde(default)]
    pub prev_pos: f32,
    #[serde(default)]
    pub offset: f32,
    #[serde(default)]
    pub prev_offset: f32,
    #[serde(default)]
    pub in_segment: i32,
    #[serde(default)]
    pub angle: i32,
    #[serde(default)]
    pub in_direction: i32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked_externally: bool,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub fan_processing: Option<TransportedFanProcessing>,
    /// The item display drawing this stack, and what it was last told.
    #[serde(skip)]
    display: Option<(i32, ItemDisplay, u8)>,
    /// The item places a block, which `BeltRenderer` draws standing rather than lying flat.
    #[serde(skip)]
    block: Option<bool>,
    #[serde(skip)]
    upright: Option<(u64, bool)>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

static RANDOM: AtomicU64 = AtomicU64::new(0x2545_f491_4f6c_dd1d);

/// `R.nextInt(bound)`; the rolls aren't seed-reproducible, as in Create.
pub fn next_int(bound: u32) -> i32 {
    let mut x = RANDOM.load(Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    RANDOM.store(x, Ordering::Relaxed);
    (x % u64::from(bound)) as i32
}

pub fn count(item: &Value) -> i32 {
    match item {
        Value::Compound(map) => match map.get("count") {
            Some(Value::Int(count)) => *count,
            Some(Value::Byte(count)) => i32::from(*count),
            Some(Value::Short(count)) => i32::from(*count),
            // ItemStack.CODEC defaults the count to 1.
            None => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// Create's inventory comparator measures slot fullness, including empty slots.
pub(crate) fn inventory_comparator_output(
    slots: usize,
    items: impl IntoIterator<Item = Value>,
) -> u8 {
    let Some(stacks) = STACKS.get().filter(|_| slots != 0) else {
        return 0;
    };
    let fill: f32 = items
        .into_iter()
        .filter_map(|item| {
            let info = stacks.info(&fastnbt::to_bytes(&item).ok()?)?;
            let limit = info.max_count.min(64);
            (limit != 0).then(|| count(&item) as f32 / limit as f32)
        })
        .sum();
    ((fill / slots as f32 * 14.0).floor() as i32 + i32::from(fill > 0.0)).clamp(0, 15) as u8
}

pub fn with_count(item: &Value, count: i32) -> Value {
    let mut item = item.clone();
    if let Value::Compound(map) = &mut item {
        map.insert("count".to_owned(), Value::Int(count));
    }
    item
}

impl TransportedItemStack {
    /// `new TransportedItemStack(stack)`.
    pub fn new(item: Value) -> Self {
        let upright = item_is_upright(&item);
        let angle = initial_angle(&item, upright);
        let offset = target_side_offset(angle);
        Self {
            item,
            pos: 0.0,
            prev_pos: 0.0,
            offset,
            prev_offset: offset,
            in_segment: 0,
            angle,
            in_direction: i32::from(UP),
            locked: false,
            locked_externally: false,
            fan_processing: None,
            display: None,
            block: None,
            upright: Some((presentation_generation(), upright)),
        }
    }

    pub fn is_empty(&self) -> bool {
        count(&self.item) <= 0
    }

    pub fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&self.item).ok()
    }

    pub fn max_count(&self) -> i32 {
        STACKS
            .get()
            .and_then(|stacks| stacks.info(&self.bytes()?))
            .map_or(0, |info| info.max_count as i32)
    }

    pub fn resize(&mut self, world: World<'_>, count: i32) {
        self.replace_item(world, with_count(&self.item, count));
    }

    pub(crate) fn replace_item(&mut self, world: World<'_>, value: Value) {
        self.item = value;
        self.block = None;
        self.upright = None;
        if let (Some((id, _, _)), Some(&displays)) = (self.display, DISPLAYS.get())
            && !self
                .bytes()
                .is_some_and(|bytes| displays.set_item(world, id, &bytes))
        {
            // An emptied stack (a funnel taking all of it) can't be shown; drop the entity too.
            displays.remove(world, id);
            self.display = None;
        }
    }

    pub fn clear_display(&mut self) {
        self.display = None;
    }

    pub fn similar(&self, item: Value) -> Self {
        let mut output = self.copy_with_item(item);
        let upright = output.upright();
        output.angle = initial_angle(&output.item, upright);
        output.offset = target_side_offset(output.angle);
        output
    }

    fn upright(&mut self) -> bool {
        let generation = presentation_generation();
        if let Some((previous, upright)) = self.upright
            && previous == generation
        {
            return upright;
        }
        let upright = item_is_upright(&self.item);
        self.upright = Some((generation, upright));
        upright
    }

    pub fn copy_with_item(&self, item: Value) -> Self {
        let mut output = self.clone();
        output.item = item;
        output.block = None;
        output.upright = None;
        output.clear_display();
        output
    }
}

fn presentation_generation() -> u64 {
    RESOURCES
        .get()
        .map_or(0, |resources| resources.generation())
}

pub(crate) fn item_is_upright(item: &Value) -> bool {
    directly_upright(item)
        || (UPRIGHT_REMAINDERS.load(Ordering::Relaxed)
            && upright_remainder(item).is_some_and(|remainder| directly_upright(&remainder)))
}

fn upright_remainder(item: &Value) -> Option<Value> {
    let stack = fastnbt::to_bytes(item).ok()?;
    if let Some(remainder) = CRAFTING
        .get()
        .and_then(|crafting| crafting.remainder(&stack))
        .and_then(|saved| fastnbt::from_bytes(&saved).ok())
        .filter(|value| count(value) > 0)
    {
        return Some(remainder);
    }
    let stacks = STACKS.get()?;
    stacks.component(&stack, "minecraft:food")?;
    let data = stacks.component(&stack, "minecraft:use_remainder")?;
    #[derive(Deserialize)]
    struct Component {
        value: Value,
    }
    Some(fastnbt::from_bytes::<Component>(&data).ok()?.value)
}

fn directly_upright(item: &Value) -> bool {
    let Some(id) = item_id(item) else {
        return false;
    };
    let tagged = |tag| {
        TAGS.get()
            .is_some_and(|tags| tags.contains("item", tag, id))
    };
    !tagged("create:not_upright_on_belt")
        && (tagged("create:upright_on_belt") || crate::fluids::basin_tanks::is_container(item))
}

fn initial_angle(item: &Value, upright: bool) -> i32 {
    if item_id(item).is_some_and(crate::logistics_package::is_package) {
        next_int(4) * 90 + next_int(20) - 10
    } else if upright {
        UPRIGHT_ANGLE
    } else {
        next_int(360)
    }
}

/// `TransportedItemStack.getTargetSideOffset`.
fn target_side_offset(angle: i32) -> f32 {
    (angle - 180) as f32 / (360.0 * 3.0)
}

/// `BeltInventory`, saved as the controller's `Inventory`. The client-only `LazyItem` isn't
/// kept.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BeltInventory {
    #[serde(default)]
    pub items: Vec<TransportedItemStack>,
    /// `beltMovementPositive`.
    #[serde(default)]
    pub positive_order: bool,
    #[serde(skip)]
    to_insert: Vec<TransportedItemStack>,
    #[serde(skip)]
    unsaved: u32,
}

impl BeltInventory {
    pub(crate) fn is_idle(&self) -> bool {
        self.items.is_empty() && self.to_insert.is_empty()
    }
}

/// Sign of `Chain::direction_aware_speed` for a non-zero belt speed.
pub(crate) fn direction_aware_speed_positive(belt: Belt, speed: f32) -> bool {
    let mut offset = if positive(belt.facing) { 1.0 } else { -1.0 };
    if face_axis(belt.facing) == 0 {
        offset *= -1.0;
    }
    (speed / SPEED_DIVISOR) * offset > 0.0
}

/// A controller and the fields `BeltInventory` reads from it.
#[derive(Clone, Copy, Debug)]
pub struct Chain {
    pub pos: Pos,
    pub belt: Belt,
    pub length: i32,
    pub speed: f32,
}

impl Chain {
    pub(crate) fn of(kinetics: &Kinetics, pos: Pos) -> Option<Self> {
        let be = kinetics.get(pos)?;
        let Kind::Belt(belt) = be.kind else {
            return None;
        };
        Some(Self {
            pos,
            belt,
            length: be.belt_length,
            speed: be.get_speed(),
        })
    }

    /// `getBeltMovementSpeed`.
    fn movement_speed(self) -> f32 {
        self.speed / SPEED_DIVISOR
    }

    /// `getDirectionAwareBeltMovementSpeed`.
    pub(crate) fn direction_aware_speed(self) -> f32 {
        let mut offset = if positive(self.belt.facing) {
            1.0
        } else {
            -1.0
        };
        if face_axis(self.belt.facing) == 0 {
            offset *= -1.0;
        }
        self.movement_speed() * offset
    }

    /// `getMovementFacing`.
    pub fn movement_facing(self) -> u8 {
        movement_facing(self.belt, self.speed)
    }

    fn verticality(self) -> i32 {
        match self.belt.slope {
            Slope::Downward => -1,
            Slope::Upward => 1,
            _ => 0,
        }
    }

    /// `BeltHelper.getPositionForOffset`.
    pub fn position_for_offset(self, offset: i32) -> Pos {
        let [x, _, z] = FACES[usize::from(self.belt.facing)];
        Pos {
            x: self.pos.x + offset * x,
            y: self.pos.y + offset.clamp(0, (self.length - 1).max(0)) * self.verticality(),
            z: self.pos.z + offset * z,
        }
    }

    /// `BeltHelper.getVectorForOffset`.
    fn vector_for_offset(self, offset: f32) -> [f64; 3] {
        let mut vertical = self.verticality() as f32;
        if offset < 0.5 {
            vertical = 0.0;
        }
        vertical *= offset.min(self.length as f32 - 0.5) - 0.5;
        let along = if self.belt.slope == Slope::Vertical {
            0.0
        } else {
            f64::from(offset - 0.5)
        };
        let [x, _, z] = FACES[usize::from(self.belt.facing)];
        [
            f64::from(self.pos.x) + 0.5 + f64::from(x) * along,
            f64::from(self.pos.y) + 0.5 + f64::from(vertical),
            f64::from(self.pos.z) + 0.5 + f64::from(z) * along,
        ]
    }

    /// `getBeltChainDirection`: `getMovementDirection(true, true)`.
    fn chain_direction(self) -> [f64; 3] {
        if self.speed == 0.0 {
            return [0.0; 3];
        }
        let axis = face_axis(self.belt.facing);
        let mut facing = if axis == 0 { 4 } else { 3 };
        if self.speed < 0.0 {
            facing = opposite(facing);
        }
        let [x, _, z] = FACES[usize::from(facing)];
        if self.belt.slope == Slope::Horizontal {
            return [f64::from(x), 0.0, f64::from(z)];
        }
        let up = if facing == self.belt.facing {
            Slope::Upward
        } else {
            Slope::Downward
        };
        let y = if self.belt.slope == up { 1.0 } else { -1.0 };
        [f64::from(x), y, f64::from(z)]
    }
}

/// `BeltBlockEntity.getMovementFacing` for a segment with this state and speed.
fn movement_facing(belt: Belt, speed: f32) -> u8 {
    let axis_x = face_axis(belt.facing) == 0;
    let negative = (speed / SPEED_DIVISOR < 0.0) ^ axis_x;
    match (axis_x, negative) {
        (true, true) => 4,
        (true, false) => 5,
        (false, true) => 2,
        (false, false) => 3,
    }
}

const fn opposite(face: u8) -> u8 {
    face ^ 1
}

/// `Direction.getAxisDirection().getStep()`.
fn step(face: u8) -> f32 {
    if positive(face) { 1.0 } else { -1.0 }
}

/// `BeltInventory.Ending`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Eject,
    Insert,
    Blocked,
}

impl Ending {
    const fn margin(self) -> f32 {
        match self {
            Self::Eject => 0.0,
            Self::Insert => 0.25,
            Self::Blocked => 0.45,
        }
    }
}

impl BeltInventory {
    /// `BeltInventory.write` applies pending insertions before capturing the inventory.
    pub fn captured(&self) -> Self {
        let mut captured = self.clone();
        for stack in std::mem::take(&mut captured.to_insert) {
            captured.insert(stack);
        }
        captured
    }

    /// Include queued insertions: they are saved even before the next belt tick.
    fn can_accept(&self, stack: &TransportedItemStack) -> bool {
        let mut candidate = self.captured();
        candidate.insert(stack.clone());
        fastnbt::to_bytes(&candidate).is_ok_and(|bytes| bytes.len() <= MAX_INVENTORY_BYTES)
    }

    /// `canInsertAtFromSide`. `facing` is the controller's movement facing.
    fn can_insert_at_from_side(&self, segment: i32, side: u8, facing: u8) -> bool {
        let mut segment_pos = segment as f32;
        if facing == opposite(side) {
            return false;
        }
        if facing != side {
            segment_pos += 0.5;
        } else if !self.positive_order {
            segment_pos += 1.0;
        }
        let blocking = |stack: &TransportedItemStack| {
            stack.in_segment == segment
                && stack.in_direction == i32::from(side)
                && if self.positive_order {
                    stack.pos <= segment_pos + 1.0
                } else {
                    stack.pos >= segment_pos - 1.0
                }
        };
        !self.items.iter().chain(&self.to_insert).any(blocking)
    }

    /// `insert`: keep the furthest item first.
    fn insert(&mut self, stack: TransportedItemStack) {
        let index = self
            .items
            .iter()
            .position(|other| (other.pos < stack.pos) == self.positive_order)
            .unwrap_or(self.items.len());
        self.items.insert(index, stack);
    }

    fn settle_conversion(
        &self,
        world: World<'_>,
        chain: Chain,
        index: usize,
        machine: Participant<'_>,
        replacements: &[TransportedItemStack],
    ) -> Option<()> {
        let snapshot = world.entity_snapshot(chain.pos)?;
        if crate::states()?.kind(snapshot.state) != Some(Kind::Belt(chain.belt)) {
            return None;
        }
        let Value::Compound(mut data) = fastnbt::from_bytes(&snapshot.nbt).ok()? else {
            return None;
        };
        let saved: Self = fastnbt::from_value(data.get("Inventory")?).ok()?;
        // Motion can lag by SAVE_INTERVAL. Ownership, the reserved stack and its
        // processor position must agree before the belt can pay for a conversion.
        let held = saved.items.get(index)?;
        if !matches!(data.get("IsController"), Some(Value::Byte(1)))
            || data.get("Length") != Some(&Value::Int(chain.length))
            || !held.locked
            || held.pos.to_bits() != self.items[index].pos.to_bits()
            || !self.to_insert.is_empty()
            || saved.items.len() != self.items.len()
            || saved
                .items
                .iter()
                .zip(&self.items)
                .any(|(a, b)| a.item != b.item)
        {
            return None;
        }
        let mut next = self.clone();
        next.items.remove(index);
        for stack in replacements {
            next.insert(stack.clone());
        }
        if fastnbt::to_bytes(&next).ok()?.len() > MAX_INVENTORY_BYTES {
            return None;
        }
        data.insert("Inventory".into(), fastnbt::to_value(&next).ok()?);
        let replacement = fastnbt::to_bytes(&data).ok()?;
        let belt = Participant {
            position: chain.pos,
            expected: &snapshot,
            replacement: &replacement,
        };
        multi_entity_cas::require()
            .ok()?
            .compare(world, &[machine, belt])
            .then_some(())
    }

    /// One ordinary singleton with upward ingress and no active transport
    /// locks/processing can change only its interpolation between saves.
    /// Its source ownership and every
    /// other saved transport field must still match the current live row.
    fn ordinary_drain_source_image(&self, chain: Chain, before: &[u8]) -> Option<Vec<u8>> {
        let [live] = self.items.as_slice() else {
            return None;
        };
        if !self.to_insert.is_empty() || !ordinary_drain_item(live, chain.length) {
            return None;
        }
        let Value::Compound(mut fields) = fastnbt::from_bytes(before).ok()? else {
            return None;
        };
        if fields.get("Controller")
            != Some(&Value::IntArray(fastnbt::IntArray::new(vec![
                chain.pos.x,
                chain.pos.y,
                chain.pos.z,
            ])))
            || fields.get("IsController") != Some(&Value::Byte(1))
            || fields.get("Length") != Some(&Value::Int(chain.length))
            || fields.get("Index") != Some(&Value::Int(0))
            || fields.get("Speed") != Some(&Value::Float(chain.speed))
        {
            return None;
        }
        let inventory = fields.get("Inventory")?;
        let saved: Self = fastnbt::from_value(inventory).ok()?;
        let [prior] = saved.items.as_slice() else {
            return None;
        };
        if saved.positive_order != self.positive_order
            || !ordinary_drain_item(prior, chain.length)
            || &fastnbt::to_value(&saved).ok()? != inventory
        {
            return None;
        }
        let mut comparable = prior.clone();
        comparable.pos = live.pos;
        comparable.prev_pos = live.prev_pos;
        comparable.offset = live.offset;
        comparable.prev_offset = live.prev_offset;
        if fastnbt::to_value(&comparable).ok()? != fastnbt::to_value(live).ok()? {
            return None;
        }
        let next = Self {
            positive_order: self.positive_order,
            ..Self::default()
        };
        fields.insert("Inventory".into(), fastnbt::to_value(&next).ok()?);
        fastnbt::to_bytes(&fields).ok()
    }

    /// Settle the ordinary Belt outlet and its loaded Drain in one existing
    /// two-image comparison. The endpoint is checked against the local chain
    /// before settlement; the two paid cells themselves are exact CAS guards.
    fn settle_drain_arrival(
        &mut self,
        world: World<'_>,
        kinetics: &mut Kinetics,
        chain: Chain,
        next: Pos,
    ) -> Option<()> {
        use crate::kinetics::Part;

        if chain.belt.slope != Slope::Horizontal
            || chain.belt.part != Part::Start
            || chain.length < 2
            || !chain.speed.is_finite()
            || chain.speed == 0.0
        {
            return None;
        }
        let controller = kinetics.get(chain.pos)?;
        if controller.controller != Some(chain.pos)
            || controller.belt_index != 0
            || controller.belt_length != chain.length
            || controller.kind != Kind::Belt(chain.belt)
        {
            return None;
        }
        let end_offset = if self.positive_order { chain.length - 1 } else { 0 };
        let end = chain.position_for_offset(end_offset);
        let expected_end = Belt {
            part: if self.positive_order { Part::End } else { Part::Start },
            ..chain.belt
        };
        let segment = kinetics.get(end)?;
        let mut end_state = [moddedmc_api::content::UNLOADED_STATE];
        if segment.controller != Some(chain.pos)
            || segment.belt_index != end_offset
            || segment.belt_length != chain.length
            || segment.kind != Kind::Belt(expected_end)
            || !world.read(&[end], &mut end_state)
            || crate::states()?.kind(end_state[0]) != Some(Kind::Belt(expected_end))
            || next != step_pos(end, chain.movement_facing())
        {
            return None;
        }
        let source = world.entity_snapshot(chain.pos)?;
        let target = world.entity_snapshot(next)?;
        if crate::states()?.kind(source.state) != Some(Kind::Belt(chain.belt))
            || !crate::fluids::runtime::is_item_drain(target.state)
        {
            return None;
        }
        let source_after = self.ordinary_drain_source_image(chain, &source.nbt)?;
        let drain = kinetics.item_drains.get_mut(&next)?;
        let (target_after, received) =
            drain.prepare_belt_arrival(&target, chain.movement_facing(), self.items.first()?)?;
        if !multi_entity_cas::require().ok()?.compare(
            world,
            &[
                Participant { position: chain.pos, expected: &source, replacement: &source_after },
                Participant { position: next, expected: &target, replacement: &target_after },
            ],
        ) {
            return None;
        }
        *drain = received;
        let paid = self.items.remove(0);
        remove_display(world, &paid);
        Some(())
    }

    /// `BeltInventory.tick`. Returns whether the inventory changed (`notifyUpdate`).
    #[expect(
        clippy::too_many_lines,
        reason = "one Create method, kept whole for review against it"
    )]
    fn tick(&mut self, world: World<'_>, kinetics: &mut Kinetics, chain: Chain) -> bool {
        let mut changed = false;
        if !self.to_insert.is_empty() {
            for stack in std::mem::take(&mut self.to_insert) {
                self.insert(stack);
            }
            changed = true;
        }
        if chain.speed == 0.0 {
            return changed;
        }
        let belt_speed = chain.direction_aware_speed();
        if self.positive_order != (belt_speed > 0.0) {
            self.positive_order = !self.positive_order;
            self.items.reverse();
            changed = true;
        }
        let positive_order = self.positive_order;
        let movement_facing = chain.movement_facing();
        let horizontal = chain.belt.slope == Slope::Horizontal;
        let mut ending = None;
        let mut moved = false;
        // Create keeps an item it just ejected or handed on as the next one's stackInFront.
        let mut current: Option<f32> = None;
        let mut index = 0;
        while index < self.items.len() {
            let in_front = current;
            let item = &mut self.items[index];
            item.prev_pos = item.pos;
            item.prev_offset = item.offset;
            if item.is_empty() {
                let item = self.items.remove(index);
                remove_display(world, &item);
                current = None;
                continue;
            }
            current = Some(item.pos);
            index += 1;

            let mut movement = belt_speed;
            if item.locked_externally {
                item.locked_externally = false;
                continue;
            }
            let mut no_movement = false;
            let current_pos = item.pos;
            if let Some(front) = in_front {
                let diff = front - current_pos;
                if diff.abs() <= SPACING {
                    no_movement = true;
                }
                movement = if positive_order {
                    movement.min(diff - SPACING)
                } else {
                    movement.max(diff + SPACING)
                };
            }
            let mut diff_to_end = if positive_order {
                chain.length as f32 - current_pos
            } else {
                -current_pos
            };
            if diff_to_end.abs() < movement.abs() + 1.0 {
                let ending = *ending
                    .get_or_insert_with(|| resolve_ending(world, kinetics, chain, positive_order));
                diff_to_end += if positive_order {
                    -ending.margin()
                } else {
                    ending.margin()
                };
            }
            let limited = if positive_order {
                movement.min(diff_to_end)
            } else {
                movement.max(diff_to_end)
            };

            if horizontal {
                let (position, locked) = (item.pos, item.locked);
                let outcome = belt_processing(
                    world,
                    kinetics,
                    chain,
                    self,
                    index - 1,
                    position + limited,
                    no_movement,
                );
                let item = &self.items[index - 1];
                match outcome {
                    BeltProcessing::Replace(replacements) => {
                        self.to_insert.extend(replacements);
                        remove_display(world, item);
                        self.items.remove(index - 1);
                        index -= 1;
                        changed = true;
                        continue;
                    }
                    BeltProcessing::Held(updated) => {
                        changed |= updated || position != item.pos || locked != item.locked;
                        current = Some(item.pos);
                        continue;
                    }
                    BeltProcessing::Pass => changed |= locked != item.locked,
                }
            }
            let ordinary_drain_source = self.items.len() == 1 && self.to_insert.is_empty();
            let item = &mut self.items[index - 1];
            let (blocked, transferred) = crate::funnel::check_for_funnels(
                world,
                kinetics,
                chain,
                item,
                positive_order,
                item.pos + limited,
            );
            changed |= transferred;
            current = Some(item.pos);
            if blocked {
                continue;
            }
            if no_movement {
                continue;
            }

            if horizontal {
                use crate::belt_tunnel::{Crossing, handle_crossing};
                let (action, split) =
                    handle_crossing(world, kinetics, chain, item, item.pos + limited);
                changed |= split;
                match action {
                    Crossing::Pass => {}
                    Crossing::Held => {
                        changed |= item.pos != current_pos;
                        current = Some(item.pos);
                        continue;
                    }
                    Crossing::Buffered => {
                        remove_display(world, item);
                        self.items.remove(index - 1);
                        index -= 1;
                        changed = true;
                        continue;
                    }
                }
            }
            item.pos += limited;
            let angle = if item.upright()
                && !item_id(&item.item).is_some_and(crate::logistics_package::is_package)
            {
                UPRIGHT_ANGLE
            } else {
                item.angle
            };
            let diff_to_middle = target_side_offset(angle) - item.offset;
            item.offset += (diff_to_middle * limited.abs() * 6.0)
                .clamp(-diff_to_middle.abs(), diff_to_middle.abs());
            current = Some(item.pos);
            moved |= limited != 0.0;
            if limited == movement {
                continue;
            }

            match ending {
                Some(Ending::Insert) => {
                    let next =
                        chain.position_for_offset(if positive_order { chain.length } else { -1 });
                    if horizontal
                        && chain.belt.part == crate::kinetics::Part::Start
                        && chain.length >= 2
                        && chain.speed.is_finite()
                        && ordinary_drain_source
                        && !kinetics.chutes.entries.contains_key(&next)
                        && kinetics.item_drains.contains_key(&next)
                        && ordinary_drain_item(item, chain.length)
                    {
                        if self.settle_drain_arrival(world, kinetics, chain, next).is_some() {
                            index -= 1;
                            changed = true;
                        }
                        // A selected full or stale Drain must retain the paid
                        // source row; never fall through to the legacy insert.
                        continue;
                    }
                    let (accepted, keeps_display) = if kinetics.chutes.entries.contains_key(&next) {
                        (
                            crate::states().map_or(0, |states| {
                                crate::chute::direct_insert(
                                    world,
                                    states,
                                    &mut kinetics.chutes,
                                    next,
                                    item,
                                    false,
                                )
                            }),
                            false,
                        )
                    } else if let Some(drain) = kinetics.item_drains.get_mut(&next) {
                        (drain.insert(item, movement_facing), false)
                    } else if let Some(accepted) = crate::logistics_transport::insert(
                        world,
                        next,
                        opposite(movement_facing),
                        item,
                        false,
                    )
                    .or_else(|| {
                        crate::addon_item_input::insert(
                            world,
                            next,
                            opposite(movement_facing),
                            item,
                            false,
                        )
                    }) {
                        (accepted, false)
                    } else if let Some(depot) = kinetics.depots.get_mut(&next) {
                        (
                            crate::depot::try_inserting_from_side(
                                world,
                                next,
                                depot,
                                item,
                                movement_facing,
                            ),
                            true,
                        )
                    } else if crate::funnel::direct_input_present(&kinetics.funnels, next) {
                        (
                            crate::funnel::insert_from_belt_end(world, kinetics, next, item, false),
                            false,
                        )
                    } else if kinetics.kind(next) == Some(Kind::Millstone) {
                        (
                            crate::millstone::insert(kinetics, next, &item.item, false),
                            false,
                        )
                    } else if crate::crusher::is_controller(kinetics, next, movement_facing) {
                        (
                            crate::crusher::insert(kinetics, next, &item.item, false),
                            false,
                        )
                    } else if try_inserting_from_side(
                        world,
                        kinetics,
                        Some(chain.pos),
                        next,
                        item,
                        movement_facing,
                        false,
                    ) {
                        (count(&item.item), true)
                    } else {
                        (0, true)
                    };
                    if accepted > 0 {
                        let remaining = count(&item.item) - accepted;
                        if remaining == 0 {
                            if !keeps_display {
                                remove_display(world, item);
                            }
                            self.items.remove(index - 1);
                            index -= 1;
                        } else {
                            item.resize(world, remaining);
                        }
                        changed = true;
                    }
                }
                Some(Ending::Eject) => {
                    let item = self.items.remove(index - 1);
                    index -= 1;
                    eject(world, chain, &item);
                    remove_display(world, &item);
                    changed = true;
                }
                Some(Ending::Blocked) | None => {}
            }
        }
        if moved {
            self.unsaved += 1;
        }
        if changed || self.unsaved >= SAVE_INTERVAL {
            self.unsaved = 0;
            changed = true;
        }
        changed
    }
}

/// Select one currently unlocked singleton with upward ingress, not a claim
/// about historical source provenance. Active fan processing, partial stacks
/// and other admissions retain their existing paths. Position and offset are
/// finite saved interpolation.
fn ordinary_drain_item(item: &TransportedItemStack, length: i32) -> bool {
    count(&item.item) == 1
        && item.in_direction == i32::from(UP)
        && (0..length).contains(&item.in_segment)
        && !item.locked
        && !item.locked_externally
        && item.fan_processing.is_none()
        && [item.pos, item.prev_pos, item.offset, item.prev_offset].into_iter().all(f32::is_finite)
        && (0.0..=length as f32).contains(&item.pos)
        && (0.0..=length as f32).contains(&item.prev_pos)
}

enum BeltProcessing {
    Pass,
    Held(bool),
    Replace(Vec<TransportedItemStack>),
}

fn converted_stacks(
    item: &TransportedItemStack,
    recipe: &ProcessingResult,
    side: f32,
) -> Option<Vec<TransportedItemStack>> {
    let ProcessingResult::Convert {
        consumed,
        outputs,
        lock_belt_outputs,
        hold_remainder,
    } = recipe
    else {
        return None;
    };
    let center = item.pos.floor() + 0.5;
    let mut source = item.clone();
    // SmithingCallbacks clears the old fan-processing state first.
    if *lock_belt_outputs && *hold_remainder {
        source.fan_processing = None;
    }
    let mut converted: Vec<_> = outputs
        .iter()
        .map(|value| {
            let mut output = source.similar(value.clone());
            output.locked = *lock_belt_outputs;
            if *hold_remainder {
                output.pos = center + 2.0 * side;
            }
            output
        })
        .collect();
    let rest = count(&item.item) - consumed;
    if rest > 0 {
        source.clear_display();
        source.locked = *hold_remainder;
        source.item = with_count(&item.item, rest);
        source.pos = center + if *hold_remainder { side } else { -side };
        converted.insert(0, source);
    }
    Some(converted)
}

/// `BeltInventory.handleBeltProcessingAndCheckIfRemoved`.
fn belt_processing(
    world: World<'_>,
    kinetics: &mut Kinetics,
    chain: Chain,
    inventory: &mut BeltInventory,
    index: usize,
    next: f32,
    no_movement: bool,
) -> BeltProcessing {
    use crate::{press, processing_recipes};
    const CENTER_MARGIN: f32 = 1.0 / 512.0;
    let positive = chain.direction_aware_speed() > 0.0;
    let side = if positive {
        CENTER_MARGIN
    } else {
        -CENTER_MARGIN
    };
    let item = &inventory.items[index];
    if item.locked {
        let segment = item.pos as i32;
        let mut settled = None;
        let result = processing_recipes::process_with_settlement(
            world,
            kinetics,
            chain.position_for_offset(segment),
            item,
            |machine, recipe| {
                let Some(stacks) = converted_stacks(item, recipe, side) else {
                    return false;
                };
                if inventory
                    .settle_conversion(world, chain, index, machine, &stacks)
                    .is_none()
                {
                    return false;
                }
                settled = Some(stacks);
                true
            },
        );
        let item = &mut inventory.items[index];
        return match result {
            ProcessingResult::Pass => {
                item.locked = false;
                BeltProcessing::Pass
            }
            ProcessingResult::Hold => BeltProcessing::Held(false),
            ProcessingResult::ReplaceHeld(stack) => {
                item.replace_item(world, stack);
                BeltProcessing::Held(true)
            }
            ProcessingResult::Convert { .. } => settled
                .or_else(|| converted_stacks(item, &result, side))
                .map_or(BeltProcessing::Held(false), BeltProcessing::Replace),
        };
    }
    let item = &mut inventory.items[index];
    if no_movement
        || !positive && item.pos <= 0.5
        || (kinetics.recipes.is_none()
            && kinetics.spouts.is_empty()
            && !crate::addon_transport::enabled())
    {
        return BeltProcessing::Pass;
    }
    let mut segment = (item.pos + if positive { 0.5 } else { -0.5 }) as i32;
    while (0..chain.length).contains(&segment) {
        let center = segment as f32 + 0.5;
        if if positive {
            center > next
        } else {
            center < next
        } {
            break;
        }
        let pos = chain.position_for_offset(segment);
        if processing_recipes::has_processor(world, kinetics, pos)
            && !press::is_blocked(world, pos)
            && matches!(
                processing_recipes::process_with_settlement(world, kinetics, pos, item, |_, _| {
                    false
                }),
                ProcessingResult::Hold
            )
        {
            item.pos = center + side;
            item.locked = true;
            return BeltProcessing::Held(false);
        }
        segment += if positive { 1 } else { -1 };
    }
    BeltProcessing::Pass
}

/// `resolveEnding`. A depot exposes direct input even while it is occupied.
fn resolve_ending(
    world: World<'_>,
    kinetics: &Kinetics,
    chain: Chain,
    positive_order: bool,
) -> Ending {
    let next = chain.position_for_offset(if positive_order { chain.length } else { -1 });
    if matches!(kinetics.kind(next), Some(Kind::Belt(_) | Kind::Millstone))
        || kinetics.depots.contains_key(&next)
        || kinetics.item_drains.contains_key(&next)
        || crate::addon_item_input::present(world, next)
        || crate::logistics_transport::present(world, next)
        || kinetics.chutes.entries.contains_key(&next)
        || crate::funnel::direct_input_present(&kinetics.funnels, next)
        || crate::crusher::is_controller(kinetics, next, chain.movement_facing())
    {
        return Ending::Insert;
    }
    if world.face_sturdy(next, opposite(chain.movement_facing())) {
        return Ending::Blocked;
    }
    Ending::Eject
}

/// The same capability arrival image is shared by ordinary belt insertions
/// and a Basin payout that must settle both saved inventories together.
fn segment_arrival(
    inventory: &BeltInventory,
    index: i32,
    movement: u8,
    stack: &TransportedItemStack,
) -> Option<(i32, TransportedItemStack)> {
    if !inventory.can_insert_at_from_side(index, UP, movement) {
        return None;
    }
    let accepted = count(&stack.item).min(stack.max_count());
    if accepted <= 0 {
        return None;
    }
    let mut candidate = TransportedItemStack::new(with_count(&stack.item, accepted));
    candidate.in_segment = index;
    candidate.pos = index as f32 + 0.5 + if inventory.positive_order { -1.0 } else { 1.0 } / 16.0;
    candidate.prev_pos = candidate.pos;
    inventory
        .can_accept(&candidate)
        .then_some((accepted, candidate))
}

/// `ItemHandlerBeltSegment.insertItem`.
pub fn insert_into_segment(
    kinetics: &mut Kinetics,
    pos: Pos,
    stack: &TransportedItemStack,
    simulate: bool,
) -> i32 {
    let Some((chain, index)) = insertion_segment(kinetics, pos) else {
        return 0;
    };
    let Some(be) = kinetics.get_mut(chain.pos) else {
        return 0;
    };
    let inventory = be.inventory.get_or_insert_with(BeltInventory::default);
    let Some((accepted, added)) = segment_arrival(inventory, index, chain.movement_facing(), stack)
    else {
        return 0;
    };
    if !simulate {
        inventory.to_insert.push(added);
        be.dirty = true;
    }
    accepted
}

fn insertion_segment(kinetics: &Kinetics, pos: Pos) -> Option<(Chain, i32)> {
    let segment = kinetics.get(pos)?;
    let Kind::Belt(belt) = segment.kind else {
        return None;
    };
    if !can_transport_objects(belt) || segment.belt_length == 0 {
        return None;
    }
    let chain = Chain::of(kinetics, segment.controller?)?;
    Some((chain, segment.belt_index))
}

/// The direct-input gate differs from the ordinary Basin test: when a
/// funnel occupies the aperture, the lower belt must already be moving.
#[derive(Clone, Copy)]
pub(crate) enum BasinOutlet {
    Open,
    ThroughFunnel,
}

impl BasinOutlet {
    fn accepts(self, chain: Chain, outlet: u8) -> bool {
        if chain.speed == 0.0 {
            return matches!(self, Self::Open);
        }
        chain.movement_facing() != opposite(outlet)
    }
}

pub(crate) fn accepts_basin_outlet(
    kinetics: &Kinetics,
    pos: Pos,
    outlet: u8,
    aperture: BasinOutlet,
) -> bool {
    insertion_segment(kinetics, pos).is_some_and(|(chain, _)| aperture.accepts(chain, outlet))
}

pub(crate) fn settle_basin_arrival(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    outlet: u8,
    aperture: BasinOutlet,
    item: Value,
    source: Participant<'_>,
) -> Option<()> {
    let (chain, index) = insertion_segment(kinetics, pos)?;
    if !aperture.accepts(chain, outlet)
        || !(0..chain.length).contains(&index)
        || chain.position_for_offset(index) != pos
    {
        return None;
    }
    let expected = world.entity_snapshot(chain.pos)?;
    let states = crate::states()?;
    if states.kind(expected.state) != Some(Kind::Belt(chain.belt)) {
        return None;
    }
    let Value::Compound(mut data) = fastnbt::from_bytes(&expected.nbt).ok()? else {
        return None;
    };
    let be = kinetics.get_mut(chain.pos)?;
    let mut next = be.inventory.clone().unwrap_or_default();
    let saved: BeltInventory = match data.get("Inventory") {
        Some(value) => fastnbt::from_value(value).ok()?,
        None => BeltInventory::default(),
    };
    // Positions may legitimately move between saves. Ownership may not.
    if !matches!(data.get("IsController"), Some(Value::Byte(1)))
        || data.get("Length") != Some(&Value::Int(chain.length))
        || !next.to_insert.is_empty()
        || saved.items.len() != next.items.len()
        || saved
            .items
            .iter()
            .zip(&next.items)
            .any(|(a, b)| a.item != b.item)
    {
        return None;
    }
    let stack = TransportedItemStack::new(item);
    let (count_in, added) = segment_arrival(&next, index, chain.movement_facing(), &stack)?;
    if count_in != count(&stack.item) {
        return None;
    }
    next.to_insert.push(added);
    data.insert("Inventory".into(), fastnbt::to_value(next.captured()).ok()?);
    let replacement = fastnbt::to_bytes(&data).ok()?;
    let belt = Participant {
        position: chain.pos,
        expected: &expected,
        replacement: &replacement,
    };
    let cas = multi_entity_cas::require().ok()?;
    let committed = if pos == chain.pos {
        cas.compare(world, &[source, belt])
    } else {
        let segment = world.entity_snapshot(pos)?;
        if !matches!(states.kind(segment.state), Some(Kind::Belt(_))) {
            return None;
        }
        let guard = Participant {
            position: pos,
            expected: &segment,
            replacement: &segment.nbt,
        };
        cas.compare(world, &[source, belt, guard])
    };
    if committed {
        be.inventory = Some(next);
        be.dirty = true;
        Some(())
    } else {
        None
    }
}

pub(crate) fn supports_centered(kinetics: &Kinetics, pos: Pos) -> bool {
    insertion_segment(kinetics, pos).is_some()
}

pub(crate) fn centered_candidate(
    kinetics: &Kinetics,
    pos: Pos,
    eligible: impl Fn(&TransportedItemStack) -> bool,
) -> Option<(usize, &TransportedItemStack)> {
    let (chain, index) = insertion_segment(kinetics, pos)?;
    let center = index as f32 + 0.5;
    kinetics
        .get(chain.pos)?
        .inventory
        .as_ref()?
        .items
        .iter()
        .enumerate()
        .find(|(_, stack)| (stack.pos - center).abs() < 0.5 && eligible(stack))
}

pub(crate) fn take_centered(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    slot: usize,
    receiver: Participant<'_>,
) -> Option<()> {
    let (chain, index) = insertion_segment(kinetics, pos)?;
    if !(0..chain.length).contains(&index) || chain.position_for_offset(index) != pos {
        return None;
    }
    let expected = world.entity_snapshot(chain.pos)?;
    let states = crate::states()?;
    if states.kind(expected.state) != Some(Kind::Belt(chain.belt)) {
        return None;
    }
    let Value::Compound(mut data) = fastnbt::from_bytes(&expected.nbt).ok()? else {
        return None;
    };
    let be = kinetics.get_mut(chain.pos)?;
    let live = be.inventory.as_mut()?;
    let saved: BeltInventory = fastnbt::from_value(data.get("Inventory")?).ok()?;
    if !matches!(data.get("IsController"), Some(Value::Byte(1)))
        || data.get("Length") != Some(&Value::Int(chain.length))
        || !live.to_insert.is_empty()
        || saved.items.len() != live.items.len()
        || saved
            .items
            .iter()
            .zip(&live.items)
            .any(|(a, b)| a.item != b.item)
        || (live.items.get(slot)?.pos - (index as f32 + 0.5)).abs() >= 0.5
    {
        return None;
    }
    let mut next = live.captured();
    next.items.remove(slot);
    data.insert("Inventory".into(), fastnbt::to_value(next).ok()?);
    let replacement = fastnbt::to_bytes(&data).ok()?;
    let source = Participant {
        position: chain.pos,
        expected: &expected,
        replacement: &replacement,
    };
    let cas = multi_entity_cas::require().ok()?;
    let committed = if pos == chain.pos {
        cas.compare(world, &[source, receiver])
    } else {
        let segment = world.entity_snapshot(pos)?;
        if !matches!(states.kind(segment.state), Some(Kind::Belt(_))) {
            return None;
        }
        let guard = Participant {
            position: pos,
            expected: &segment,
            replacement: &segment.nbt,
        };
        cas.compare(world, &[source, receiver, guard])
    };
    if !committed {
        return None;
    }
    let removed = live.items.remove(slot);
    remove_display(world, &removed);
    be.dirty = true;
    Some(())
}

pub(crate) fn stack_at_segment(kinetics: &Kinetics, pos: Pos) -> Option<&TransportedItemStack> {
    let segment = kinetics.get(pos)?;
    let start = segment.belt_index as f32;
    kinetics
        .get(segment.controller?)?
        .inventory
        .as_ref()?
        .items
        .iter()
        .find(|stack| !stack.is_empty() && stack.pos > start && stack.pos <= start + 1.0)
}

pub(crate) fn centered_match(
    kinetics: &Kinetics,
    pos: Pos,
    filter: &crate::filtering::Filter,
) -> bool {
    let Some(segment) = kinetics.get(pos) else {
        return false;
    };
    let center = segment.belt_index as f32 + 0.5;
    segment
        .controller
        .and_then(|controller| kinetics.get(controller))
        .and_then(|be| be.inventory.as_ref())
        .is_some_and(|inventory| {
            inventory.items.iter().any(|stack| {
                !stack.is_empty()
                    && (stack.pos - center).abs() <= 0.45
                    && filter.matches(&stack.item)
            })
        })
}

pub(crate) fn lock_segment(kinetics: &mut Kinetics, pos: Pos) {
    let Some(segment) = kinetics.get(pos) else {
        return;
    };
    let Some(controller) = segment.controller else {
        return;
    };
    let start = segment.belt_index as f32;
    if let Some(inventory) = kinetics
        .get_mut(controller)
        .and_then(|be| be.inventory.as_mut())
        && let Some(stack) = inventory
            .items
            .iter_mut()
            .find(|stack| !stack.is_empty() && stack.pos > start && stack.pos <= start + 1.0)
    {
        stack.locked_externally = true;
    }
}

/// `ItemHandlerBeltSegment.extractItem` uses the first stack within (offset, offset + 1].
pub fn extract_from_segment(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    limit: i32,
    simulate: bool,
) -> Option<Value> {
    let segment = kinetics.get(pos)?;
    let offset = segment.belt_index as f32;
    let controller = segment.controller?;
    let be = kinetics.get_mut(controller)?;
    let inventory = be.inventory.as_mut()?;
    let index = inventory
        .items
        .iter()
        .position(|stack| !stack.is_empty() && stack.pos > offset && stack.pos <= offset + 1.0)?;
    let stack = &mut inventory.items[index];
    let amount = count(&stack.item);
    let taken = amount.min(limit);
    if taken <= 0 {
        return None;
    }
    let extracted = with_count(&stack.item, taken);
    if !simulate {
        if taken == amount {
            remove_display(world, stack);
            inventory.items.remove(index);
        } else {
            stack.resize(world, amount - taken);
        }
        be.dirty = true;
    }
    Some(extracted)
}

/// `BeltBlockEntity.tryInsertingFromSide` on the segment at `pos`, for a stack arriving through
/// `side`. True when it was taken.
pub fn try_inserting_from_side(
    world: World<'_>,
    kinetics: &mut Kinetics,
    ticking: Option<Pos>,
    pos: Pos,
    stack: &TransportedItemStack,
    side: u8,
    simulate: bool,
) -> bool {
    let Some(segment) = kinetics.get(pos) else {
        return false;
    };
    let Kind::Belt(belt) = segment.kind else {
        return false;
    };
    if !can_insert_from(segment, belt, side) {
        return false;
    }
    let (speed, index) = (segment.get_speed(), segment.belt_index);
    let facing = movement_facing(belt, speed);
    // A chain's own inventory is out of its block entity while it ticks.
    let Some(controller) = segment
        .controller
        .filter(|&controller| Some(controller) != ticking)
    else {
        return false;
    };
    let Some(chain) = Chain::of(kinetics, controller) else {
        return false;
    };
    if let Some(accepted) = crate::brass_tunnel::offer_from(
        world,
        kinetics,
        step_pos(pos, UP),
        stack,
        Some(opposite(side)),
        simulate,
    ) {
        return accepted > 0;
    }
    let previous_is_belt = matches!(
        kinetics.kind(step_pos(pos, opposite(facing))),
        Some(Kind::Belt(_))
    );
    let direction_aware = Chain {
        pos,
        belt,
        length: 0,
        speed,
    }
    .direction_aware_speed();
    let Some(be) = kinetics.get_mut(controller) else {
        return false;
    };
    let inventory = be.inventory.get_or_insert_with(BeltInventory::default);
    // isOccupied.
    if !inventory.can_insert_at_from_side(index, side, chain.movement_facing()) {
        return false;
    }
    let mut stack = stack.clone();
    stack.pos = index as f32 + 0.5 - direction_aware.signum() / 16.0;
    if facing != side {
        stack.offset = step(side) * 0.675;
        if face_axis(side) == 0 {
            stack.offset *= -1.0;
        }
    } else {
        // A smoother transition from belt to belt.
        let extra = if stack.prev_pos != 0.0 && previous_is_belt {
            0.26
        } else {
            0.0
        };
        stack.pos = if direction_aware > 0.0 {
            index as f32 - extra
        } else {
            index as f32 + 1.0 + extra
        };
    }
    stack.prev_offset = stack.offset;
    stack.in_segment = index;
    stack.in_direction = i32::from(side);
    stack.prev_pos = stack.pos;
    if !inventory.can_accept(&stack) {
        return false;
    }
    if simulate {
        return true;
    }
    inventory.to_insert.push(stack);
    be.dirty = true;
    true
}

/// BeltBlockEntity.canInsertFrom, without the occupancy test.
pub(crate) fn can_insert_from(segment: &crate::kinetics::Be, belt: Belt, side: u8) -> bool {
    let speed = segment.get_speed();
    speed != 0.0 && can_transport_objects(belt) && movement_facing(belt, speed) != opposite(side)
}

pub fn facing_at(kinetics: &Kinetics, pos: Pos) -> Option<u8> {
    Chain::of(kinetics, kinetics.get(pos)?.controller?).map(|chain| chain.movement_facing())
}

fn step_pos(pos: Pos, face: u8) -> Pos {
    let [x, y, z] = FACES[usize::from(face)];
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

/// `BeltInventory.eject`.
pub(crate) fn eject(world: World<'_>, chain: Chain, item: &TransportedItemStack) -> bool {
    let (Some(&stacks), Some(bytes)) = (STACKS.get(), item.bytes()) else {
        return false;
    };
    let out = chain.vector_for_offset(item.pos);
    let speed = f64::from(chain.movement_speed().abs().max(1.0 / 8.0));
    let [x, y, z] = chain.chain_direction();
    let motion = [x * speed, y * speed + 1.0 / 8.0, z * speed];
    let nudge = normalize(motion).map(|c| c * 0.001);
    let position = [
        out[0] + nudge[0],
        out[1] + nudge[1] + f64::from(6.0_f32 / 16.0),
        out[2] + nudge[2],
    ];
    stacks.spawn(world, position, motion, &bytes).is_some()
}

/// `BeltBlockEntity.destroy` on a controller: `ejectAll`.
pub fn eject_all(world: World<'_>, chain: Chain, inventory: &BeltInventory) {
    for item in &inventory.items {
        eject(world, chain, item);
    }
    remove_displays(world, inventory);
}

/// Take down every display an inventory owns, when its chunk unloads or it is ejected.
pub fn remove_displays(world: World<'_>, inventory: &BeltInventory) {
    for item in inventory.items.iter().chain(&inventory.to_insert) {
        remove_display(world, item);
    }
}

pub fn remove_display(world: World<'_>, item: &TransportedItemStack) {
    if let (Some(&displays), Some((id, _, _))) = (DISPLAYS.get(), item.display) {
        displays.remove(world, id);
    }
}

/// `BeltBlock.entityInside` for an item entity on the segment at `pos`: centre it, then
/// `ItemHandlerBeltSegment.insertItem(0, stack, false)`.
pub fn entity_inside(kinetics: &mut Kinetics, pos: Pos, entity: Entity<'_>, motion_y: f64) {
    let Some(&stacks) = STACKS.get() else { return };
    // ItemHelper.fromItemEntity is empty for a dead entity.
    if entity.flags() & ENTITY_ALIVE == 0 || motion_y > 0.0 {
        return;
    }
    let Some(bytes) = stacks.entity_stack(entity) else {
        return;
    };
    // PackageEntity.centerPackage only acts on packages, which aren't ported.
    let Some(segment) = kinetics.get(pos) else {
        return;
    };
    // initializeItemHandler.
    let (Some(controller), index) = (segment.controller, segment.belt_index) else {
        return;
    };
    if segment.belt_length == 0 {
        return;
    }
    let Some(chain) = Chain::of(kinetics, controller) else {
        return;
    };
    let (Ok(item), Some(info)) = (fastnbt::from_bytes::<Value>(&bytes), stacks.info(&bytes)) else {
        return;
    };
    let Some(be) = kinetics.get_mut(controller) else {
        return;
    };
    let inventory = be.inventory.get_or_insert_with(BeltInventory::default);
    if !inventory.can_insert_at_from_side(index, UP, chain.movement_facing()) {
        return;
    }
    // ItemHelper.limitCountToMaxStackSize.
    let (count, max) = (info.count as i32, info.max_count as i32);
    let (inserted, remainder) = if count <= max {
        (count, 0)
    } else {
        (max, count - max)
    };
    let mut stack = TransportedItemStack::new(with_count(&item, inserted));
    stack.block = Some(info.block);
    stack.in_segment = index;
    let toward = if inventory.positive_order { -1.0 } else { 1.0 };
    stack.pos = index as f32 + 0.5 + toward / 16.0;
    stack.prev_pos = stack.pos;
    if !inventory.can_accept(&stack) {
        return;
    }
    inventory.to_insert.push(stack);
    be.dirty = true;
    if remainder == 0 {
        stacks.set_entity_stack(entity, &[]);
    } else if remainder != count
        && let Ok(rest) = fastnbt::to_bytes(&with_count(&item, remainder))
    {
        stacks.set_entity_stack(entity, &rest);
    }
}

/// Where `BeltRenderer.renderItem` draws a stack, as an item display.
fn display_for(
    chain: Chain,
    item: &TransportedItemStack,
    block: bool,
    upright: bool,
) -> ItemDisplay {
    let [dx, _, dz] = FACES[usize::from(chain.belt.facing)].map(f64::from);
    let offset = item.pos;
    let vertical = if offset < 0.5 {
        0.0
    } else {
        chain.verticality() as f32 * (offset.min(chain.length as f32 - 0.5) - 0.5)
    };
    // beltStartOffset, then the offset along the chain.
    let mut position = [
        f64::from(chain.pos.x) + 0.5 + dx * (f64::from(offset) - 0.5),
        f64::from(chain.pos.y) + f64::from(15.0_f32 / 16.0) + f64::from(vertical),
        f64::from(chain.pos.z) + 0.5 + dz * (f64::from(offset) - 0.5),
    ];
    // alongX: the belt runs along Z.
    if face_axis(chain.belt.facing) == 2 {
        position[0] += f64::from(item.offset);
    } else {
        position[2] -= f64::from(item.offset);
    }
    if upright {
        position[1] += 3. / 32.;
        item_display(position, UPRIGHT_ANGLE, true)
    } else {
        item_display(position, item.angle, block)
    }
}

pub fn item_display(mut position: [f64; 3], angle: i32, block: bool) -> ItemDisplay {
    let (sin_y, cos_y) = ((angle as f32).to_radians() * 0.5).sin_cos();
    let rotation = if block {
        [0.0, sin_y, 0.0, cos_y]
    } else {
        // Lie flat: Y by the angle, then X by 90 degrees, scaled by half first.
        position[1] -= 0.093_75 * 0.5;
        let half = std::f32::consts::FRAC_1_SQRT_2;
        [cos_y * half, sin_y * half, -sin_y * half, cos_y * half]
    };
    ItemDisplay {
        position,
        rotation,
        scale: 0.5,
        context: FIXED,
        interpolation: DISPLAY_INTERPOLATION,
    }
}

pub fn render_stack(
    world: World<'_>,
    displays: Displays,
    item: &mut TransportedItemStack,
    shown: ItemDisplay,
) {
    render_stack_pose(world, displays, item, shown, FIXED_BILLBOARD);
}

fn render_stack_pose(
    world: World<'_>,
    displays: Displays,
    item: &mut TransportedItemStack,
    shown: ItemDisplay,
    billboard: u8,
) {
    let set_billboard = |id| {
        if let Some(billboards) = BILLBOARDS.get() {
            billboards.set(world, id, billboard);
        }
    };
    match item.display {
        Some((_, last, mode)) if last == shown && mode == billboard => {}
        Some((id, _, mode)) if displays.update(world, id, &shown) => {
            if mode != billboard {
                set_billboard(id);
            }
            item.display = Some((id, shown, billboard));
        }
        _ => {
            item.display = item
                .bytes()
                .and_then(|bytes| displays.spawn_item(world, &bytes, &shown))
                .map(|id| {
                    if billboard != FIXED_BILLBOARD {
                        set_billboard(id);
                    }
                    (id, shown, billboard)
                });
        }
    }
}

impl TransportedItemStack {
    pub fn places_block(&mut self, stacks: ItemStacks) -> bool {
        if let Some(block) = self.block {
            return block;
        }
        let block = self
            .bytes()
            .and_then(|bytes| stacks.info(&bytes))
            .is_some_and(|info| info.block);
        self.block = Some(block);
        block
    }
}

/// Show each stack where Create's client would draw it.
pub fn render(
    world: World<'_>,
    stacks: ItemStacks,
    displays: Displays,
    chain: Chain,
    inventory: &mut BeltInventory,
    transform: impl Fn(ItemDisplay) -> ItemDisplay,
) {
    for item in &mut inventory.items {
        let block = item.places_block(stacks);
        let upright = item.upright();
        let shown = display_for(chain, item, block, upright);
        let billboard = if upright {
            VERTICAL_BILLBOARD
        } else {
            FIXED_BILLBOARD
        };
        render_stack_pose(world, displays, item, transform(shown), billboard);
    }
}

/// Every controller's `BeltInventory.tick`, in ticker order, after the kinetic ticks.
pub fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    for dropped in kinetics.take_dropped() {
        if dropped.eject {
            eject_all(world, dropped.chain, &dropped.inventory);
        } else {
            remove_displays(world, &dropped.inventory);
        }
    }
    let (Some(&stacks), Some(&displays)) = (STACKS.get(), DISPLAYS.get()) else {
        return;
    };
    let controllers = kinetics.take_belt_inventory_controllers();
    for &controller in &controllers {
        let Some(chain) = Chain::of(kinetics, controller) else {
            continue;
        };
        let Some(mut inventory) = kinetics
            .get_mut(controller)
            .and_then(|be| be.inventory.take())
        else {
            continue;
        };
        // BeltBlock.initBelt ejects saved items if disassembly changed the slope.
        if !can_transport_objects(chain.belt) {
            eject_all(world, chain, &inventory);
            if let Some(be) = kinetics.get_mut(controller) {
                be.dirty = true;
            }
            continue;
        }
        let changed = inventory.tick(world, kinetics, chain);
        render(
            world,
            stacks,
            displays,
            chain,
            &mut inventory,
            std::convert::identity,
        );
        if let Some(be) = kinetics.get_mut(controller) {
            be.dirty |= changed;
            be.inventory = Some(inventory);
        }
    }
    kinetics.recycle_positions(controllers);
}

/// Fast in-memory check before `fan::tick` queries blockstate catalysts for a belt tile.
pub fn has_fan_processable_item(kinetics: &Kinetics, pos: Pos) -> bool {
    let Some(segment) = kinetics.get(pos) else {
        return false;
    };
    if !matches!(segment.kind, Kind::Belt(_)) {
        return false;
    }
    let Some(controller) = segment.controller else {
        return false;
    };
    let center = segment.belt_index as f32 + 0.5;
    kinetics
        .get(controller)
        .and_then(|be| be.inventory.as_ref())
        .is_some_and(|inventory| {
            inventory
                .items
                .iter()
                .any(|item| (item.pos - center).abs() < 0.51)
        })
}

/// BeltBlockEntity.applyToEachWithin, called by each fan handler along its air current.
pub fn fan_process(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    kind: &FanProcessingType,
    recipes: &RecipeBook,
    catalyst: &impl Fn() -> Option<crate::addon_fan::Catalyst>,
) {
    let Some(segment) = kinetics.get(pos) else {
        return;
    };
    let Some(controller) = segment.controller else {
        return;
    };
    let center = segment.belt_index as f32 + 0.5;
    let Some(be) = kinetics.get_mut(controller) else {
        return;
    };
    let Some(inventory) = &mut be.inventory else {
        return;
    };
    let mut added = Vec::new();
    inventory.items.retain_mut(|item| {
        if (item.pos - center).abs() >= 0.51 {
            return true;
        }
        let old = item.fan_processing.clone();
        let products = fan::process_transported(kind, recipes, catalyst, item);
        be.dirty |= old != item.fan_processing;
        let Some(products) = products else {
            return true;
        };
        if matches!(products.as_slice(), [product] if *product == item.item) {
            return true;
        }
        remove_display(world, item);
        added.extend(products.into_iter().map(|product| item.similar(product)));
        false
    });
    inventory.to_insert.extend(added);
}

/// `BeltBlock.useItemOn`: an empty main hand takes every stack within reach of the clicked
/// segment (`applyToEachWithin(index + .5, .55)`). Dyes, water, the wrench, packages, shafts and
/// casings aren't ported. `player.mayBuild()` isn't checked.
pub fn use_item_on(kinetics: &mut Kinetics, context: &mut UseBlock<'_>) -> BlockUseResult {
    if context.sneaking {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(segment) = kinetics.get(context.position) else {
        return BlockUseResult::TryEmptyHand;
    };
    if !context.main_hand || context.stack.read().is_some() {
        return BlockUseResult::TryEmptyHand;
    }
    let (Some(controller), index) = (segment.controller, segment.belt_index) else {
        return BlockUseResult::TryEmptyHand;
    };
    let Some(inventory) = kinetics
        .get_mut(controller)
        .and_then(|be| be.inventory.as_mut())
    else {
        return BlockUseResult::TryEmptyHand;
    };
    let position = index as f32 + 0.5;
    let mut taken = false;
    inventory.items.retain(|item| {
        if (position - item.pos).abs() >= 0.55 {
            return true;
        }
        if let Some(bytes) = item.bytes() {
            context.give(&bytes);
        }
        remove_display(context.world, item);
        taken = true;
        false
    });
    if taken {
        if let Some(be) = kinetics.get_mut(controller) {
            be.dirty = true;
        }
        if let Some(&effects) = EFFECTS.get() {
            let Pos { x, y, z } = context.position;
            let pitch = 1.0 + next_int(1 << 24) as f32 / (1 << 24) as f32;
            effects.play_sound(
                context.world,
                [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                "minecraft:entity.item.pickup",
                SOUND_PLAYERS,
                0.2,
                pitch,
            );
        }
    }
    BlockUseResult::TryEmptyHand
}

#[cfg(test)]
mod basin_outlet_tests {
    use super::*;

    #[test]
    fn funnel_aperture_requires_motion_while_open_aperture_does_not() {
        let stopped = Chain {
            pos: Pos { x: 0, y: 0, z: 0 },
            belt: Belt {
                facing: 5,
                slope: Slope::Horizontal,
                part: crate::kinetics::Part::Middle,
            },
            length: 3,
            speed: 0.0,
        };
        let toward = Chain {
            speed: 16.0,
            ..stopped
        };
        let away = Chain {
            speed: -16.0,
            ..stopped
        };
        assert!(BasinOutlet::Open.accepts(stopped, 5));
        assert!(!BasinOutlet::ThroughFunnel.accepts(stopped, 5));
        for path in [BasinOutlet::Open, BasinOutlet::ThroughFunnel] {
            assert!(!path.accepts(toward, 5));
            assert!(path.accepts(away, 5));
        }
    }
}

#[cfg(test)]
mod drain_handoff_tests {
    use super::*;
    use std::collections::HashMap;

    fn chain() -> Chain {
        Chain {
            pos: Pos { x: 5, y: 150, z: 4 },
            belt: Belt {
                facing: 3,
                slope: Slope::Horizontal,
                part: crate::kinetics::Part::Start,
            },
            length: 4,
            speed: 120.0,
        }
    }

    fn marked(mark: i32) -> Value {
        fastnbt::nbt!({
            "id": "minecraft:amethyst_shard",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"BeltDrain": mark}}
        })
    }

    fn live() -> BeltInventory {
        BeltInventory {
            items: vec![TransportedItemStack {
                item: marked(8002),
                pos: 3.75,
                prev_pos: 3.6875,
                offset: 0.015,
                prev_offset: 0.02,
                in_segment: 0,
                angle: 51,
                in_direction: i32::from(UP),
                locked: false,
                locked_externally: false,
                fan_processing: None,
                display: None,
                block: None,
                upright: None,
            }],
            positive_order: true,
            ..BeltInventory::default()
        }
    }

    fn saved_bytes(chain: Chain, inventory: &BeltInventory) -> Vec<u8> {
        let fields = HashMap::from([
            (
                "Controller".to_owned(),
                Value::IntArray(fastnbt::IntArray::new(vec![
                    chain.pos.x, chain.pos.y, chain.pos.z,
                ])),
            ),
            ("IsController".into(), Value::Byte(1)),
            ("Length".into(), Value::Int(chain.length)),
            ("Index".into(), Value::Int(0)),
            ("Speed".into(), Value::Float(chain.speed)),
            ("Inventory".into(), fastnbt::to_value(inventory).unwrap()),
            ("Unrelated".into(), Value::String("keep".into())),
        ]);
        fastnbt::to_bytes(&fields).unwrap()
    }

    #[test]
    fn drain_departure_requires_the_same_singleton_and_preserves_other_fields() {
        let chain = chain();
        let live = live();
        let mut saved = live.clone();
        saved.items[0].pos = 0.4375;
        saved.items[0].prev_pos = 0.4375;
        saved.items[0].offset = 0.03;
        saved.items[0].prev_offset = 0.03;
        let before = saved_bytes(chain, &saved);
        let after = live.ordinary_drain_source_image(chain, &before).unwrap();
        let mut before: HashMap<String, Value> = fastnbt::from_bytes(&before).unwrap();
        let mut after: HashMap<String, Value> = fastnbt::from_bytes(&after).unwrap();
        let after_inventory: BeltInventory =
            fastnbt::from_value(&after.remove("Inventory").unwrap()).unwrap();
        before.remove("Inventory");
        assert_eq!(before, after);
        assert!(after_inventory.items.is_empty());
        assert!(after_inventory.positive_order);
        assert_eq!(live.items[0].item, marked(8002));

        saved.items[0].item = marked(8003);
        assert!(live.ordinary_drain_source_image(chain, &saved_bytes(chain, &saved)).is_none());
        saved.items[0].item = marked(8002);
        saved.items[0].angle += 1;
        assert!(live.ordinary_drain_source_image(chain, &saved_bytes(chain, &saved)).is_none());
        saved.items[0].angle -= 1;
        saved.items[0].locked = true;
        assert!(live.ordinary_drain_source_image(chain, &saved_bytes(chain, &saved)).is_none());
        saved.items[0].locked = false;
        saved.positive_order = false;
        assert!(live.ordinary_drain_source_image(chain, &saved_bytes(chain, &saved)).is_none());
        saved.positive_order = true;
        assert!(live.ordinary_drain_source_image(
            chain,
            &saved_bytes(Chain { length: 5, ..chain }, &saved),
        ).is_none());
        let mut pending = live.clone();
        pending.to_insert.push(live.items[0].clone());
        assert!(pending.ordinary_drain_source_image(chain, &saved_bytes(chain, &saved)).is_none());
    }
}
