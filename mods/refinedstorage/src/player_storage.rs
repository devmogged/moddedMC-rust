//! Live, exact-preimage delivery from one digital storage entity to a player.
use crate::{Runtime, stack::Stack};
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    interaction::UseBlock,
    player_transactions::{BlockEntityEdit, SlotEdit},
};

struct Edit {
    slot: u32,
    before: Vec<u8>,
    after: Vec<u8>,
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
    let Some(player) = ctx.player else {
        return false;
    };
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    let Some(before) = player.player_inventory_stack(slot) else {
        return false;
    };
    let Some(current) = Stack::parse(&before) else {
        return false;
    };
    if !ctx.main_hand
        || !current.same_item(item)
        || current.count != item.count
        || amount == 0
        || amount > current.count
    {
        return false;
    }
    let after = if ctx.creative {
        before.clone()
    } else if current.count == amount {
        Vec::new()
    } else {
        let Some(bytes) = current.with_count(current.count - amount) else {
            return false;
        };
        bytes
    };
    if player.player_selected_slot() != Some(slot) {
        return false;
    }
    api.player_transactions.compare(
        ctx.world,
        player,
        &[SlotEdit {
            slot,
            expected: &before,
            replacement: &after,
        }],
        Some(BlockEntityEdit {
            position: site,
            expected: snapshot,
            replacement,
        }),
    )
}

/// Plan delivery into matching stacks first, then empty main-inventory slots.
/// Never publish a partial edit when the full request cannot fit.
fn plan(inventory: &[Option<Vec<u8>>], item: &Stack, limit: u32) -> Option<Vec<Edit>> {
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
            return Some(edits);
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
            return Some(edits);
        }
    }
    None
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
            let slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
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
}
