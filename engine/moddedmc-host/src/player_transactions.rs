//! Guarded player inventory edits with an optional custom entity participant.
use std::sync::{MutexGuard, RwLockWriteGuard};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::{BlockStateId, data_component_impl::EquipmentSlot, item_stack::ItemStack};
use pumpkin_inventory::{
    entity_equipment::EntityEquipment, player::player_inventory::PlayerInventory,
};

pub static TRANSACTIONS: abi::PlayerItemTransactionV1 = abi::PlayerItemTransactionV1 {
    size: size_of::<abi::PlayerItemTransactionV1>(),
    compare,
};

struct Edit {
    slot: usize,
    expected: ItemStack,
    replacement: ItemStack,
}

fn parse_stack(data: Str) -> Option<ItemStack> {
    if data.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    if data.ptr.is_null() {
        return None;
    }
    let stack = crate::stacks::read_stack(data)?;
    (!stack.is_empty()).then_some(stack)
}

fn parse_edits(edits: &[abi::PlayerSlotEdit]) -> Option<Vec<Edit>> {
    let mut used = 0u64;
    let mut result = Vec::with_capacity(edits.len());
    for edit in edits {
        let slot = usize::try_from(edit.slot).ok()?;
        if !(slot < PlayerInventory::MAIN_SIZE || slot == PlayerInventory::OFF_HAND_SLOT)
            || used & (1 << slot) != 0
        {
            return None;
        }
        used |= 1 << slot;
        let expected = parse_stack(edit.expected)?;
        let replacement = parse_stack(edit.replacement)?;
        if !replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size() {
            return None;
        }
        result.push(Edit {
            slot,
            expected,
            replacement,
        });
    }
    Some(result)
}

fn same(a: &ItemStack, b: &ItemStack) -> bool {
    (a.is_empty() && b.is_empty()) || a.are_equal(b)
}

struct Prepared<'a> {
    equipment: MutexGuard<'a, EntityEquipment>,
    main: RwLockWriteGuard<'a, [ItemStack; PlayerInventory::MAIN_SIZE]>,
    offhand: EquipmentSlot,
}

fn prepare<'a>(inventory: &'a PlayerInventory, edits: &[Edit]) -> Option<Prepared<'a>> {
    // Never wait for player inventory while the world/entity locks are held.
    // Take equipment before main inventory, like PlayerInventory::swap_item.
    let equipment = inventory.entity_equipment.try_lock().ok()?;
    let main = inventory.main_inventory.try_write().ok()?;
    let offhand = inventory
        .equipment_slots
        .get(&PlayerInventory::OFF_HAND_SLOT)?
        .clone();
    for edit in edits {
        if edit.slot == PlayerInventory::OFF_HAND_SLOT {
            if !same(&equipment.get(&offhand), &edit.expected) {
                return None;
            }
        } else if !same(&main[edit.slot], &edit.expected) {
            return None;
        }
    }
    Some(Prepared {
        equipment,
        main,
        offhand,
    })
}

impl Prepared<'_> {
    // All indices, counts, preimages and the offhand mapping are validated.
    // No fallible work after the block entity commits.
    fn commit(mut self, edits: &[Edit]) {
        for edit in edits {
            if edit.slot == PlayerInventory::OFF_HAND_SLOT {
                self.equipment.put(&self.offhand, edit.replacement.clone());
            } else {
                self.main[edit.slot] = edit.replacement.clone();
            }
        }
    }
}

unsafe extern "C" fn compare(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
) -> bool {
    if !(1..=37).contains(&count) || slots.is_null() {
        return false;
    }
    // SAFETY: handles and array are borrowed by the caller for this call.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    // SAFETY: the caller borrows count entries for this call.
    let Some(edits) = parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }) else {
        return false;
    };
    let prepare_player = || prepare(player.inventory(), &edits);
    // SAFETY: a non-null optional participant is borrowed for this call.
    let prepared = if let Some(entity) = unsafe { entity.as_ref() } {
        if entity.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
            || entity.replacement.len > abi::MAX_BLOCK_ENTITY_BYTES
            || entity.expected.ptr.is_null()
            || entity.replacement.ptr.is_null()
        {
            return false;
        }
        // SAFETY: both NBT byte slices are borrowed for this call.
        let (Some(state), Some(expected), Some(replacement)) = (
            BlockStateId::from_runtime_id(entity.state),
            crate::content::read_nbt(unsafe { entity.expected.bytes() }),
            crate::content::read_nbt(unsafe { entity.replacement.bytes() }),
        ) else {
            return false;
        };
        world.compare_content_entity_with(
            &crate::content::block_pos(entity.position),
            state,
            entity.incarnation,
            &expected,
            &replacement,
            prepare_player,
        )
    } else {
        prepare_player()
    };
    let Some(prepared) = prepared else {
        return false;
    };
    prepared.commit(&edits);
    // Both participants are now committed; release inventory locks before client updates.
    for edit in edits {
        if !same(&edit.expected, &edit.replacement) {
            player.sync_hand_slot(edit.slot, edit.replacement);
        }
    }
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;
    use pumpkin_nbt::Nbt;
    use std::sync::{Arc, Mutex};

    fn stack(count: u8) -> ItemStack {
        ItemStack::new(count, &Item::DIAMOND)
    }

    fn saved(stack: &ItemStack) -> Vec<u8> {
        stack
            .to_nbt()
            .map_or_else(Vec::new, |nbt| Nbt::from(nbt).write_canonical().to_vec())
    }

    fn inventory() -> PlayerInventory {
        PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::new(pumpkin_inventory::build_equipment_slots()),
        )
    }

    #[test]
    fn rejects_duplicate_invalid_and_oversize_slots() {
        let expected = saved(&stack(7));
        let oversized = saved(&stack(65));
        let mut edit = abi::PlayerSlotEdit {
            slot: 0,
            expected: Str::new(&expected),
            replacement: Str::EMPTY,
        };
        assert!(parse_edits(&[edit, edit]).is_none());
        edit.slot = 36;
        assert!(parse_edits(&[edit]).is_none());
        edit.slot = 0;
        edit.replacement = Str::new(&oversized);
        assert!(parse_edits(&[edit]).is_none());
        edit.replacement = Str::new(b"not nbt");
        assert!(parse_edits(&[edit]).is_none());
    }

    #[test]
    fn batch_is_read_only_until_all_slots_match_and_locks_are_held() {
        let inv = inventory();
        inv.main_inventory.write().unwrap()[0] = stack(7);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, stack(5));
        let mut edits = [
            Edit {
                slot: 0,
                expected: stack(7),
                replacement: stack(2),
            },
            Edit {
                slot: 40,
                expected: stack(4),
                replacement: ItemStack::EMPTY.clone(),
            },
        ];
        assert!(prepare(&inv, &edits).is_none());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 7);
        assert_eq!(inv.off_hand_item().item_count, 5);
        edits[1].expected = stack(5);
        let busy = inv.main_inventory.write().unwrap();
        assert!(prepare(&inv, &edits).is_none());
        drop(busy);
        let prepared = prepare(&inv, &edits).unwrap();
        assert!(inv.main_inventory.try_read().is_err());
        assert!(inv.entity_equipment.try_lock().is_err());
        prepared.commit(&edits);
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 2);
        assert!(inv.off_hand_item().is_empty());
    }
}
