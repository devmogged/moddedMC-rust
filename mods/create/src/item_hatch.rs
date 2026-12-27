//! Create 6.0.10 Item Hatch: filtered, unsided transfer into its attached inventory.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    containers::{Container, NO_FACE},
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, SlotEdit},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTAINERS, CONTENT, DIRECTIONS, EFFECTS, STACKS, StateIds, WRENCH,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::{read, shift},
    filtering::{self, Filter},
    kinetics::FACES,
    processing_recipes::item_id,
    steam_engine::{compose, spin},
};

pub(crate) const ID: &str = "create:item_hatch";
const OPEN_TICKS: i64 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Hatch {
    facing: u8,
    open: bool,
    wet: bool,
}
impl Hatch {
    fn all() -> impl Iterator<Item = Self> {
        (2..6).flat_map(|facing| {
            (0..4).map(move |bits| Self {
                facing,
                open: bits & 1 != 0,
                wet: bits & 2 != 0,
            })
        })
    }
    fn props(self) -> String {
        format!(
            "facing={},open={},waterlogged={}",
            DIRECTIONS[self.facing as usize], self.open, self.wet
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.props()))
    }
    fn yaw(self) -> i16 {
        match self.facing {
            2 => 0,
            3 => 180,
            4 => 270,
            _ => 90,
        }
    }
    fn shape(self) -> [ShapeBox; 4] {
        moddedmc_api::services::create_fluid_tanks::hatch::shape(usize::from(self.facing - 2))
    }
    fn filter_center(self) -> [f32; 3] {
        let normal = FACES[self.facing as usize];
        [
            0.5 + normal[0] as f32 * 1.5 / 16.0,
            5.15 / 16.0,
            0.5 + normal[2] as f32 * 1.5 / 16.0,
        ]
    }
    fn filter_hit(self, hit: [f32; 3]) -> bool {
        let [x, y, z] = self.filter_center();
        (hit[0] - x).powi(2) + (hit[1] - y + 0.125).powi(2) + (hit[2] - z).powi(2)
            < (0.5_f32 * 0.965 / 2.0).powi(2)
    }
    fn display(self, pos: Pos) -> ItemDisplay {
        let [x, y, z] = self.filter_center();
        let yaw = f32::from((self.yaw() + 180) % 360);
        ItemDisplay {
            position: [
                f64::from(pos.x) + f64::from(x),
                f64::from(pos.y) + f64::from(y),
                f64::from(pos.z) + f64::from(z),
            ],
            rotation: compose(spin(1, yaw.to_radians()), spin(0, (-45_f32).to_radians())),
            scale: 0.24125,
            ..belt_inventory::item_display([0.0; 3], 0, true)
        }
    }
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Hatch::all()
        .map(|s| {
            (
                s,
                s.props(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", s.wet),
                s.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(s, properties, physical, shape)| State {
            properties,
            physical,
            model: "",
            rotating_model: if s.open {
                "create:block/item_hatch/block_open"
            } else {
                "create:block/item_hatch/block_closed"
            },
            x: 0,
            y: 0,
            orientation: crate::directed_detector::orientation(0, s.yaw()),
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Item Hatch",
            entity: ID,
            item_model: "create:item/item_hatch",
            states: &states,
        },
        Some(crate::placed_state),
    )
}
pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for s in Hatch::all() {
        states.add(content, ID, &s.props(), None);
        if let Some(id) = s.id(content) {
            states.hatches.insert(id, s);
        }
    }
}
pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    if !(2..6).contains(&args.face) {
        return None;
    }
    Hatch {
        facing: args.face,
        open: false,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    }
    .id(*CONTENT.get()?)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    #[serde(flatten)]
    filter: Filter,
    #[serde(rename = "moddedmc:CloseAt")]
    close_at: i64,
}
impl Data {
    fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        fastnbt::from_bytes(&world.entity(pos)?).ok()
    }
    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|b| world.set_entity(pos, &b))
    }
}
#[derive(Default)]
pub(crate) struct Active {
    displays: HashMap<Pos, Option<TransportedItemStack>>,
    dirty: HashSet<Pos>,
    pending: HashSet<Pos>,
}

