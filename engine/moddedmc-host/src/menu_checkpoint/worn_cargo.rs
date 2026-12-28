//! Exact native worn-cargo settlement and owner-image validation.

use pumpkin_core::entity::player::Player;
use pumpkin_data::data_component_impl::{ContainerImpl, EquipmentSlot};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::native_menu::PlayerSnapshot;

use super::{DropPlan, Image, WornCargoPrepared, metadata, same_items, same_stack};

pub fn owner_cargo_matches(stack: &ItemStack, slots: &[ItemStack]) -> bool {
    if slots.is_empty() || slots.len() > 54 {
        return false;
    }
    let mut seen = 0u64;
    if let Some(contents) = stack.get_data_component::<ContainerImpl>() {
        for (slot, stack) in &contents.items {
            let slot = usize::from(*slot);
            let Some(actual) = slots.get(slot) else {
                return false;
            };
            if seen & (1 << slot) != 0
                || stack.is_empty()
                || stack.item_count > stack.get_max_stack_size()
                || !same_stack(actual, stack)
            {
                return false;
            }
            seen |= 1 << slot;
        }
    }
    slots
        .iter()
        .enumerate()
        .all(|(slot, stack)| stack.is_empty() == (seen & (1 << slot) == 0))
}

/// The real active owner's ordered live preimages, never a synthetic cargo
/// archive. The ordered grid is checked in its live screen, while the
/// existing paid-grid NBT recovery field retains occupied ingredients cold.
pub struct WornCargoBefore<'a> {
    pub owner: &'a str,
    pub tag_generation: u64,
    pub active_view: Option<&'a pumpkin_inventory::screen_handler::SharedScreenHandler>,
    pub recipe_revision: Option<u64>,
    pub expected_owner: &'a ItemStack,
    pub player: &'a PlayerSnapshot,
    pub grid: &'a [ItemStack],
    pub cargo: &'a [ItemStack],
    pub cursor: &'a ItemStack,
}

pub struct WornCargoAfter<'a> {
    pub player: &'a mut PlayerSnapshot,
    pub grid: &'a [ItemStack],
    pub cargo: &'a [ItemStack],
    pub cursor: &'a ItemStack,
    pub effects: &'a [pumpkin_inventory::screen_handler::SlotClickEffect],
    pub crafts: &'a pumpkin_inventory::screen_handler::CraftReceipts,
}

fn same_ordered_stacks(left: &[ItemStack], right: &[ItemStack]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_stack(a, b))
}

fn worn_cargo_conserved(
    before: &WornCargoBefore<'_>,
    after: &WornCargoAfter<'_>,
    receipts: &[pumpkin_inventory::screen_handler::CraftReceipt],
    drops: &[&ItemStack],
) -> bool {
    // Owner component has not yet been rewritten. Balance actual ordinary
    // slots, cursor, real grid, cargo and dropped items, with only a trusted
    // native ResultSlot recipe receipt permitted to transform item identities.
    let left = before
        .player
        .main()
        .iter()
        .chain(before.player.equipment().equipment.values())
        .chain(before.grid)
        .chain(before.cargo)
        .chain(std::iter::once(before.cursor))
        .chain(receipts.iter().flat_map(|receipt| &receipt.produced));
    let right = after
        .player
        .main()
        .iter()
        .chain(after.player.equipment().equipment.values())
        .chain(after.grid)
        .chain(after.cargo)
        .chain(std::iter::once(after.cursor))
        .chain(drops.iter().copied())
        .chain(receipts.iter().flat_map(|receipt| &receipt.consumed));
    same_items(left, right)
}

fn prepare_worn_owner(
    before: &WornCargoBefore<'_>,
    player: &mut PlayerSnapshot,
    grid: &[ItemStack],
    cargo: &[ItemStack],
    receipts_empty: bool,
) -> Option<(bool, bool)> {
    let old = before.expected_owner;
    let cargo_changed = !same_ordered_stacks(before.cargo, cargo);
    let exited = !same_stack(old, &player.equipment().get(&EquipmentSlot::CHEST));
    if exited {
        // An actual ordinary chest removal may exit, retaining the original
        // full owner image in the already-paid physical player/cursor/drop.
        // It cannot simultaneously edit cargo or leave an unpaid live grid.
        if cargo_changed || !receipts_empty || grid.iter().any(|stack| !stack.is_empty()) {
            return None;
        }
    } else if cargo_changed {
        let mut replacement = old.clone();
        replacement.set_data_component(ContainerImpl {
            items: cargo
                .iter()
                .enumerate()
                .filter(|(_, stack)| !stack.is_empty())
                .map(|(index, stack)| (index as u8, stack.clone()))
                .collect(),
        });
        if !owner_cargo_matches(&replacement, cargo)
            || !player.replace_owner_slot(38, old, replacement)
        {
            return None;
        }
    }
    Some((cargo_changed, exited))
}

