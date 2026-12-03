//! Create 6.0.10 Item Hatch: filtered, unsided transfer into its attached inventory.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    containers::{Container, NO_FACE},
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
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
        // SDK shapes use integral sixteenths; release fractional depths 3.8/5.8/7.8
        // are rounded outward by 0.2 of a sixteenth.
        [
            (1, 0, 15, 16, 2),
            (2, 2, 14, 13, 4),
            (2, 4, 14, 11, 6),
            (2, 6, 14, 9, 8),
        ]
        .map(|(lo, y, hi, top, depth)| {
            let (min, max) = match self.facing {
                2 => ([lo, y, 0], [hi, top, depth]),
                3 => ([lo, y, 16 - depth], [hi, top, 16]),
                4 => ([0, y, lo], [depth, top, hi]),
                _ => ([16 - depth, y, lo], [16, top, hi]),
            };
            ShapeBox { min, max }
        })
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
pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    state: Hatch,
    active: &mut Active,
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
        let previous = data.filter.stack.take();
        data.filter.stack = held.as_ref().map(|item| with_count(item, 1));
        if !data.save(world, pos) {
            return BlockUseResult::Fail;
        }
        if !context.creative && held.as_ref().is_some_and(owned_filter) {
            context.stack.shrink(1);
        }
        if let Some(previous) = previous.filter(owned_filter) {
            return_stack(context, &previous, 1);
        }
        active.dirty.insert(pos);
        context.action_bar(&format!(
            "Filter: {}",
            held.as_ref().and_then(item_id).unwrap_or("any item")
        ));
        return BlockUseResult::Success;
    }
    let Some(target) = CONTAINERS
        .get()
        .and_then(|c| c.at(world, shift(pos, state.facing), NO_FACE))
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
    if let Some(data) = Data::load(world, event.position) {
        data.filter.drop_item(world, event.position);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_states_and_directional_shapes() {
        assert_eq!(
            Hatch::all().map(Hatch::props).collect::<HashSet<_>>().len(),
            16
        );
        for s in Hatch::all() {
            let axis = crate::kinetics::face_axis(s.facing) as usize;
            let first = s.shape()[0];
            assert_eq!(first.max[axis] - first.min[axis], 2);
            assert!(if s.facing % 2 == 0 {
                first.min[axis] == 0
            } else {
                first.max[axis] == 16
            });
            let [x, y, z] = s.filter_center();
            assert!(s.filter_hit([x, y - 0.125, z]));
            assert!(!s.filter_hit([x, 0.95, z]));
        }
    }
    #[test]
    fn partial_remainder_is_component_exact_and_bounded() {
        let item = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":12i32,"components":{"minecraft:custom_name":"test"}});
        assert_eq!(remainder_count(&item, &[]), Some(0));
        assert_eq!(
            remainder_count(&item, &fastnbt::to_bytes(&with_count(&item, 5)).unwrap()),
            Some(5)
        );
        assert_eq!(
            remainder_count(&item, &fastnbt::to_bytes(&with_count(&item, 13)).unwrap()),
            None
        );
        let other = fastnbt::nbt!({"id":"minecraft:iron_ingot","count":5i32});
        assert_eq!(
            remainder_count(&item, &fastnbt::to_bytes(&other).unwrap()),
            None
        );
        assert!(!eligible(
            &fastnbt::nbt!({"id":"minecraft:red_shulker_box","count":1i32})
        ));
    }
}
