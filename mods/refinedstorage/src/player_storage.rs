//! Live, exact-preimage transfers between digital storage and a player.
use crate::{Runtime, stack::Stack};
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::UseBlock,
    player_transactions::{BlockEntityEdit, SlotEdit},
};

pub(crate) struct Edit {
    pub(crate) slot: u32,
    pub(crate) before: Vec<u8>,
    pub(crate) after: Vec<u8>,
}

/// Debit the exact selected stack together with its destination entity.
/// Block-use receives a detached stack copy; leave it unchanged so the
/// vanilla use handler does not write that copy back over the host CAS.
pub(crate) fn debit_held(
    api: Runtime,
    ctx: &UseBlock<'_>,
    item: &Stack,
    amount: u32,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
) -> bool {
    HeldDebit::new(ctx, item)
        .is_some_and(|mut held| held.commit(api, site, snapshot, replacement, amount))
}

/// A sequence of independently atomic transfers from the same physical slot.
/// After each successful transaction, the exact replacement becomes the next
/// preimage. A selection change or rejected CAS stops the remaining transfers.
pub(crate) struct HeldDebit<'a> {
    player: Entity<'a>,
    world: World<'a>,
    slot: u32,
    before: Vec<u8>,
    item: Stack,
    remaining: u32,
    creative: bool,
    require_selected: bool,
    charge: Option<crate::wireless_energy::Charge>,
}

impl<'a> HeldDebit<'a> {
    pub(crate) fn new(ctx: &UseBlock<'a>, item: &Stack) -> Option<Self> {
        let player = ctx.player?;
        let slot = player.player_selected_slot().filter(|slot| *slot < 9)?;
        let before = player.player_inventory_stack(slot)?;
        let current = Stack::parse(&before)?;
        if !ctx.main_hand || !current.same_item(item) || current.count != item.count {
            return None;
        }
        Some(Self {
            player,
            world: ctx.world,
            slot,
            before,
            item: current,
            remaining: item.count,
            creative: ctx.creative,
            require_selected: true,
            charge: None,
        })
    }

    /// Some released devices consume the exact hand remainder even in
    /// creative mode, rather than using the Grid's infinite-material policy.
    pub(crate) fn new_consuming(ctx: &UseBlock<'a>, item: &Stack) -> Option<Self> {
        let mut debit = Self::new(ctx, item)?;
        debit.creative = false;
        Some(debit)
    }

    /// A menu deposit owns the displayed physical slot, independent of the
    /// player's current hotbar selection. Never debit the opening remote itself.
    pub(crate) fn from_slot(
        player: Entity<'a>,
        world: World<'a>,
        slot: u32,
        shown: &Stack,
        charge: crate::wireless_energy::Charge,
    ) -> Option<Self> {
        if slot >= 36 || slot == charge.slot {
            return None;
        }
        let mut debit = Self::from_inventory_slot(player, world, slot, shown)?;
        debit.charge = Some(charge);
        Some(debit)
    }

    /// A Storage Monitor repeat insertion owns each exact inventory slot.
    pub(crate) fn from_inventory_slot(
        player: Entity<'a>,
        world: World<'a>,
        slot: u32,
        shown: &Stack,
    ) -> Option<Self> {
        if slot >= 41 {
            return None;
        }
        let before = player.player_inventory_stack(slot)?;
        let current = Stack::parse(&before)?;
        if !current.same_item(shown) || current.count != shown.count {
            return None;
        }
        Some(Self {
            player,
            world,
            slot,
            before,
            remaining: current.count,
            item: current,
            creative: false,
            require_selected: false,
            charge: None,
        })
    }

    pub(crate) fn remaining(&self) -> u32 {
        self.remaining
    }

    pub(crate) fn commit(
        &mut self,
        api: Runtime,
        site: Pos,
        snapshot: &EntitySnapshot,
        replacement: &[u8],
        amount: u32,
    ) -> bool {
        if amount == 0
            || amount > self.remaining
            || (self.require_selected && self.player.player_selected_slot() != Some(self.slot))
        {
            return false;
        }
        let left = self.remaining - amount;
        let after = if self.creative {
            self.before.clone()
        } else if left == 0 {
            Vec::new()
        } else {
            let Some(bytes) = self.item.with_count(left) else {
                return false;
            };
            bytes
        };
        let mut slots = vec![SlotEdit {
            slot: self.slot,
            expected: &self.before,
            replacement: &after,
        }];
        if let Some(charge) = &self.charge {
            slots.push(SlotEdit {
                slot: charge.slot,
                expected: &charge.before,
                replacement: &charge.after,
            });
        }
        let entity = Some(BlockEntityEdit {
            position: site,
            expected: snapshot,
            replacement,
        });
        let committed = if self.slot >= 36 {
            api.player_transactions
                .compare_equipped(self.world, self.player, &slots, entity)
        } else {
            api.player_transactions
                .compare(self.world, self.player, &slots, entity)
        };
        if !committed {
            return false;
        }
        self.before = after;
        self.remaining = left;
        // The operation pays once, even when it crosses several storage targets.
        // Subsequent commits still guard the original remote's new preimage.
        if let Some(charge) = &mut self.charge {
            charge.before.clone_from(&charge.after);
        }
        true
    }
}

/// Plan delivery into matching stacks first, then empty main-inventory slots.
/// Never publish a partial edit when the full request cannot fit.
fn plan(inventory: &[Option<Vec<u8>>], item: &Stack, limit: u32) -> Option<Vec<Edit>> {
    let (edits, moved) = plan_up_to(inventory, item, limit)?;
    (moved == item.count).then_some(edits)
}