/// Validate a native worn-cargo trial and derive the exact physical item
/// component replacement, never accepting a caller-supplied replacement NBT.
pub fn prepare_worn_cargo(
    player: &Player,
    save: &pumpkin_inventory::native_menu::MenuSave<'_>,
    before: &WornCargoBefore<'_>,
    after: &mut WornCargoAfter<'_>,
) -> Option<WornCargoPrepared> {
    use pumpkin_inventory::screen_handler::SlotClickEffect;
    let old = before.expected_owner;
    if player.is_creative()
        || player.is_spectator()
        || old.is_empty()
        || old.item_count != 1
        || old
            .item
            .identifier()
            .split_once(':')
            .map(|(namespace, _)| namespace)
            != Some(before.owner)
        || !same_stack(old, &before.player.equipment().get(&EquipmentSlot::CHEST))
        || before.cargo.len() != 27
        || after.cargo.len() != 27
        || before.grid.len() != 4
        || after.grid.len() != 4
        || !owner_cargo_matches(old, before.cargo)
        || before.player.selected() != after.player.selected()
        || metadata(&save.nbt)? != save.predecessor
    {
        return None;
    }
    let receipts = after.crafts.checked()?;
    let drops: Vec<_> = after
        .effects
        .iter()
        .filter_map(|effect| match effect {
            SlotClickEffect::Drop(stack, _) => Some(stack),
            SlotClickEffect::Equipment(..) | SlotClickEffect::ItemAction(_) => None,
        })
        .collect();
    if drops.len() > moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS
        || !worn_cargo_conserved(before, after, receipts, &drops)
    {
        return None;
    }
    let (cargo_changed, exited) = prepare_worn_owner(
        before,
        after.player,
        after.grid,
        after.cargo,
        receipts.is_empty(),
    )?;
    let compact_grid = |grid: &[ItemStack]| {
        grid.iter()
            .filter(|stack| !stack.is_empty())
            .cloned()
            .collect::<Vec<_>>()
    };
    let previous = Image::capture(
        player.gameprofile.id,
        save.predecessor.0,
        before.player,
        before.cursor,
        compact_grid(before.grid),
    );
    if !previous.matches_nbt(&save.nbt) {
        return None;
    }
    let before_bytes = previous.encode()?;
    let changed = exited
        || cargo_changed
        || !before.player.same_state(after.player)
        || !same_stack(before.cursor, after.cursor)
        || !same_ordered_stacks(before.grid, after.grid)
        || !drops.is_empty()
        || !receipts.is_empty();
    if !changed {
        return Some(WornCargoPrepared {
            before: before_bytes,
            after: None,
            drops: Vec::new(),
            exited,
        });
    }
    let next = Image::capture(
        player.gameprofile.id,
        save.predecessor.0.checked_add(1)?,
        after.player,
        after.cursor,
        compact_grid(after.grid),
    );
    let mut nbt = save.nbt.clone();
    next.write_nbt(&mut nbt)?;
    let drops = drops
        .iter()
        .enumerate()
        .map(|(index, stack)| DropPlan::capture(player, next.revision, index, stack, false))
        .collect::<Option<Vec<_>>>()?;
    Some(WornCargoPrepared {
        before: before_bytes,
        after: Some((next.encode()?, nbt)),
        drops,
        exited,
    })
}

#[cfg(test)]
#[test]
fn worn_cargo_requires_a_paid_native_debit_before_owner_replacement() -> Result<(), &'static str> {
    use pumpkin_data::item::Item;
    use pumpkin_inventory::{
        entity_equipment::EntityEquipment, inventory::Inventory,
        player::player_inventory::PlayerInventory, screen_handler::CraftReceipts,
    };
    use std::sync::{Arc, Mutex};
    let gear = [
        (36, EquipmentSlot::FEET),
        (37, EquipmentSlot::LEGS),
        (38, EquipmentSlot::CHEST),
        (39, EquipmentSlot::HEAD),
        (40, EquipmentSlot::OFF_HAND),
    ]
    .into_iter()
    .collect();
    let inventory =
        PlayerInventory::new(Arc::new(Mutex::new(EntityEquipment::new())), Arc::new(gear));
    let mut old = ItemStack::new(1, &Item::SHULKER_BOX);
    let stone = ItemStack::new(3, &Item::STONE);
    old.set_data_component(ContainerImpl {
        items: vec![(2, stone.clone())],
    });
    inventory
        .entity_equipment
        .lock()
        .map_err(|_| "test equipment lock")?
        .put(&EquipmentSlot::CHEST, old.clone());
    let original = PlayerSnapshot::capture(&inventory);
    let mut cargo = vec![ItemStack::EMPTY.clone(); 27];
    cargo[2] = stone.clone();
    let empty_grid = vec![ItemStack::EMPTY.clone(); 4];
    let before = WornCargoBefore {
        owner: "minecraft",
        tag_generation: 1,
        active_view: None,
        recipe_revision: Some(1),
        expected_owner: &old,
        player: &original,
        grid: &empty_grid,
        cargo: &cargo,
        cursor: ItemStack::EMPTY,
    };
    inventory.set_stack(0, stone.copy_with_count(2));
    let mut trial_player = PlayerSnapshot::capture(&inventory);
    let mut remaining = cargo.clone();
    remaining[2] = stone.copy_with_count(1);
    assert!(owner_cargo_matches(&old, &cargo));
    assert!(!owner_cargo_matches(&old, &remaining));
    let mut duplicate = old.clone();
    duplicate.set_data_component(ContainerImpl {
        items: vec![(2, stone.clone()), (2, stone)],
    });
    assert!(!owner_cargo_matches(&duplicate, &cargo));
    let crafts = CraftReceipts::default();
    let checked = crafts.checked().ok_or("valid empty craft receipts")?;
    let mut after = WornCargoAfter {
        player: &mut trial_player,
        grid: &empty_grid,
        cargo: &remaining,
        cursor: ItemStack::EMPTY,
        effects: &[],
        crafts: &crafts,
    };
    assert!(worn_cargo_conserved(&before, &after, checked, &[]));
    after.cargo = &cargo;
    assert!(!worn_cargo_conserved(&before, &after, checked, &[]));
    Ok(())
}
