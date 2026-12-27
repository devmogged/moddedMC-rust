//! Guard the actual pickup actor's private Ender inventory while one whole
//! ground stack is credited to an ordinary native slot in that same world.
//! The selected hand is guarded too; no player inventory is edited here.

use super::{End, NativeDelta, commit_item_edits, shared_server};
use crate::{
    containers::ground_insert::with_ground,
    content::{entity, world},
    player_transactions::pickup_actor_matches,
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::{EntityBase, player::Player};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::player::player_inventory::{PlayerInventory, SelectionGuard};
use pumpkin_nbt::Nbt;
use std::sync::RwLockReadGuard;

struct HeldEnder<'a> {
    _selection: SelectionGuard<'a>,
    main: RwLockReadGuard<'a, [ItemStack; PlayerInventory::MAIN_SIZE]>,
    ender: RwLockReadGuard<'a, [ItemStack; abi::PICKUP_ENDER_SLOTS]>,
    selected: usize,
}

impl<'a> HeldEnder<'a> {
    fn lock(player: &'a Player) -> Option<Self> {
        if player.get_entity().is_removed() {
            return None;
        }
        let inventory = player.inventory();
        let selection = inventory.try_selection_gate()?;
        let selected = usize::from(inventory.get_selected_slot());
        if selected >= 9 {
            return None;
        }
        // All three actor locks are nonblocking. During a paid credit the
        // native ground checkpoint is already held; never wait on a player.
        let main = inventory.main_inventory.try_read().ok()?;
        let ender = player.ender_chest_inventory().items.try_read().ok()?;
        Some(Self {
            _selection: selection,
            main,
            ender,
            selected,
        })
    }

    fn snapshot(&self) -> Option<Vec<Vec<u8>>> {
        let mut fields = self.ender.iter().map(image).collect::<Option<Vec<_>>>()?;
        fields.push(vec![self.selected as u8]);
        fields.push(image(&self.main[self.selected])?);
        Some(fields)
    }

    fn matches(&self, witness: &abi::PickupEnderWitness) -> bool {
        images_match(
            self.selected,
            &self.main[self.selected],
            &self.ender,
            witness,
        )
    }
}

fn image(stack: &ItemStack) -> Option<Vec<u8>> {
    if stack.is_empty() {
        return Some(Vec::new());
    }
    let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
    (bytes.len() <= abi::MAX_STACK_BYTES).then(|| bytes.to_vec())
}

fn exact(stack: &ItemStack, expected: Str) -> bool {
    if expected.len > abi::MAX_STACK_BYTES || (expected.len != 0 && expected.ptr.is_null()) {
        return false;
    }
    // SAFETY: the exact, bounded witness bytes are borrowed for this call.
    image(stack).is_some_and(|before| before.as_slice() == unsafe { expected.bytes() })
}

fn images_match(
    selected: usize,
    main: &ItemStack,
    ender: &[ItemStack; abi::PICKUP_ENDER_SLOTS],
    witness: &abi::PickupEnderWitness,
) -> bool {
    selected < 9
        && usize::from(witness.selected) == selected
        && exact(main, witness.selected_stack)
        && ender
            .iter()
            .zip(&witness.ender)
            .all(|(stack, before)| exact(stack, *before))
}