fn set_open(world: World<'_>, pos: Pos, state: Hatch, open: bool) -> bool {
    if state.open == open {
        return true;
    }
    let Some(id) = CONTENT.get().and_then(|&c| Hatch { open, ..state }.id(c)) else {
        return false;
    };
    world.write(&[BlockUpdate {
        position: pos,
        state: id,
        flags: content::UPDATE_ALL,
    }]) == 1
}
fn eligible(item: &Value) -> bool {
    let Some(id) = item_id(item) else {
        return false;
    };
    // Vanilla shulker boxes cannot fit inside container items. Other modded
    // item-specific restrictions require the corresponding host stack query.
    id != "minecraft:air"
        && count(item) > 0
        && !(id.starts_with("minecraft:") && id.ends_with("shulker_box"))
}
fn remainder_count(original: &Value, bytes: &[u8]) -> Option<i32> {
    if bytes.is_empty() {
        return Some(0);
    }
    let rest: Value = fastnbt::from_bytes(bytes).ok()?;
    let n = count(&rest);
    (filtering::same_item(original, &rest, true) && (0..=count(original)).contains(&n)).then_some(n)
}
fn return_stack(context: &UseBlock<'_>, item: &Value, amount: i32) {
    if amount <= 0 {
        return;
    }
    if let Ok(bytes) = fastnbt::to_bytes(&with_count(item, amount))
        && !context.give(&bytes)
        && let Some(stacks) = STACKS.get()
    {
        stacks.spawn(
            context.world,
            [context.position.x, context.position.y, context.position.z]
                .map(|v| f64::from(v) + 0.5),
            [0.0, 0.125, 0.0],
            &bytes,
        );
    }
}
fn owned_filter(item: &Value) -> bool {
    item_id(item)
        .is_some_and(|id| matches!(id, crate::list_filter::ID | crate::attribute_filter::ID))
}

/// Debit exact live inventory stacks before inserting into the container;
/// return failed insertions after the scan, as in ItemHatchBlock.
fn deposit_slots(
    context: &UseBlock<'_>,
    target: &Container<'_>,
    filter: &Filter,
    slots: impl IntoIterator<Item = u32>,
) -> Option<bool> {
    let player = context.player?;
    let transactions = player_transactions::require().ok()?;
    let mut inserted = false;
    let mut failed = Vec::new();
    for slot in slots {
        let Some(before) = player.player_inventory_stack(slot) else {
            continue;
        };
        let Ok(item) = fastnbt::from_bytes::<Value>(&before) else {
            continue;
        };
        if !eligible(&item) || !filter.matches(&item) {
            continue;
        }
        let Some(rest) = target
            .insert_stacked(&before, true)
            .and_then(|b| remainder_count(&item, &b))
        else {
            continue;
        };
        let accepted = count(&item) - rest;
        if accepted <= 0 {
            continue;
        }
        let transfer = with_count(&item, accepted);
        let Ok(bytes) = fastnbt::to_bytes(&transfer) else {
            continue;
        };
        let after = if rest == 0 {
            Vec::new()
        } else if let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, rest)) {
            bytes
        } else {
            continue;
        };
        if !transactions.compare(
            context.world,
            player,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &after,
            }],
            None,
        ) {
            continue;
        }
        let remaining = match target.insert_stacked(&bytes, false) {
            None => accepted,
            Some(rest) => remainder_count(&transfer, &rest).unwrap_or(0),
        };
        inserted |= remaining < accepted;
        if remaining > 0 {
            failed.push((transfer, remaining));
        }
    }
    for (item, amount) in failed {
        return_stack(context, &item, amount);
    }
    Some(inserted)
}
fn set_filter(context: &mut UseBlock<'_>, data: &mut Data, held: Option<&Value>) -> BlockUseResult {
    let previous = data.filter.stack.take();
    data.filter.stack = held.map(|item| with_count(item, 1));
    if !data.save(context.world, context.position) {
        return BlockUseResult::Fail;
    }
    if !context.creative && held.is_some_and(owned_filter) {
        context.stack.shrink(1);
    }
    if let Some(previous) = previous.filter(owned_filter) {
        return_stack(context, &previous, 1);
    }
    context.action_bar(&format!(
        "Filter: {}",
        held.and_then(item_id).unwrap_or("any item")
    ));
    BlockUseResult::Success
}

pub(crate) fn fluid_filter(
    context: &mut UseBlock<'_>,
    facing: u8,
    held: Option<&Value>,
) -> Result<Filter, BlockUseResult> {
    let mut data = Data::load(context.world, context.position).ok_or(BlockUseResult::Fail)?;
    let hatch = Hatch {
        facing,
        open: false,
        wet: false,
    };
    if !context.sneaking
        && hatch.filter_hit(context.hit)
        && context.player.is_some_and(|p| p.may_build())
    {
        return Err(set_filter(context, &mut data, held));
    }
    Ok(data.filter)
}

/// Absent or unsupported admission retains the legacy route. A genuine
/// admitted full bank or rejected filter is an ordinary no-payment success.
fn admitted_hatch_offer<T>(admission: Option<Option<T>>, matches_filter: bool) -> Option<Option<T>> {
    admission.map(|plan| plan.filter(|_| matches_filter))
}

