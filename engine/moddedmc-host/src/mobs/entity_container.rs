//! Durable transfer from a native entity inventory into mod mob state.
use super::{StateDebit, journal_state, registered_kind};
use crate::{
    content::entity,
    menu_checkpoint::transfer::{
        Edit, ReplayError, Storage, Target, Transfer,
        entity::{self as records, LiveEntityStorage},
    },
    saved_data::{self, TransferOutcome},
};
use moddedmc_api::abi::{self, EntityRef, Sink, Str};
use pumpkin_core::entity::{
    EntityBase,
    passive::{abstract_horse::AbstractHorse, donkey::DonkeyEntity, mule::MuleEntity},
};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::Inventory;
use pumpkin_nbt::{Nbt, tag::NbtTag};
use std::sync::Arc;
use uuid::Uuid;

pub static ENTITY_CONTAINER_MOB_EXTRACT: abi::EntityContainerMobExtractV1 =
    abi::EntityContainerMobExtractV1 {
        size: size_of::<abi::EntityContainerMobExtractV1>(),
        slots,
        stack,
        extract,
    };

fn inventory(base: &dyn EntityBase) -> Option<Arc<dyn Inventory>> {
    if base.get_entity().is_removed() {
        return None;
    }
    if let Some(horse) = base.cast_any().downcast_ref::<DonkeyEntity>() {
        return horse
            .has_chest()
            .then(|| horse.inventory() as Arc<dyn Inventory>);
    }
    if let Some(horse) = base.cast_any().downcast_ref::<MuleEntity>() {
        return horse
            .has_chest()
            .then(|| horse.inventory() as Arc<dyn Inventory>);
    }
    base.checkpoint_container_inventory()
}

unsafe extern "C" fn slots(raw: EntityRef) -> u32 {
    // SAFETY: the source entity is borrowed for the call.
    unsafe { entity(raw) }
        .and_then(inventory)
        .and_then(|inventory| u32::try_from(inventory.size()).ok())
        .unwrap_or(0)
}

unsafe extern "C" fn stack(raw: EntityRef, slot: u32, out: Sink) -> bool {
    // SAFETY: the source entity is borrowed for the call.
    let Some(inventory) = (unsafe { entity(raw) }).and_then(inventory) else {
        return false;
    };
    if slot as usize >= inventory.size() {
        return false;
    }
    let Some(tag) = inventory.get_stack(slot as usize).to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(tag).write_canonical();
    // SAFETY: the synchronous sink borrows the encoded stack.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn extract(
    mob: EntityRef,
    source: EntityRef,
    slot: u32,
    stack: Str,
    amount: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: both entity handles are borrowed for the call.
    let (Some(mob), Some(source)) = (
        (unsafe { entity(mob) }).filter(|base| registered_kind(*base).is_some()),
        unsafe { entity(source) },
    ) else {
        return false;
    };
    if stack.ptr.is_null()
        || stack.len == 0
        || expected.len > crate::MAX_STATE_BYTES
        || replacement.len > crate::MAX_STATE_BYTES
        || replacement.ptr.is_null()
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    let (Some(stack), Ok(amount)) = (crate::stacks::read_stack(stack), u8::try_from(amount)) else {
        return false;
    };
    if amount == 0 || amount > stack.item_count {
        return false;
    }
    let expected = if expected.len == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies a readable bounded state image.
        unsafe { expected.bytes() }
    };
    // SAFETY: the caller supplies a readable bounded state image.
    let replacement = unsafe { replacement.bytes() };
    expected != replacement
        && journal_state(
            mob.get_entity(),
            expected,
            replacement,
            StateDebit::Entity {
                source,
                slot,
                stack,
                amount,
            },
        )
        .is_some()
}

fn inventory_image(stacks: &[ItemStack]) -> Vec<NbtTag> {
    stacks
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let mut tag = stack.to_nbt()?;
            tag.put_byte("Slot", slot as i8);
            Some(NbtTag::Compound(tag))
        })
        .collect()
}

fn debit_slot(
    before: &[ItemStack],
    after: &mut [ItemStack],
    saved: &[NbtTag],
    slot: u32,
    expected: &ItemStack,
    amount: u8,
) -> bool {
    if saved != inventory_image(before) {
        return false;
    }
    let Some(stack) = after.get_mut(slot as usize) else {
        return false;
    };
    if stack.to_nbt() != expected.to_nbt() || amount == 0 || amount > stack.item_count {
        return false;
    }
    stack.decrement(amount);
    true
}

struct PairStorage<'a, 'w, 'g> {
    mob: &'a mut LiveEntityStorage<'w, 'g>,
    source: LiveEntityStorage<'w, 'g>,
}

impl Storage for PairStorage<'_, '_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if *target == Target::Entity(self.source.id) {
            self.source.read(target)
        } else {
            self.mob.read(target)
        }
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target == Target::Entity(self.source.id) {
            self.source.apply(edit)
        } else {
            self.mob.apply(edit)
        }
    }
}

/// Both entity lifecycle/mutation fences are already held by `journal_state`.
pub(super) fn commit(
    mob: &mut LiveEntityStorage<'_, '_>,
    edit: &Edit,
    source: &dyn EntityBase,
    slot: u32,
    expected: &ItemStack,
    amount: u8,
) -> bool {
    let entity = source.get_entity();
    let id = entity.entity_uuid;
    let pos = entity.chunk_pos.load();
    let Some(record) = mob.world.checkpointed_entity_record(mob.gate, pos, id) else {
        return false;
    };
    if record.get_string("LootTable").is_some()
        || record
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return false;
    }
    let Some(inventory) = inventory(source) else {
        return false;
    };
    let Some(before_record) = records::encode(&mob.dimension, id, &record) else {
        return false;
    };
    let mut pair = PairStorage {
        source: LiveEntityStorage {
            server: mob.server,
            world: mob.world,
            gate: mob.gate,
            pos,
            id,
            dimension: mob.dimension.clone(),
        },
        mob,
    };
    let changed = inventory.try_update_inventory(&mut |before, after| {
        if !record
            .get_list("Items")
            .is_some_and(|saved| debit_slot(before, after, saved, slot, expected, amount))
        {
            return false;
        }
        let mut next = record.clone();
        next.put("Items", NbtTag::List(inventory_image(after)));
        let Some(after_record) = records::encode(&pair.mob.dimension, id, &next) else {
            return false;
        };
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                Edit {
                    target: Target::Entity(id),
                    before: Some(before_record.clone()),
                    after: Some(after_record),
                },
                edit.clone(),
            ],
        };
        match saved_data::commit_transfer(
            &saved_data::world_save_path(pair.mob.world),
            &transfer,
            &mut pair,
        ) {
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("mobile inventory transfer requires recovery")
            }
            TransferOutcome::Applied => true,
        }
    });
    if changed {
        inventory.mark_dirty();
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn mobile_inventory_debit_requires_exact_checkpoint_and_slot() {
        let before = [
            ItemStack::new(5, &Item::EMERALD),
            ItemStack::new(3, &Item::BREAD),
        ];
        let mut after = before.clone();
        let saved = inventory_image(&before);
        assert!(!debit_slot(&before, &mut after, &saved, 0, &before[1], 1));
        assert!(!debit_slot(
            &before,
            &mut after,
            &saved[..1],
            0,
            &before[0],
            1
        ));
        assert!(debit_slot(&before, &mut after, &saved, 0, &before[0], 2));
        assert_eq!(after[0].item_count, 3);
        assert_eq!(after[1].to_nbt(), before[1].to_nbt());
        assert_eq!(before[0].item_count, 5);
    }
}