pub(super) unsafe extern "C" fn snapshot(
    raw: WorldRef,
    item: EntityRef,
    actor: EntityRef,
    out: abi::Sink,
) -> bool {
    if !pickup_actor_matches(raw, item, actor) {
        return false;
    }
    // SAFETY: these are the same player and world lent by the active pickup.
    let (Some(world), Some(player)) = (unsafe {
        (
            world(raw),
            entity(actor).and_then(EntityBase::get_player),
        )
    }) else {
        return false;
    };
    let Some(world_gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let Some(actor_checkpoint) = player.try_pickup_actor_checkpoint(world) else {
        return false;
    };
    let Some(held) = HeldEnder::lock(player) else {
        return false;
    };
    let Some(fields) = held.snapshot() else {
        return false;
    };
    if !actor_checkpoint.current() {
        return false;
    }
    // A caller's sink never runs under actor, inventory or world guards.
    drop(held);
    drop(actor_checkpoint);
    drop(world_gate);
    for (index, field) in fields.iter().enumerate() {
        // SAFETY: the borrowed field survives this synchronous sink call.
        unsafe { (out.put)(out.ctx, index as u64, Str::new(field)) };
    }
    true
}

pub(super) unsafe extern "C" fn collect(
    raw: WorldRef,
    item: EntityRef,
    actor: EntityRef,
    expected: Str,
    amount: u32,
    credit: *const abi::LinkedItemSlot,
    witness: *const abi::PickupEnderWitness,
) -> bool {
    if !pickup_actor_matches(raw, item, actor) || amount == 0 {
        return false;
    }
    // SAFETY: the active pickup lends the actor and world, and the caller
    // lends both fixed descriptors for the complete synchronous call.
    let (Some(source), Some(player), Some(credit), Some(witness)) = (unsafe {
        (
            world(raw),
            entity(actor).and_then(EntityBase::get_player),
            credit.as_ref(),
            witness.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(offered) = read_exact_stack(expected) else {
        return false;
    };
    if offered.is_empty() || u32::from(offered.item_count) != amount {
        return false;
    }
    let Some(server) = shared_server(source, source) else {
        return false;
    };
    let Some(port @ End::Native(..)) = End::decode(source, Some(credit), None) else {
        return false;
    };
    let notify = port.inventory();
    let result = with_ground(
        raw,
        item,
        expected,
        amount,
        |mut storage, debit, offered| {
            if !std::ptr::eq(storage.world, source) {
                return None;
            }
            // with_ground already holds the exact world/ground checkpoint.
            // Nonblocking actor lifecycle gates pin membership, not just the
            // world pointer, before the selected and Ender image is locked.
            let actor_checkpoint = player.try_pickup_actor_checkpoint(source)?;
            let held = HeldEnder::lock(player)?;
            if !held.matches(witness) {
                return None;
            }
            let _ticks = if port.ticks() {
                Some(source.try_block_entity_tick_checkpoint()?)
            } else {
                None
            };
            let gate = storage.gate;
            let settled = port.settle(
                source,
                &server,
                gate,
                NativeDelta::Insert(offered),
                &mut storage,
                |credit, storage| {
                    actor_checkpoint.current()
                        && commit_item_edits(source, vec![debit, credit], storage)
                },
            );
            // The actual actor lifecycle, selected hand and every Ender slot
            // stay pinned through the existing ground/native journal decision.
            drop(held);
            drop(actor_checkpoint);
            settled.then_some(())
        },
    );
    if result.is_some()
        && let Some(inventory) = notify
    {
        inventory.mark_dirty();
    }
    result.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn exact_ender_witness_rejects_an_earlier_slot_or_selected_hand_change() -> Result<(), &'static str> {
        let selected = ItemStack::new(1, &Item::STICK);
        let mut ender = std::array::from_fn(|_| ItemStack::EMPTY.clone());
        ender[2] = ItemStack::new(1, &Item::COMPASS);
        let selected_raw = image(&selected).ok_or("selected stack image")?;
        let saved: [Vec<u8>; abi::PICKUP_ENDER_SLOTS] = ender
            .iter()
            .map(image)
            .collect::<Option<Vec<_>>>()
            .ok_or("complete Ender image")?
            .try_into()
            .map_err(|_| "exact Ender slot count")?;
        let witness = abi::PickupEnderWitness {
            selected: 4,
            selected_stack: Str::new(&selected_raw),
            ender: std::array::from_fn(|i| Str::new(&saved[i])),
        };
        assert!(images_match(4, &selected, &ender, &witness));
        assert!(!images_match(3, &selected, &ender, &witness));
        assert!(!images_match(4, &ItemStack::new(2, &Item::STICK), &ender, &witness));
        ender[0] = ItemStack::new(1, &Item::COMPASS);
        assert!(!images_match(4, &selected, &ender, &witness));
        Ok(())
    }
}
