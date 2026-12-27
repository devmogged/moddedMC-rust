//! The Mechanical Crafter's block state and directed item grid.
mod connected_input;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::LazyLock,
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, State, World},
    interaction::{BlockUseResult, UseBlock},
    item_input::Offer,
    items::Item,
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTAINERS, CRAFTING, DIRECTIONS, DISPLAYS, Kinetics, STACKS, StateIds, TAGS, WRENCH,
    belt_inventory::{TransportedItemStack, count, with_count},
    kinetics::{FACES, Kind, face_axis, positive},
    offset, processing_recipes,
};

pub(crate) const ID: &str = "create:mechanical_crafter";
pub(crate) const SLOT_COVER: &str = "create:crafter_slot_cover";

// Catnip's Pointing order is the order used by the wrench.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pointing {
    Up,
    Left,
    Down,
    Right,
}

impl Pointing {
    const ALL: [Self; 4] = [Self::Up, Self::Left, Self::Down, Self::Right];

    const fn name(self) -> &'static str {
        ["up", "left", "down", "right"][self as usize]
    }

    const fn cycle(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CrafterBlock {
    pub facing: u8,
    pointing: Pointing,
}

impl CrafterBlock {
    const fn right(self) -> u8 {
        [4, 5, 3, 2][(self.facing - 2) as usize]
    }

    const fn target_face(self) -> u8 {
        match self.pointing {
            Pointing::Up => 1,
            Pointing::Left => self.right() ^ 1,
            Pointing::Down => 0,
            Pointing::Right => self.right(),
        }
    }

    fn target(self, position: Pos) -> Pos {
        offset(position, FACES[usize::from(self.target_face())])
    }

    fn properties(self) -> String {
        format!(
            "facing={},pointing={}",
            DIRECTIONS[usize::from(self.facing)],
            self.pointing.name()
        )
    }

    fn state(self, states: &StateIds) -> Option<u32> {
        states.lookup(&format!("{ID}[{}]", self.properties()))
    }

    fn placement(facing: u8, clicked: u8, inherited: bool) -> Self {
        let positive = positive(facing);
        let pointing = match clicked {
            0 => Pointing::Up,
            1 => Pointing::Down,
            side if !inherited && side == facing => Pointing::Up,
            2 | 5 if positive => Pointing::Left,
            3 | 4 if !positive => Pointing::Left,
            _ => Pointing::Right,
        };
        Self { facing, pointing }
    }

    fn arrow_rotation(self) -> [f32; 4] {
        let [yaw, pitch] = [
            [270_f32, 90.0, 180.0, 0.0][usize::from(self.facing - 2)],
            [0_f32, 270.0, 180.0, 90.0][self.pointing as usize],
        ];
        let (sy, cy) = (yaw.to_radians() / 2.0).sin_cos();
        let (sx, cx) = (pitch.to_radians() / 2.0).sin_cos();
        [cy * sx, sy * cx, -sy * sx, cy * cx]
    }

    fn grid_position(self, pos: Pos) -> [i32; 2] {
        let [x, _, z] = FACES[usize::from(self.right())];
        [x * pos.x + z * pos.z, pos.y]
    }

    fn front(self, pos: Pos, distance: f64) -> [f64; 3] {
        let world = [pos.x, pos.y, pos.z];
        let facing = FACES[usize::from(self.facing)];
        std::array::from_fn(|i| f64::from(world[i]) + 0.5 + f64::from(facing[i]) * distance)
    }
}

fn block_states() -> impl Iterator<Item = CrafterBlock> {
    (2..6u8).flat_map(|facing| {
        Pointing::ALL
            .into_iter()
            .map(move |pointing| CrafterBlock { facing, pointing })
    })
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = block_states()
        .map(|block| (block, block.properties()))
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(block, properties)| State {
            properties,
            physical: crate::STONE,
            model: "create:block/mechanical_crafter/block",
            rotating_model: "create:block/mechanical_crafter/arrow",
            x: 0,
            y: [0, 180, 270, 90][usize::from(block.facing - 2)],
            orientation: block.arrow_rotation(),
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Mechanical Crafter",
            entity: ID,
            item_model: "create:item/mechanical_crafter",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    crate::ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: SLOT_COVER,
                display_name: "Crafter Slot Cover",
                carrier: "minecraft:iron_nugget",
                model: "create:item/crafter_slot_cover",
            },
        )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for block in block_states() {
        states.add(content, ID, &block.properties(), Some(Kind::Crafter(block)));
    }
}

pub(crate) fn placed(
    states: &StateIds,
    support: u32,
    clicked: u8,
    look: u8,
    sneak: bool,
) -> Option<u32> {
    let (facing, inherited) = match states.kind(support) {
        Some(Kind::Crafter(block)) if !sneak => (block.facing, true),
        _ => (look ^ 1, false),
    };
    CrafterBlock::placement(facing, clicked, inherited).state(states)
}

fn plane_block(kinetics: &crate::Kinetics, position: Pos, facing: u8) -> Option<CrafterBlock> {
    match kinetics.kind(position) {
        Some(Kind::Crafter(block)) if block.facing == facing => Some(block),
        _ => None,
    }
}