/// A real ordinary hand can settle one item into one actual mounted Barrel.
/// The same borrowed world state is used throughout; never re-enter WORLDS.
fn ordinary_portable_deposit(
    context: &mut UseBlock<'_>,
    state: Hatch,
    data: &Data,
    item: &Value,
    target: Pos,
    kinetics: &mut crate::Kinetics,
) -> Option<BlockUseResult> {
    if !context.with_item || !context.main_hand || context.sneaking || context.creative
        || count(item) != 1 || context.stack.count() != 1 || !eligible(item)
        || !item_id(item).is_some_and(|id| id.starts_with("minecraft:"))
    {
        return None;
    }
    let player = context.player.filter(|player|
        !player.is_simulated_player() && player.may_build())?;
    let world = context.world;
    let pos = context.position;
    let port = world.entity_snapshot(target)?;
    if !crate::portable_interface::connected_standard_storage(port.state) {
        return None;
    }
    let hatch = world.entity_snapshot(pos).filter(|snapshot| snapshot.state == context.state)?;
    let current: Data = fastnbt::from_bytes(&hatch.nbt).ok()?;
    if fastnbt::to_value(&current).ok()? != fastnbt::to_value(data).ok()? {
        return None;
    }
    let slot = player.player_selected_slot().filter(|&slot| slot < 9)?;
    let held = player.player_inventory_stack(slot)?;
    if &fastnbt::from_bytes::<Value>(&held).ok()? != item {
        return None;
    }
    let Some(plan) = admitted_hatch_offer(
        crate::portable_storage::prepare_hatch_deposit(
            world, kinetics, target, port.state, item,
        ),
        current.filter.matches(item),
    )? else {
        return Some(BlockUseResult::Success);
    };
    // From this point an admitted physical offer never falls back to the
    // legacy container path: a rejected commit owns no changed live image.
    let result = (|| {
        // Same close timer as the old ordinary deposit, but preserve every
        // other raw Hatch field and guard the port's complete loaded image.
        let mut hatch_data: HashMap<String, Value> = fastnbt::from_bytes(&hatch.nbt).ok()?;
        if !state.open {
            hatch_data.insert("moddedmc:CloseAt".into(),
                Value::Long(world.game_time()?.saturating_add(OPEN_TICKS)));
        }
        let hatch_next = fastnbt::to_bytes(&hatch_data).ok()?;
        let bearing = kinetics.get_mut(plan.controller)?.bearing.as_mut()?;
        if !multi_entity_cas::require_player().ok()?.compare_player(
            world,
            player,
            &[SlotEdit { slot, expected: &held, replacement: &[] }],
            &[
                Participant { position: pos, expected: &hatch, replacement: &hatch_next },
                Participant { position: target, expected: &port, replacement: &port.nbt },
                Participant { position: plan.controller, expected: &plan.expected, replacement: &plan.next },
            ],
            None,
        ) {
            return Some(BlockUseResult::Fail);
        }
        bearing.data = plan.data;
        if !state.open && set_open(world, pos, state, true) {
            kinetics.hatches.pending.insert(pos);
        }
        Some(deposit_cue(context))
    })();
    Some(result.unwrap_or(BlockUseResult::Fail))
}

pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    state: Hatch,
    kinetics: &mut crate::Kinetics,
) -> BlockUseResult {
    let world = context.world;
    let pos = context.position;
    let Some(mut data) = Data::load(world, pos) else {
        return BlockUseResult::Fail;
    };
    let held = context
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .filter(|item| count(item) > 0);
    if held.as_ref().and_then(item_id) == Some(WRENCH) {
        return BlockUseResult::Pass;
    }
    if !context.sneaking
        && state.filter_hit(context.hit)
        && context.player.is_some_and(|p| p.may_build())
    {
        let result = set_filter(context, &mut data, held.as_ref());
        if matches!(result, BlockUseResult::Success) {
            kinetics.hatches.dirty.insert(pos);
        }
        return result;
    }
    let target_pos = shift(pos, state.facing);
    if let Some(item) = held.as_ref()
        && let Some(result) = ordinary_portable_deposit(
            context, state, &data, item, target_pos, kinetics,
        )
    {
        return result;
    }
    let active = &mut kinetics.hatches;
    let Some(target) = CONTAINERS
        .get()
        .and_then(|c| c.at(world, target_pos, NO_FACE))
    else {
        return BlockUseResult::Fail;
    };
    if context.sneaking {
        // Shift-use deposits only the 27 non-hotbar inventory slots.
        match deposit_slots(context, &target, &data.filter, 9..36) {
            Some(true) => {}
            Some(false) => return BlockUseResult::Success,
            None => return BlockUseResult::Fail,
        }
    } else if !context.main_hand {
        // ItemHatchBlock reads Inventory.selected even when useItemOn was
        // invoked for the offhand; the interacting offhand stack stays intact.
        let Some(slot) = context
            .player
            .and_then(|player| player.player_selected_slot())
            .filter(|slot| *slot < 9)
        else {
            return BlockUseResult::Fail;
        };
        match deposit_slots(context, &target, &data.filter, [slot]) {
            Some(true) => {}
            Some(false) => return BlockUseResult::Success,
            None => return BlockUseResult::Fail,
        }
    } else {
        let Some(item) = held.filter(|item| eligible(item) && data.filter.matches(item)) else {
            return BlockUseResult::Success;
        };
        let Ok(bytes) = fastnbt::to_bytes(&item) else {
            return BlockUseResult::Fail;
        };
        let Some(rest) = target
            .insert_stacked(&bytes, true)
            .and_then(|b| remainder_count(&item, &b))
        else {
            return BlockUseResult::Fail;
        };
        let accepted = count(&item) - rest;
        if accepted <= 0 {
            return BlockUseResult::Success;
        }
        let transfer = with_count(&item, accepted);
        let Ok(bytes) = fastnbt::to_bytes(&transfer) else {
            return BlockUseResult::Fail;
        };
        context.stack.shrink(accepted as u32);
        let remaining = match target.insert_stacked(&bytes, false) {
            None => accepted, // host returns false before changing inventory
            Some(rest) => remainder_count(&transfer, &rest).unwrap_or(0),
        };
        return_stack(context, &transfer, remaining);
        if accepted == remaining {
            return BlockUseResult::Success;
        }
    }
    if !state.open {
        data.close_at = world.game_time().unwrap_or(0).saturating_add(OPEN_TICKS);
        if data.save(world, pos) && set_open(world, pos, state, true) {
            active.pending.insert(pos);
        }
    }
    deposit_cue(context)
}

fn deposit_cue(context: &UseBlock<'_>) -> BlockUseResult {
    let (world, pos) = (context.world, context.position);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            "create:item_hatch",
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    context.action_bar(if context.sneaking {
        "Deposited inventory"
    } else {
        "Deposited item"
    });
    BlockUseResult::Success
}
pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    active: &mut Active,
    event: &ContentEvent,
) {
    let pos = event.position;
    if event.reason != content::UNLOADED
        && let Some(state) = states.hatches.get(&read(world, pos))
    {
        active.displays.entry(pos).or_default();
        active.dirty.insert(pos);
        if state.open {
            active.pending.insert(pos);
        } else {
            active.pending.remove(&pos);
        }
    } else {
        active.pending.remove(&pos);
        active.dirty.remove(&pos);
        if let Some(Some(display)) = active.displays.remove(&pos) {
            belt_inventory::remove_display(world, &display);
        }
    }
}
pub(crate) fn tick(world: World<'_>, states: &StateIds, active: &mut Active) {
    let now = world.game_time().unwrap_or(i64::MAX);
    active.pending.retain(|&pos| {
        let Some(&state) = states.hatches.get(&read(world, pos)) else {
            return false;
        };
        if !state.open {
            return false;
        }
        let Some(mut data) = Data::load(world, pos) else {
            return true;
        };
        if now < data.close_at {
            return true;
        }
        if !set_open(world, pos, state, false) {
            return true;
        }
        data.close_at = 0;
        data.save(world, pos);
        false
    });
    for pos in active.dirty.drain() {
        if let (Some(state), Some(display), Some(data)) = (
            states.hatches.get(&read(world, pos)),
            active.displays.get_mut(&pos),
            Data::load(world, pos),
        ) {
            filtering::render(
                world,
                data.filter.stack.as_ref(),
                display,
                state.display(pos),
            );
        }
    }
}
pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(states) = crate::states() else {
        return;
    };
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !states.hatches.contains_key(&event.previous)
        || states.hatches.contains_key(&event.state)
    {
        return;
    }
    drop_filter(world, event.position);
}

pub(crate) fn drop_filter(world: World<'_>, pos: Pos) {
    if let Some(data) = Data::load(world, pos) {
        data.filter.drop_item(world, pos);
    }
}

#[cfg(test)]
mod portable_admission_tests {
    use super::*;

    #[test]
    fn unsupported_portable_offer_keeps_legacy_even_when_filter_refuses() {
        assert_eq!(admitted_hatch_offer::<u8>(None, false), None);
        assert_eq!(admitted_hatch_offer::<u8>(None, true), None);
        assert_eq!(admitted_hatch_offer::<u8>(Some(None), true), Some(None));
        assert_eq!(admitted_hatch_offer(Some(Some(7_u8)), false), Some(None));
        assert_eq!(admitted_hatch_offer(Some(Some(7_u8)), true), Some(Some(7)));
    }
}
