//! The released BasinValueBox configures the recipe result, not the inputs.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};

use super::{Basin, center};
use crate::{
    STACKS, WRENCH,
    belt_inventory::{TransportedItemStack, count, item_display, remove_display, with_count},
    filtering::{self, Filter},
    processing_recipes::item_id,
};

const KEY: &str = "Filter";
const SIDES: [[f32; 3]; 4] = [
    [0.5, 0.75, -0.003125],
    [0.5, 0.75, 1.003125],
    [-0.003125, 0.75, 0.5],
    [1.003125, 0.75, 0.5],
];

pub(super) type Displays = [Option<TransportedItemStack>; 4];

pub(super) fn load(data: &filtering::Compound) -> Filter {
    let mut filter = Filter::default();
    filter.stack = data
        .get(KEY)
        .filter(|item| count(item) > 0 && item_id(item).is_some_and(|id| id != "minecraft:air"))
        .cloned();
    filter
}

fn owned(item: &Value) -> bool {
    item_id(item).is_some_and(filtering::is_filter_item)
}

pub(super) fn use_plate(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let side = context.face.checked_sub(2)?;
    let at = SIDES.get(usize::from(side))?;
    let distance: f32 = context
        .hit
        .into_iter()
        .zip(at)
        .map(|(hit, center)| (hit - center).powi(2))
        .sum();
    if distance >= 0.25 * 0.25 || !context.main_hand {
        return None;
    }
    let player = context.player?;
    if !player.may_build() {
        return Some(BlockUseResult::Fail);
    }
    let before = context.stack.read().unwrap_or_default();
    let item = if before.is_empty() {
        None
    } else {
        let Ok(item) = fastnbt::from_bytes::<Value>(&before) else {
            return Some(BlockUseResult::Fail);
        };
        match item_id(&item) {
            Some(WRENCH) => return None,
            Some(_) => Some(item),
            None => return Some(BlockUseResult::Fail),
        }
    };
    Some(if configure(context, &before, item.as_ref()).is_some() {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn configure(context: &mut UseBlock<'_>, held: &[u8], item: Option<&Value>) -> Option<()> {
    let (world, pos) = (context.world, context.position);
    let expected = world.entity_snapshot(pos)?;
    if expected.state != context.state {
        return None;
    }
    let mut basin = Basin::from_bytes(&expected.nbt)?;
    if basin.recipe_filter.stack.is_none() && item.is_none() {
        return Some(());
    }
    let product = match basin
        .recipe_filter
        .stack
        .as_ref()
        .filter(|item| owned(item))
    {
        Some(installed) => fastnbt::to_bytes(installed).ok()?,
        None => Vec::new(),
    };
    if let Some(item) = item {
        basin.data.insert(KEY.into(), with_count(item, 1));
    } else {
        basin.data.remove(KEY);
    }
    let replacement = basin.saved()?;
    let edit = BlockEntityEdit {
        position: pos,
        expected: &expected,
        replacement: &replacement,
    };
    let committed = if let Some(item) = item.filter(|item| !context.creative && owned(item)) {
        let remaining = if count(item) <= 1 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&with_count(item, count(item) - 1)).ok()?
        };
        player_transactions::require().ok()?.exchange_held(
            context,
            held,
            &remaining,
            &product,
            Some(edit),
            |other| merge_return(&product, other),
        )
    } else if !product.is_empty() {
        return_installed(context, held, &product, edit)?
    } else {
        multi_entity_cas::require().ok()?.compare(
            world,
            &[Participant {
                position: pos,
                expected: &expected,
                replacement: &replacement,
            }],
        )
    };
    committed.then(|| {
        let name = item.and_then(item_id).unwrap_or("any result");
        context.action_bar(&format!("Filter: {name}"));
    })
}

fn merge_return(product: &[u8], other: &[u8]) -> Option<Vec<u8>> {
    let target: Value = fastnbt::from_bytes(other).ok()?;
    let old: Value = fastnbt::from_bytes(product).ok()?;
    let max = STACKS.get()?.info(other)?.max_count as i32;
    let added = count(&target).checked_add(count(&old))?;
    if added > max || !filtering::same_item(&old, &target, true) {
        return None;
    }
    fastnbt::to_bytes(&with_count(&target, added)).ok()
}

/// An item-on-block callback may still own a staged hand, even when empty.
/// Use the player slot transaction that mirrors that hand rather than the
/// direct block-give API, which rejects staged interaction callbacks.
fn return_installed(
    ctx: &UseBlock<'_>,
    held: &[u8],
    product: &[u8],
    edit: BlockEntityEdit<'_>,
) -> Option<bool> {
    let player = ctx.player?;
    let selected = player.player_selected_slot()?;
    let tx = player_transactions::require().ok()?;
    if held.is_empty() {
        return Some(tx.compare(
            ctx.world,
            player,
            &[SlotEdit {
                slot: selected,
                expected: held,
                replacement: product,
            }],
            Some(edit),
        ));
    }
    let guard = SlotEdit {
        slot: selected,
        expected: held,
        replacement: held,
    };
    let mut empty_slot = None;
    for slot in (0..36).filter(|&slot| slot != selected) {
        let Some(other) = player.player_inventory_stack(slot) else {
            empty_slot = empty_slot.or(Some(slot));
            continue;
        };
        if let Some(merged) = merge_return(product, &other) {
            let credit = SlotEdit {
                slot,
                expected: &other,
                replacement: &merged,
            };
            return Some(tx.compare(ctx.world, player, &[guard, credit], Some(edit)));
        }
    }
    if let Some(slot) = empty_slot {
        let credit = SlotEdit {
            slot,
            expected: &[],
            replacement: product,
        };
        Some(tx.compare(ctx.world, player, &[guard, credit], Some(edit)))
    } else {
        Some(tx.compare_block_drop(ctx.world, player, guard, edit, product))
    }
}

pub(super) fn render(world: World<'_>, pos: Pos, sample: Option<&Value>, displays: &mut Displays) {
    for (i, (xyz, display)) in SIDES.iter().zip(displays).enumerate() {
        let side = i as u8 + 2;
        let mut shown = item_display(
            [
                f64::from(pos.x) + f64::from(xyz[0]),
                f64::from(pos.y) + f64::from(xyz[1]),
                f64::from(pos.z) + f64::from(xyz[2]),
            ],
            filtering::preview_angle(side),
            true,
        );
        shown.scale = 0.24;
        filtering::render(world, sample, display, shown);
    }
}

pub(super) fn clear(world: World<'_>, filters: &mut Displays) {
    for shown in filters.iter_mut().filter_map(Option::take) {
        remove_display(world, &shown);
    }
}

pub(super) fn drop_installed(world: World<'_>, pos: Pos, filter: &Filter) {
    if let Some(item) = filter.stack.as_ref().filter(|item| owned(item))
        && let Some(stacks) = STACKS.get()
        && let Ok(bytes) = fastnbt::to_bytes(item)
    {
        stacks.spawn(world, center(pos), [0.0, 0.125, 0.0], &bytes);
    }
}