/// Like player inventory insertion, first fill matching stacks, then empty
/// slots, retaining any remainder in the original participant.
pub(crate) fn plan_up_to(
    inventory: &[Option<Vec<u8>>],
    item: &Stack,
    limit: u32,
) -> Option<(Vec<Edit>, u32)> {
    if limit == 0 {
        return None;
    }
    let mut left = item.count;
    let mut edits = Vec::new();
    for (slot, before) in inventory.iter().enumerate() {
        let Some(before) = before else { continue };
        let Some(current) = Stack::parse(before) else {
            continue;
        };
        if !current.same_item(item) {
            continue;
        }
        let moved = left.min(limit.saturating_sub(current.count));
        if moved == 0 {
            continue;
        }
        edits.push(Edit {
            slot: slot as u32,
            before: before.clone(),
            after: current.with_count(current.count + moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some((edits, item.count));
        }
    }
    for (slot, before) in inventory.iter().enumerate() {
        if before.is_some() {
            continue;
        }
        let moved = left.min(limit);
        edits.push(Edit {
            slot: slot as u32,
            before: Vec::new(),
            after: item.with_count(moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some((edits, item.count));
        }
    }
    (left < item.count).then_some((edits, item.count - left))
}

/// Atomically publish a partial delivery with a matching entity edit.
/// The replacement is computed only for the actually available inventory
/// capacity; a failed preimage comparison leaves both participants alone.
pub(crate) fn receive_up_to(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    item: &Stack,
    replacement: impl FnOnce(u32) -> Option<Vec<u8>>,
) -> u32 {
    let Some(limit) = item
        .with_count(1)
        .and_then(|one| api.stacks.info(&one))
        .map(|info| info.max_count)
    else {
        return 0;
    };
    player
        .with_entity_context(|_, entity| {
            let inventory: Vec<_> = (0..36)
                .map(|slot| entity.player_inventory_stack(slot))
                .collect();
            let Some((edits, moved)) = plan_up_to(&inventory, item, limit) else {
                return 0;
            };
            let Some(replacement) = replacement(moved) else {
                return 0;
            };
            let slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
            if api.player_transactions.compare(
                world,
                entity,
                &slots,
                Some(BlockEntityEdit {
                    position: site,
                    expected: snapshot,
                    replacement: &replacement,
                }),
            ) {
                moved
            } else {
                0
            }
        })
        .unwrap_or(0)
}

pub(crate) fn receive(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
    bytes: &[u8],
) -> bool {
    receive_charged(api, player, world, site, snapshot, replacement, bytes, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn receive_charged(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    snapshot: &EntitySnapshot,
    replacement: &[u8],
    bytes: &[u8],
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    let Some(item) = Stack::parse(bytes) else {
        return false;
    };
    let Some(limit) = item
        .with_count(1)
        .and_then(|one| api.stacks.info(&one))
        .map(|info| info.max_count)
    else {
        return false;
    };
    player
        .with_entity_context(|_, entity| {
            let inventory: Vec<_> = (0..36)
                .map(|slot| entity.player_inventory_stack(slot))
                .collect();
            let Some(edits) = plan(&inventory, &item, limit) else {
                return false;
            };
            let mut slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
            if let Some(charge) = charge {
                if slots.iter().any(|edit| edit.slot == charge.slot) {
                    return false;
                }
                slots.push(SlotEdit {
                    slot: charge.slot,
                    expected: &charge.before,
                    replacement: &charge.after,
                });
            }
            api.player_transactions.compare(
                world,
                entity,
                &slots,
                Some(BlockEntityEdit {
                    position: site,
                    expected: snapshot,
                    replacement,
                }),
            )
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diamonds(count: u32) -> Stack {
        Stack::parse(
            &Stack::of("minecraft:diamond")
                .unwrap()
                .with_count(count)
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn fills_matching_stacks_before_empty_slots_and_preserves_preimages() {
        let before = diamonds(60).raw;
        let inventory = vec![
            None,
            Some(before.clone()),
            Some(Stack::of("minecraft:stone").unwrap().raw),
        ];
        let edits = plan(&inventory, &diamonds(10), 64).unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].slot, 1);
        assert_eq!(edits[0].before, before);
        assert_eq!(Stack::parse(&edits[0].after).unwrap().count, 64);
        assert_eq!(edits[1].slot, 0);
        assert!(edits[1].before.is_empty());
        assert_eq!(Stack::parse(&edits[1].after).unwrap().count, 6);
    }

    #[test]
    fn full_inventory_refuses_without_partial_delivery() {
        let inventory = vec![Some(diamonds(60).raw), Some(diamonds(64).raw)];
        assert!(plan(&inventory, &diamonds(5), 64).is_none());
        assert_eq!(plan(&inventory, &diamonds(4), 64).unwrap().len(), 1);
        assert!(plan(&[None], &diamonds(2), 1).is_none());
    }

    #[test]
    fn partial_delivery_keeps_unaccepted_items_at_source() {
        let inventory = vec![Some(diamonds(60).raw), Some(diamonds(64).raw)];
        let (edits, moved) = plan_up_to(&inventory, &diamonds(7), 64).unwrap();
        assert_eq!(moved, 4);
        assert_eq!(edits.len(), 1);
        assert_eq!(Stack::parse(&edits[0].after).unwrap().count, 64);
        assert!(plan_up_to(&[Some(diamonds(64).raw)], &diamonds(1), 64).is_none());
    }
}