fn plane(facing: u8) -> [u8; 4] {
    if face_axis(facing) == 0 {
        [0, 1, 2, 3]
    } else {
        [0, 1, 4, 5]
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
enum Phase {
    #[default]
    Idle,
    Accepting,
    Assembling,
    Exporting,
    Waiting,
    Crafting,
    Inserting,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct GridItem {
    position: [i32; 2],
    stack: Value,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct CrafterData {
    #[serde(skip_serializing_if = "Option::is_none")]
    slot: Option<Value>,
    covered: bool,
    phase: Phase,
    countdown: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    grouped_items: Vec<GridItem>,
    was_powered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<connected_input::ConnectedInput>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Crafter {
    pub(crate) data: CrafterData,
    display: Option<(i32, Value)>,
}

impl Crafter {
    pub(crate) fn hide(&mut self, world: World<'_>) {
        if let Some((id, _)) = self.display.take()
            && let Some(displays) = DISPLAYS.get()
        {
            displays.remove(world, id);
        }
    }

    fn render(&mut self, world: World<'_>, pos: Pos, block: CrafterBlock) {
        let Some(displays) = DISPLAYS.get() else {
            return;
        };
        let shown = self
            .data
            .slot
            .as_ref()
            .or_else(|| self.data.grouped_items.first().map(|item| &item.stack))
            .or_else(|| self.data.covered.then(cover));
        let Some(shown) = shown else {
            self.hide(world);
            return;
        };
        if self
            .display
            .as_ref()
            .is_some_and(|(_, stack)| stack == shown)
        {
            return;
        }
        let Ok(bytes) = fastnbt::to_bytes(shown) else {
            return;
        };
        if let Some((id, item)) = &mut self.display
            && displays.set_item(world, *id, &bytes)
        {
            *item = shown.clone();
            return;
        }
        let angle = [180_f32, 0.0, 270.0, 90.0][usize::from(block.facing - 2)];
        let (y, w) = (angle.to_radians() / 2.0).sin_cos();
        let transform = ItemDisplay {
            position: block.front(pos, 0.52),
            rotation: [0.0, y, 0.0, w],
            scale: 0.47,
            context: 8,
            interpolation: 0,
        };
        self.display = displays
            .spawn_item(world, &bytes, &transform)
            .map(|id| (id, shown.clone()));
    }
}

struct Layout {
    nodes: Vec<(Pos, CrafterBlock)>,
    root: Pos,
}

fn preceding(kinetics: &Kinetics, pos: Pos, block: CrafterBlock) -> impl Iterator<Item = Pos> {
    plane(block.facing).into_iter().filter_map(move |face| {
        if face == block.target_face() {
            return None;
        }
        let other = offset(pos, FACES[usize::from(face)]);
        (plane_block(kinetics, other, block.facing)?.target_face() == face ^ 1).then_some(other)
    })
}

impl Layout {
    fn discover(
        world: World<'_>,
        kinetics: &Kinetics,
        pos: Pos,
        block: CrafterBlock,
    ) -> Option<Self> {
        let mut nodes = Vec::new();
        let mut root = None;
        let mut seen = HashSet::new();
        let mut next = VecDeque::from([(pos, None)]);
        while let Some((pos, source)) = next.pop_front() {
            if !seen.insert(pos) {
                return None;
            }
            let block = plane_block(kinetics, pos, block.facing)?;
            nodes.push((pos, block));
            let neighbors = plane(block.facing).map(|face| offset(pos, FACES[usize::from(face)]));
            let mut loaded = [content::UNLOADED_STATE; 4];
            if !world.read(&neighbors, &mut loaded) || loaded.contains(&content::UNLOADED_STATE) {
                return None;
            }
            let target = block.target(pos);
            if plane_block(kinetics, target, block.facing).is_some() {
                if Some(target) != source {
                    next.push_back((target, Some(pos)));
                }
            } else if root.replace(pos).is_some() {
                return None;
            }
            next.extend(
                preceding(kinetics, pos, block)
                    .filter(|&other| Some(other) != source)
                    .map(|other| (other, Some(pos))),
            );
        }
        Some(Self { nodes, root: root? })
    }

    fn eject(&self, world: World<'_>, kinetics: &mut Kinetics) {
        for &(pos, block) in &self.nodes {
            edit(kinetics, pos, |data| eject(world, pos, block, data));
        }
    }
}

fn edit(kinetics: &mut Kinetics, pos: Pos, change: impl FnOnce(&mut CrafterData)) {
    if let Some(be) = kinetics.get_mut(pos)
        && let Some(crafter) = &mut be.crafter
    {
        change(&mut crafter.data);
        be.dirty = true;
    }
}

fn data(kinetics: &Kinetics, pos: Pos) -> Option<&CrafterData> {
    kinetics
        .get(pos)?
        .crafter
        .as_ref()
        .map(|crafter| &crafter.data)
}

fn drop_stack(world: World<'_>, position: [f64; 3], value: &Value) {
    if let Some(stacks) = STACKS.get()
        && let Ok(stack) = fastnbt::to_bytes(value)
    {
        stacks.spawn(world, position, [0.0, 0.08, 0.0], &stack);
    }
}

fn cover() -> &'static Value {
    static STACK: LazyLock<Value> = LazyLock::new(|| {
        Value::Compound(std::collections::HashMap::from([
            ("id".into(), Value::String(SLOT_COVER.into())),
            ("count".into(), Value::Int(1)),
        ]))
    });
    &STACK
}

struct ConnectedPaidCell {
    position: Pos,
    block: CrafterBlock,
    expected: content::EntitySnapshot,
    replacement: Vec<u8>,
    changed: bool,
}

fn connected_data_image(data: &CrafterData) -> Option<Value> {
    fastnbt::from_bytes(&fastnbt::to_bytes(data).ok()?).ok()
}

fn connected_insert_image(
    bytes: &[u8],
    live: &CrafterData,
    offer: Option<&Value>,
) -> Option<(bool, Vec<u8>)> {
    use crate::manual_machine_pickup::stack_shape;
    let mut saved = fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(bytes).ok()?;
    let raw = saved.get("Crafter")?;
    let decoded = fastnbt::from_bytes::<CrafterData>(&fastnbt::to_bytes(raw).ok()?).ok()?;
    if decoded.phase != Phase::Idle
        || decoded.countdown != 0
        || !decoded.grouped_items.is_empty()
        || decoded
            .slot
            .as_ref()
            .is_some_and(|item| decoded.covered || !stack_shape(item) || count(item) != 1)
        || connected_data_image(&decoded).as_ref() != Some(raw)
        || connected_data_image(live).as_ref() != Some(raw)
    {
        return None;
    }
    let Some(item) = offer.filter(|_| !decoded.covered && decoded.slot.is_none()) else {
        // The unchanged full cell is still a native comparison participant.
        return Some((false, bytes.to_vec()));
    };
    if !stack_shape(item) || count(item) != 1 {
        return None;
    }
    let Value::Compound(mut fields) = raw.clone() else {
        return None;
    };
    fields.insert("Slot".into(), item.clone());
    saved.insert("Crafter".into(), Value::Compound(fields));
    Some((true, fastnbt::to_bytes(&saved).ok()?))
}

/// A connected capability has real one-item slots, ordered from top to
/// bottom and front-left to front-right. Debit the one live held offer and
/// all exact loaded saved cells in the existing native multi-cell journal.
fn fill_connected_ordinary(
    kinetics: &mut Kinetics,
    states: &StateIds,
    context: &UseBlock<'_>,
    members: &[Pos],
    item: &Value,
) -> BlockUseResult {
    use crate::manual_machine_pickup::{same_saved_stack, stack_shape};
    use moddedmc_api::{
        multi_entity_cas::{self, Participant},
        player_transactions::SlotEdit,
    };
    let world = context.world;
    let Some(player) = context.player else {
        return BlockUseResult::Consume;
    };
    let Some(selected) = player.player_selected_slot().filter(|slot| *slot <= 8) else {
        return BlockUseResult::Consume;
    };
    let Some(hand) = context.stack.read() else {
        return BlockUseResult::Consume;
    };
    let physical_count = context.stack.count();
    let Some(stacks) = STACKS.get() else {
        return BlockUseResult::Consume;
    };
    if !stack_shape(item)
        || physical_count == 0
        || u32::try_from(count(item)).ok() != Some(physical_count)
        || fastnbt::from_bytes::<Value>(&hand).ok().as_ref() != Some(item)
        || !stacks
            .info(&hand)
            .is_some_and(|info| info.count == physical_count && info.count <= info.max_count)
        || !stacks
            .damage(&hand, 0)
            .is_some_and(|native| same_saved_stack(item, &native))
    {
        return BlockUseResult::Consume;
    }
    let paid = with_count(item, 1);
    let mut accepted = 0_u32;
    let mut cells = Vec::with_capacity(members.len());
    for &position in members {
        let Some(be) = kinetics.get(position) else {
            return BlockUseResult::Consume;
        };
        let Kind::Crafter(block) = be.kind else {
            return BlockUseResult::Consume;
        };
        let Some(live) = be.crafter.as_ref().map(|crafter| &crafter.data) else {
            return BlockUseResult::Consume;
        };
        let Some(expected) = world.entity_snapshot(position) else {
            return BlockUseResult::Consume;
        };
        if be.dirty
            || be.get_speed() != 0.0
            || block.state(states) != Some(expected.state)
            || (position == context.position && expected.state != context.state)
        {
            return BlockUseResult::Consume;
        }
        let Some((changed, replacement)) = connected_insert_image(
            &expected.nbt,
            live,
            (accepted < physical_count).then_some(&paid),
        ) else {
            return BlockUseResult::Consume;
        };
        accepted += u32::from(changed);
        cells.push(ConnectedPaidCell {
            position,
            block,
            expected,
            replacement,
            changed,
        });
    }
    if accepted == 0 {
        return BlockUseResult::Success;
    }
    let remaining = if accepted == physical_count {
        Vec::new()
    } else {
        let Ok(bytes) = fastnbt::to_bytes(&with_count(item, (physical_count - accepted) as i32))
        else {
            return BlockUseResult::Consume;
        };
        bytes
    };
    let participants: Vec<_> = cells
        .iter()
        .map(|cell| Participant {
            position: cell.position,
            expected: &cell.expected,
            replacement: &cell.replacement,
        })
        .collect();
    if !multi_entity_cas::require_player().is_ok_and(|api| {
        api.compare_player(
            world,
            player,
            &[SlotEdit {
                slot: selected,
                expected: &hand,
                replacement: &remaining,
            }],
            &participants,
            None,
        )
    }) {
        return BlockUseResult::Consume;
    }
    for cell in cells.iter().filter(|cell| cell.changed) {
        // The same-state journal has already published this exact saved
        // image. Keep the live stopped cache aligned before the next tick.
        if let Some(crafter) = kinetics
            .get_mut(cell.position)
            .and_then(|be| be.crafter.as_deref_mut())
        {
            crafter.data.slot = Some(paid.clone());
            crafter.render(world, cell.position, cell.block);
        }
        if let Some(effects) = crate::EFFECTS.get() {
            effects.play_sound(
                world,
                [
                    f64::from(cell.position.x) + 0.5,
                    f64::from(cell.position.y) + 0.5,
                    f64::from(cell.position.z) + 0.5,
                ],
                "minecraft:entity.item_frame.add_item",
                moddedmc_api::effects::SOUND_BLOCKS,
                0.25,
                0.5,
            );
        }
    }
    BlockUseResult::Success
}

fn eject(world: World<'_>, pos: Pos, block: CrafterBlock, data: &mut CrafterData) {
    let front = block.front(pos, 0.75);
    if let Some(stack) = data.slot.take() {
        drop_stack(world, front, &stack);
    }
    for item in data.grouped_items.drain(..) {
        drop_stack(world, front, &item.stack);
    }
    data.phase = Phase::Idle;
    data.countdown = 0;
}

pub(crate) fn remove(world: World<'_>, kinetics: &mut Kinetics, pos: Pos, block: CrafterBlock) {
    connected_input::on_remove(kinetics, pos, block);
    if let Some(layout) = Layout::discover(world, kinetics, pos, block) {
        layout.eject(world, kinetics);
    } else {
        edit(kinetics, pos, |data| eject(world, pos, block, data));
    }
    if let Some(be) = kinetics.get_mut(pos)
        && let Some(crafter) = &mut be.crafter
    {
        if crafter.data.covered {
            drop_stack(world, block.front(pos, 0.5), cover());
        }
        crafter.hide(world);
    }
}

fn saved_crafter_image(data: &CrafterData) -> Option<Value> {
    fastnbt::from_bytes(&fastnbt::to_bytes(data).ok()?).ok()
}

fn ordinary_pickup_image(bytes: &[u8], live: &CrafterData) -> Option<(Value, Vec<u8>)> {
    let mut saved = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
    let raw = saved.get("Crafter")?;
    let decoded = fastnbt::from_bytes::<CrafterData>(&fastnbt::to_bytes(raw).ok()?).ok()?;
    if decoded.phase != Phase::Idle
        || !decoded.grouped_items.is_empty()
        || decoded.countdown != 0
        || saved_crafter_image(&decoded).as_ref() != Some(raw)
        || saved_crafter_image(live).as_ref() != Some(raw)
    {
        return None;
    }
    let Value::Compound(mut fields) = raw.clone() else {
        return None;
    };
    let returned = match (decoded.covered, decoded.slot) {
        // The released cover is a boolean machine setting; taking it off
        // supplies one ordinary cover, not a reconstructed item image.
        (true, None) => {
            fields.insert("Covered".into(), Value::Byte(0));
            cover().clone()
        }
        (false, Some(item))
            if crate::manual_machine_pickup::stack_shape(&item) && count(&item) == 1 =>
        {
            fields.remove("Slot");
            item
        }
        _ => return None,
    };
    saved.insert("Crafter".into(), Value::Compound(fields));
    Some((returned, fastnbt::to_bytes(&saved).ok()?))
}

fn ordinary_empty_front(context: &UseBlock<'_>, block: CrafterBlock) -> bool {
    context.main_hand
        && !context.sneaking
        && !context.creative
        && context.face == block.facing
        && context
            .player
            .is_some_and(|player| player.may_build() && !player.is_simulated_player())
}

fn stopped_idle(kinetics: &Kinetics, pos: Pos, block: CrafterBlock) -> bool {
    kinetics.get(pos).is_some_and(|be| {
        be.kind == Kind::Crafter(block)
            && be.get_speed() == 0.0
            && be
                .crafter
                .as_ref()
                .is_some_and(|crafter| crafter.data.phase == Phase::Idle)
    })
}

/// Only the actual default empty-main callback may give into the player's
/// real first available inventory slot. The borrowed staged hand cannot
/// snapshot that inventory. Keep the old powered, busy and other hand routes.
pub(crate) fn use_ordinary_empty(
    kinetics: &mut Kinetics,
    block: CrafterBlock,
    context: &UseBlock<'_>,
) -> BlockUseResult {
    use crate::manual_machine_pickup::{give, selected_empty};
    if context.with_item || !ordinary_empty_front(context, block) {
        return BlockUseResult::Pass;
    }
    let pos = context.position;
    if !stopped_idle(kinetics, pos, block) {
        return BlockUseResult::Pass;
    }
    let Some(player) = context.player else {
        return BlockUseResult::Pass;
    };
    if selected_empty(player) != Some(true) {
        return BlockUseResult::Consume;
    }
    let Some(expected) = context.world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state {
        return BlockUseResult::Consume;
    }
    let Some(be) = kinetics.get_mut(pos) else {
        return BlockUseResult::Consume;
    };
    // A previous edit may own a newer physical slot until the next flush.
    // Do not debit a saved alternate or synthesize an unhydrated cache.
    if be.dirty || be.get_speed() != 0.0 || be.kind != Kind::Crafter(block) {
        return BlockUseResult::Consume;
    }
    let Some(crafter) = be.crafter.as_deref_mut() else {
        return BlockUseResult::Consume;
    };
    if crafter.data.phase != Phase::Idle {
        return BlockUseResult::Consume;
    }
    if !crafter.data.covered && crafter.data.slot.is_none() {
        return BlockUseResult::Pass;
    }
    let Some((returned, replacement)) = ordinary_pickup_image(&expected.nbt, &crafter.data) else {
        return BlockUseResult::Consume;
    };
    if !give(
        context.world,
        pos,
        player,
        &expected,
        &replacement,
        &returned,
    ) {
        return BlockUseResult::Consume;
    }
    crafter.data.covered = false;
    crafter.data.slot = None;
    crafter.hide(context.world);
    BlockUseResult::Success
}

pub(crate) fn use_item_on(
    kinetics: &mut Kinetics,
    states: &StateIds,
    block: CrafterBlock,
    context: &mut UseBlock<'_>,
) -> BlockUseResult {
    if context.sneaking || !context.main_hand {
        return BlockUseResult::TryEmptyHand;
    }
    let pos = context.position;
    // The owner offers a real staged hand even when it is empty. Request
    // the ordinary default callback only for this narrow stopped idle route.
    if context.with_item
        && context.stack.count() == 0
        && ordinary_empty_front(context, block)
        && stopped_idle(kinetics, pos, block)
    {
        return BlockUseResult::TryEmptyHand;
    }
    let world = context.world;
    let item = context
        .stack
        .read()
        .and_then(|stack| fastnbt::from_bytes::<Value>(&stack).ok());
    let id = item.as_ref().and_then(processing_recipes::item_id);
    if context.face != block.facing {
        if id == Some(WRENCH)
            && connected_input::wrench_edge(world, kinetics, pos, block, context.face, context.hit)
        {
            return BlockUseResult::Success;
        }
        return BlockUseResult::TryEmptyHand;
    }
    let Some(data) = data(kinetics, pos) else {
        return BlockUseResult::Pass;
    };
    if id == Some(WRENCH) {
        let updated = CrafterBlock {
            pointing: block.pointing.cycle(),
            ..block
        };
        let Some(state) = updated.state(states) else {
            return BlockUseResult::Fail;
        };
        if data.phase != Phase::Idle
            && let Some(layout) = Layout::discover(world, kinetics, pos, block)
        {
            layout.eject(world, kinetics);
        }
        return if world.write(&[BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    if data.phase != Phase::Idle {
        if let Some(layout) = Layout::discover(world, kinetics, pos, block) {
            layout.eject(world, kinetics);
            return BlockUseResult::Success;
        }
        return BlockUseResult::Fail;
    }
    if let Some(item) = item.as_ref()
        && context.with_item
        && context.main_hand
        && !context.creative
        && !context.sneaking
        && context
            .player
            .is_some_and(|player| player.may_build() && !player.is_simulated_player())
        && !matches!(id, Some(SLOT_COVER | "create:mechanical_arm"))
        && data.input.is_some()
    {
        match connected_input::manual_inventory(kinetics, pos, block) {
            connected_input::ManualGroup::Legacy => {}
            connected_input::ManualGroup::Invalid => return BlockUseResult::Consume,
            connected_input::ManualGroup::Exact(members) => {
                return fill_connected_ordinary(kinetics, states, context, &members, item);
            }
        }
    }
    if let Some(item) = item {
        if !data.covered && data.slot.is_none() {
            edit(kinetics, pos, |data| {
                if processing_recipes::item_id(&item) == Some(SLOT_COVER) {
                    data.covered = true;
                } else {
                    data.slot = Some(with_count(&item, 1));
                }
            });
            if !context.creative {
                context.stack.shrink(1);
            }
        }
        return BlockUseResult::Success;
    }
    let covered = data.covered;
    if covered && context.creative {
        edit(kinetics, pos, |data| data.covered = false);
        return BlockUseResult::Success;
    }
    let returned = if covered {
        Some(cover())
    } else {
        data.slot.as_ref()
    };
    if let Some(returned) = returned
        && let Ok(bytes) = fastnbt::to_bytes(returned)
        && context.give(&bytes)
    {
        edit(kinetics, pos, |data| {
            data.covered = false;
            data.slot = None;
        });
        return BlockUseResult::Success;
    }
    BlockUseResult::TryEmptyHand
}

#[test]
fn ordinary_pickup_preserves_every_other_saved_field_and_refuses_stale_slot() {
    let marked = fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1_i32,
        "components": {"minecraft:custom_data": {"CrafterPickup": 101_i32}}
    });
    let mut live = CrafterData {
        slot: Some(marked.clone()),
        ..CrafterData::default()
    };
    let image = saved_crafter_image(&live).unwrap();
    let raw = HashMap::<String, Value>::from([
        ("Crafter".into(), image.clone()),
        ("Speed".into(), Value::Float(0.0)),
        ("Unrelated".into(), Value::Int(77)),
    ]);
    let bytes = fastnbt::to_bytes(&raw).unwrap();
    let (returned, replacement) = ordinary_pickup_image(&bytes, &live).unwrap();
    assert_eq!(returned, marked);
    let Value::Compound(mut cleared) = image else {
        panic!("crafter image is a compound");
    };
    cleared.remove("Slot");
    let mut expected = raw.clone();
    expected.insert("Crafter".into(), Value::Compound(cleared));
    assert_eq!(
        fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap(),
        expected,
    );
    live.slot = Some(with_count(&marked, 2));
    assert!(ordinary_pickup_image(&bytes, &live).is_none());
    let invalid =
        HashMap::<String, Value>::from([("Crafter".into(), saved_crafter_image(&live).unwrap())]);
    assert!(ordinary_pickup_image(&fastnbt::to_bytes(&invalid).unwrap(), &live).is_none());
    live.slot = Some(marked);
    live.phase = Phase::Waiting;
    assert!(ordinary_pickup_image(&bytes, &live).is_none());
}

#[test]
fn ordinary_pickup_cover_is_distinct_and_unknown_machine_image_is_refused() {
    let mut live = CrafterData {
        covered: true,
        ..CrafterData::default()
    };
    let Value::Compound(mut image) = saved_crafter_image(&live).unwrap() else {
        panic!("crafter image is a compound");
    };
    let raw = HashMap::<String, Value>::from([("Crafter".into(), Value::Compound(image.clone()))]);
    let bytes = fastnbt::to_bytes(&raw).unwrap();
    let (returned, replacement) = ordinary_pickup_image(&bytes, &live).unwrap();
    assert_eq!(&returned, cover());
    live.covered = false;
    let saved = fastnbt::from_bytes::<HashMap<String, Value>>(&replacement).unwrap();
    assert_eq!(saved.get("Crafter"), saved_crafter_image(&live).as_ref());
    live.covered = true;
    image.insert("UnknownNested".into(), Value::Int(1));
    let raw = HashMap::<String, Value>::from([("Crafter".into(), Value::Compound(image))]);
    assert!(ordinary_pickup_image(&fastnbt::to_bytes(&raw).unwrap(), &live).is_none());
}

pub(crate) fn receive_item(offer: Offer<'_>) -> u32 {
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return 0;
    };
    crate::with_world(offer.world, |kinetics| {
        u32::try_from(insert(kinetics, offer.position, &item, offer.simulate).unwrap_or(0))
            .unwrap_or(0)
    })
}

#[test]
fn connected_paid_cell_preserves_covered_occupied_and_complete_image() {
    use std::collections::HashMap;
    let paid = fastnbt::nbt!({"id": "minecraft:paper", "count": 1_i32,
        "components": {"minecraft:custom_data": {"ConnectedPaid": 37_i32}}});
    let slot = |data: &CrafterData| {
        let image = connected_data_image(data).unwrap();
        let raw = HashMap::<String, Value>::from([
            ("Crafter".into(), image),
            ("Other".into(), Value::Int(81)),
        ]);
        fastnbt::to_bytes(&raw).unwrap()
    };
    let mut live = CrafterData::default();
    let empty = slot(&live);
    let (changed, after) = connected_insert_image(&empty, &live, Some(&paid)).unwrap();
    assert!(changed);
    live.slot = Some(paid.clone());
    assert_eq!(
        fastnbt::from_bytes::<Value>(&after).unwrap(),
        fastnbt::from_bytes::<Value>(&slot(&live)).unwrap()
    );
    let occupied = slot(&live);
    assert_eq!(
        connected_insert_image(&occupied, &live, Some(&paid)),
        Some((false, occupied.clone()))
    );
    assert!(connected_insert_image(&empty, &live, Some(&paid)).is_none());
    live.slot = None;
    live.covered = true;
    let covered = slot(&live);
    assert_eq!(
        connected_insert_image(&covered, &live, Some(&paid)),
        Some((false, covered))
    );
    live.slot = Some(paid);
    assert!(connected_insert_image(&slot(&live), &live, None).is_none());
}

pub(crate) fn insert(
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &Value,
    simulate: bool,
) -> Option<i32> {
    let Kind::Crafter(block) = kinetics.kind(pos)? else {
        return None;
    };
    let slots = connected_input::inventory(kinetics, pos, block).unwrap_or_default();
    let mut accepted = 0;
    let amount = count(item);
    for slot in slots {
        if accepted == amount {
            break;
        }
        if !data(kinetics, slot)
            .is_some_and(|data| data.phase == Phase::Idle && !data.covered && data.slot.is_none())
        {
            continue;
        }
        if !simulate {
            edit(kinetics, slot, |data| data.slot = Some(with_count(item, 1)));
        }
        accepted += 1;
    }
    Some(accepted)
}

const EXPORT_TIME: i32 = 1000;
const CRAFT_TIME: i32 = 2000;
const INSERT_INTERVAL: u64 = 10;

pub(crate) fn match_automation_recipe(
    world: World<'_>,
    width: u8,
    height: u8,
    grid: &[Vec<u8>],
) -> Option<moddedmc_api::crafting::SourcedPlacementMatch> {
    CRAFTING
        .get()?
        .match_sourced_placement(world, width, height, grid)
}

pub(crate) fn automation_catalog() -> Option<Vec<moddedmc_api::crafting::SourcedRecipeCatalogEntry>>
{
    CRAFTING.get()?.recipe_catalog_with_ordered_sources()
}

/// Preserve the old plain mechanical-product lookup, but never consume a grid
/// for a component patch that the native saved-stack codec cannot retain.
fn mechanical_output_matches_host(
    output: &Value,
    info: impl FnOnce(&[u8]) -> Option<(u32, u32)>,
    canonical: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> bool {
    if matches!(output, Value::Compound(fields) if fields.contains_key("components")) {
        processing_recipes::fluid_item_output_matches_host(output, info, canonical)
    } else {
        fastnbt::to_bytes(output)
            .ok()
            .and_then(|bytes| info(&bytes))
            .is_some()
    }
}

#[test]
fn mechanical_output_admission_requires_the_complete_native_patch() {
    use crate::release_machine_recipes::ResultStack;

    let result = |bytes: &[u8]| {
        let recipe: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let result: ResultStack = serde_json::from_value(recipe["result"].clone()).unwrap();
        result.into_nbt_with_components().unwrap()
    };
    let output = result(include_bytes!(
        "../../../tests/fixtures/create-mechanical-crafter-components/data/typed_crafter/recipe/exact_selected.json"
    ));
    let native = fastnbt::to_bytes(&output).unwrap();
    let info = |_: &[u8]| Some((1, 64));
    let not_called = |_: &[u8]| -> Option<Vec<u8>> {
        panic!("native roundtrip must not run");
    };
    assert!(mechanical_output_matches_host(&output, info, |_| {
        Some(native.clone())
    }));
    let mut transient = output.clone();
    let Value::Compound(fields) = &mut transient else {
        panic!("fixture result must be a compound");
    };
    let Some(Value::Compound(patch)) = fields.get_mut("components") else {
        panic!("fixture result must carry its saved components");
    };
    // This recognized native component is transient; the otherwise valid
    // saved stack comes back without it.
    patch.insert(
        "minecraft:creative_slot_lock".into(),
        Value::Compound(HashMap::new()),
    );
    assert!(!mechanical_output_matches_host(&transient, info, |_| {
        Some(native.clone())
    }));
    assert!(!mechanical_output_matches_host(&output, info, |_| None));
    assert!(!mechanical_output_matches_host(
        &output,
        |_| None,
        not_called
    ));
    assert!(!mechanical_output_matches_host(
        &output,
        |_| Some((2, 64)),
        not_called
    ));
    let oversized = with_count(&output, 2);
    assert!(!mechanical_output_matches_host(
        &oversized,
        |_| Some((2, 1)),
        not_called
    ));
    let malformed = fastnbt::nbt!({"id":"minecraft:prismarine_shard", "count":1_i32,
        "components":"not a compound"});
    assert!(!mechanical_output_matches_host(
        &malformed, info, not_called
    ));
    let plain = result(include_bytes!(
        "../../../tests/fixtures/create-mechanical-crafter-components/data/typed_crafter/recipe/plain_control.json"
    ));
    assert!(mechanical_output_matches_host(&plain, info, not_called));
    // The legacy plain route tested only Some(info), not count or max.
    assert!(mechanical_output_matches_host(
        &plain,
        |_| Some((0, 0)),
        not_called
    ));
    assert!(!mechanical_output_matches_host(
        &plain,
        |_| None,
        not_called
    ));
}

fn result(world: World<'_>, items: &[GridItem]) -> Option<Vec<Value>> {
    let [mut left, mut bottom] = items.first()?.position;
    let (mut right, mut top) = (left, bottom);
    for item in items {
        let [x, y] = item.position;
        left = left.min(x);
        right = right.max(x);
        bottom = bottom.min(y);
        top = top.max(y);
    }
    let width = usize::try_from(right.checked_sub(left)?.checked_add(1)?).ok()?;
    let height = usize::try_from(top.checked_sub(bottom)?.checked_add(1)?).ok()?;
    if width > processing_recipes::MAX_CRAFTER_SIDE || height > processing_recipes::MAX_CRAFTER_SIDE
    {
        return None;
    }
    let mut grid = vec![None; width * height];
    for item in items {
        let [x, y] = item.position;
        let cell =
            &mut grid[usize::try_from(top - y).ok()? * width + usize::try_from(x - left).ok()?];
        if cell.replace(&item.stack).is_some() {
            return None;
        }
    }
    let input = grid
        .iter()
        .map(|stack| stack.map_or_else(|| Ok(Vec::new()), fastnbt::to_bytes))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let crafting = *CRAFTING.get()?;
    let ordinary = processing_recipes::allow_regular_crafting_in_crafter()
        .then(|| {
            crafting.match_placement(
                world,
                u8::try_from(width).ok()?,
                u8::try_from(height).ok()?,
                &input,
            )
        })
        .flatten()
        .filter(|matched| {
            let recipe = &matched.recipe;
            !recipe
                .id
                .as_ref()
                .is_some_and(|id| id.ends_with("_manual_only"))
                && (recipe.serializer != "minecraft:crafting_special_firework_rocket"
                    || items.len() <= processing_recipes::max_firework_ingredients_in_crafter())
                && !TAGS.get().is_some_and(|tags| {
                    tags.contains(
                        "recipe_serializer",
                        "create:automation_ignore",
                        &recipe.serializer,
                    )
                })
        });
    if let Some(matched) = ordinary {
        return std::iter::once(matched.recipe.result)
            .chain(matched.cells.into_iter().filter_map(|cell| cell.remainder))
            .map(|stack| fastnbt::from_bytes(&stack).ok())
            .collect();
    }
    let product = {
        let stacks: Vec<_> = grid.chunks_exact(width).map(<[_]>::to_vec).collect();
        let product = processing_recipes::current()?
            .mechanical_craft(&stacks)?
            .clone();
        let stacks = STACKS.get()?;
        if !mechanical_output_matches_host(
            &product,
            |bytes| stacks.info(bytes).map(|info| (info.count, info.max_count)),
            |bytes| stacks.damage(bytes, 0),
        ) {
            return None;
        }
        product
    };
    let remainders = input
        .iter()
        .filter(|slot| !slot.is_empty())
        .filter_map(|slot| {
            let bytes = crafting.remainder(slot)?;
            fastnbt::from_bytes(&bytes).ok()
        });
    Some(std::iter::once(product).chain(remainders).collect())
}

impl Layout {
    fn start_if_ready(&self, world: World<'_>, kinetics: &mut Kinetics) {
        let mut all_idle = true;
        let mut ready = true;
        let mut has_item = false;
        let mut moving = false;
        let mut triggered = false;
        for &(pos, _) in &self.nodes {
            let Some(be) = kinetics.get_mut(pos) else {
                return;
            };
            let speed = be.get_speed();
            let Some(crafter) = &mut be.crafter else {
                return;
            };
            let data = &mut crafter.data;
            all_idle &= data.phase == Phase::Idle;
            ready &= data.covered || data.slot.is_some();
            has_item |= data.slot.is_some();
            moving |= speed != 0.0;
            if data.phase != Phase::Accepting {
                let powered = world.has_neighbor_signal(pos);
                if data.was_powered != powered {
                    triggered |= powered && speed != 0.0;
                    data.was_powered = powered;
                    be.dirty = true;
                }
            }
        }
        if !all_idle || !has_item || !moving || !(ready || triggered) {
            return;
        }
        for &(pos, block) in &self.nodes {
            let leaf = preceding(kinetics, pos, block).next().is_none();
            edit(kinetics, pos, |data| {
                if let Some(stack) = data.slot.take() {
                    data.grouped_items.push(GridItem {
                        position: block.grid_position(pos),
                        stack,
                    });
                }
                data.phase = if leaf {
                    Phase::Assembling
                } else {
                    Phase::Accepting
                };
                data.countdown = i32::from(leaf);
            });
        }
    }

    fn output(&self, world: World<'_>, kinetics: &mut Kinetics, pos: Pos, block: CrafterBlock) {
        let target = block.target(pos);
        let side = block.target_face() ^ 1;
        let target_accepts = matches!(
            kinetics.kind(target),
            Some(Kind::Belt(_) | Kind::Crafter(_))
        ) || kinetics.depots.contains_key(&target)
            || CONTAINERS
                .get()
                .and_then(|containers| containers.at(world, target, side))
                .is_some();
        if !target_accepts {
            self.eject(world, kinetics);
            return;
        }

        let mut items = Vec::new();
        edit(kinetics, pos, |data| {
            items = std::mem::take(&mut data.grouped_items)
        });
        items.retain_mut(|item| {
            let remaining = count(&item.stack);
            let stack = TransportedItemStack::new(item.stack.clone());
            let inserted = crate::funnel::insert(world, kinetics, target, side, &stack, false);
            if inserted >= remaining {
                false
            } else {
                item.stack = with_count(&item.stack, remaining - inserted);
                true
            }
        });
        if items.is_empty() {
            self.eject(world, kinetics);
        } else {
            edit(kinetics, pos, |data| {
                data.grouped_items = items;
                data.phase = Phase::Inserting;
            });
        }
    }

    fn tick(&self, world: World<'_>, kinetics: &mut Kinetics, time: u64) {
        self.start_if_ready(world, kinetics);
        for &(pos, block) in &self.nodes {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let Some(snapshot) = be.crafter.as_ref().map(|crafter| &crafter.data) else {
                continue;
            };
            let phase = snapshot.phase;
            if phase == Phase::Inserting {
                if time.is_multiple_of(INSERT_INTERVAL)
                    || matches!(kinetics.kind(block.target(pos)), Some(Kind::Belt(_)))
                {
                    self.output(world, kinetics, pos, block);
                }
                continue;
            }
            if !matches!(
                phase,
                Phase::Assembling | Phase::Exporting | Phase::Crafting
            ) {
                continue;
            }
            let speed = be.get_speed().abs();
            if speed == 0.0 {
                continue;
            }
            let countdown = snapshot.countdown - (speed as i32).clamp(4, 250);
            if countdown >= 0 {
                edit(kinetics, pos, |data| data.countdown = countdown);
                continue;
            }
            match phase {
                Phase::Assembling if pos != self.root => {
                    edit(kinetics, pos, |data| {
                        data.phase = Phase::Exporting;
                        data.countdown = if data.grouped_items.is_empty() {
                            0
                        } else {
                            EXPORT_TIME
                        };
                    });
                }
                Phase::Assembling => {
                    let Some(products) = result(world, &snapshot.grouped_items) else {
                        self.eject(world, kinetics);
                        break;
                    };
                    edit(kinetics, pos, |data| {
                        data.phase = Phase::Crafting;
                        data.countdown = CRAFT_TIME;
                        let [x, y] = block.grid_position(pos);
                        data.grouped_items = (x..)
                            .zip(products)
                            .map(|(x, stack)| GridItem {
                                position: [x, y],
                                stack,
                            })
                            .collect();
                    });
                }
                Phase::Exporting => {
                    let mut moved = Vec::new();
                    edit(kinetics, pos, |data| {
                        moved = std::mem::take(&mut data.grouped_items);
                        data.phase = Phase::Waiting;
                        data.countdown = 0;
                    });
                    let target = block.target(pos);
                    let Some(target_block) = plane_block(kinetics, target, block.facing) else {
                        edit(kinetics, pos, |data| data.grouped_items = moved);
                        self.eject(world, kinetics);
                        break;
                    };
                    let ready = preceding(kinetics, target, target_block).all(|other| {
                        data(kinetics, other).is_some_and(|data| data.phase == Phase::Waiting)
                    });
                    edit(kinetics, target, |data| {
                        data.grouped_items.extend(moved);
                        if ready {
                            data.phase = Phase::Assembling;
                            data.countdown = 1;
                        }
                    });
                }
                Phase::Crafting => {
                    self.output(world, kinetics, pos, block);
                }
                _ => {}
            }
        }
    }
}

pub(crate) fn tick(world: World<'_>, kinetics: &mut Kinetics, time: u64) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Crafter) {
        return;
    }
    let mut seen = HashSet::new();
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Crafter);
    for &pos in &positions {
        let Some(Kind::Crafter(block)) = kinetics.kind(pos) else {
            continue;
        };
        if !seen.contains(&pos)
            && let Some(layout) = Layout::discover(world, kinetics, pos, block)
        {
            seen.extend(layout.nodes.iter().map(|&(pos, _)| pos));
            layout.tick(world, kinetics, time);
        }
        if let Some(be) = kinetics.get_mut(pos) {
            if be.get_speed() != 0.0
                && let Some(owner) = &mut be.advancement_owner
            {
                owner.award(world, "create:mechanical_crafter");
            }
            if let Some(crafter) = &mut be.crafter {
                crafter.render(world, pos, block);
            }
        }
    }
    kinetics.recycle_positions(positions);
}
