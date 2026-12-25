//! Exact held-stack settlement shared by stationary Depots and belt segments.

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    block_output::CellEdit,
    content::EntitySnapshot,
    interaction::UseBlock,
    multi_entity_cas::{self, Participant},
    player_transactions::SlotEdit,
};

use crate::{
    STACKS,
    belt_inventory::{TransportedItemStack, with_count},
    processing_recipes::item_id,
};

const MAIN_SLOTS: usize = 36;
const OFFHAND: usize = 40;

/// Prepare the native inventory return order without editing either live owner.
pub(crate) struct HandPlan {
    selected: usize,
    hand: usize,
    before: Vec<Vec<u8>>,
    after: Vec<Vec<u8>>,
    drops: Vec<Vec<u8>>,
}

fn physical_slots() -> impl Iterator<Item = usize> {
    (0..MAIN_SLOTS).chain(std::iter::once(OFFHAND))
}

fn resized(item: &Value, count: u32) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&with_count(item, i32::try_from(count).ok()?)).ok()
}

// Effective native component matching alone can equate different explicit
// patches. Never merge away a distinct saved representation.
fn same_raw_stack(a: &Value, b: &Value) -> bool {
    with_count(a, 1) == with_count(b, 1)
}

impl HandPlan {
    pub(crate) fn read(ctx: &UseBlock<'_>) -> Option<Self> {
        let player = ctx.player?;
        let selected = usize::try_from(player.player_selected_slot()?)
            .ok()
            .filter(|&slot| slot < 9)?;
        let hand = if ctx.main_hand { selected } else { OFFHAND };
        let mut before = vec![Vec::new(); OFFHAND + 1];
        for slot in physical_slots() {
            before[slot] = player
                .player_inventory_stack(slot as u32)
                .unwrap_or_default();
        }
        // The callback owns the actual staged stack, not a fabricated menu
        // slot. The host compares it to the physical slot again at settlement.
        let held = ctx.stack.read().unwrap_or_default();
        if (ctx.stack.count() == 0) != held.is_empty() {
            return None;
        }
        before[hand] = held;
        let after = before.clone();
        Some(Self {
            selected,
            hand,
            before,
            after,
            drops: Vec::new(),
        })
    }

    pub(crate) fn held_before(&self) -> &[u8] {
        &self.before[self.hand]
    }

    /// The release returns existing contents before transferring the held item.
    /// A compatible return may therefore have increased that exact hand.
    pub(crate) fn take_hand(&mut self) -> Option<Value> {
        let item = fastnbt::from_bytes(&self.after[self.hand]).ok()?;
        self.after[self.hand].clear();
        Some(item)
    }

    pub(crate) fn offer(&mut self, stack: &TransportedItemStack) -> Option<()> {
        let stacks = STACKS.get()?;
        let bytes = stack.bytes()?;
        let source = stacks.info(&bytes)?;
        let id = item_id(&stack.item)?;
        let mut remaining = source.count;
        if remaining == 0 || source.max_count == 0 {
            return None;
        }
        // Native Inventory.add fills compatible selected/offhand/other
        // occupied slots first, then the first empty main slots.
        for slot in [self.selected, OFFHAND]
            .into_iter()
            .chain((0..MAIN_SLOTS).filter(|&slot| slot != self.selected))
        {
            if remaining == 0 {
                break;
            }
            let existing = &self.after[slot];
            if existing.is_empty() {
                continue;
            }
            let item: Value = fastnbt::from_bytes(existing).ok()?;
            if item_id(&item) != Some(id) || !same_raw_stack(&item, &stack.item) {
                continue;
            }
            let info = stacks.info(existing)?;
            if info.max_count <= 1
                || info.count >= info.max_count
                || !stacks.matches_components(existing, &bytes, true, true)?
            {
                continue;
            }
            let amount = remaining.min(info.max_count - info.count);
            self.after[slot] = resized(&item, info.count + amount)?;
            remaining -= amount;
        }
        for slot in self.after.iter_mut().take(MAIN_SLOTS) {
            if remaining == 0 {
                break;
            }
            if slot.is_empty() {
                let amount = remaining.min(source.max_count);
                *slot = resized(&stack.item, amount)?;
                remaining -= amount;
            }
        }
        if remaining != 0 {
            self.drops.push(resized(&stack.item, remaining)?);
        }
        Some(())
    }

    /// Commit the real hand, all changed player slots, and the exact saved
    /// source in one existing journal. A non-controller belt segment is
    /// additionally an unchanged guard in the v2 comparison.
    pub(crate) fn settle(
        &self,
        ctx: &UseBlock<'_>,
        source: Participant<'_>,
        guard: Option<(Pos, &EntitySnapshot)>,
    ) -> Option<()> {
        let player = ctx.player?;
        let slots: Vec<_> = physical_slots()
            .filter(|&slot| slot == self.hand || self.before[slot] != self.after[slot])
            .map(|slot| SlotEdit {
                slot: slot as u32,
                expected: &self.before[slot],
                replacement: &self.after[slot],
            })
            .collect();
        if self.drops.is_empty() {
            let cas = multi_entity_cas::require_player().ok()?;
            let settled = if let Some((position, expected)) = guard {
                cas.compare_player(
                    ctx.world,
                    player,
                    &slots,
                    &[
                        source,
                        Participant {
                            position,
                            expected,
                            replacement: &expected.nbt,
                        },
                    ],
                    None,
                )
            } else {
                cas.compare_player(ctx.world, player, &slots, &[source], None)
            };
            return settled.then_some(());
        }
        // V4 admits changed cells, not unchanged guards. Never discard a
        // source or synthesize a segment edit to force a full-inventory pickup.
        // A non-controller segment with overflow remains on its real owner.
        if guard.is_some() {
            return None;
        }
        let cell = CellEdit {
            position: source.position,
            state: source.expected.state,
            incarnation: source.expected.incarnation,
            expected: Some(&source.expected.nbt),
            replacement_state: source.expected.state,
            replacement: Some(source.replacement),
        };
        let drops: Vec<_> = self.drops.iter().map(Vec::as_slice).collect();
        multi_entity_cas::require_player_cells()
            .ok()?
            .compare(ctx.world, player, &slots, &[cell], &drops)
            .then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_identity_ignores_only_count() {
        let a = fastnbt::nbt!({"id":"minecraft:copper_ingot","count":2i32,
            "components":{"minecraft:custom_data":{"Marker":88i32}}});
        let b = fastnbt::nbt!({"id":"minecraft:copper_ingot","count":3i32,
            "components":{"minecraft:custom_data":{"Marker":88i32}}});
        let different_mark = fastnbt::nbt!({"id":"minecraft:copper_ingot","count":3i32,
            "components":{"minecraft:custom_data":{"Marker":82i32}}});
        let explicit_default = fastnbt::nbt!({"id":"minecraft:copper_ingot","count":3i32,
            "components":{"minecraft:custom_data":{"Marker":88i32},"minecraft:max_stack_size":64i32}});
        let explicit_removal = fastnbt::nbt!({"id":"minecraft:copper_ingot","count":3i32,
            "components":{"minecraft:custom_data":{"Marker":88i32},"!minecraft:enchantment_glint_override":{}}});
        assert!(same_raw_stack(&a, &b));
        assert!(!same_raw_stack(&a, &different_mark));
        assert!(!same_raw_stack(&a, &explicit_default));
        assert!(!same_raw_stack(&a, &explicit_removal));
    }
}
