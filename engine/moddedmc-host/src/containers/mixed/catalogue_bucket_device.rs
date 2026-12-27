//! One actual charged plain-bucket click on a linked owned digital catalogue.
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_data::{item::Item, item_stack::ItemStack};

use super::{
    ContentEntitySettlement, MenuTarget, PlayerEnd, decode_participant, stack_or_empty, world,
};
use crate::{player_transactions, stacks::read_exact_stack};

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueBucketDeviceEdit,
) -> bool {
    // SAFETY: the caller lends the live handles, descriptor and stack bytes until return.
    let (Some(remote), Some(player), Some(request), Some(cursor)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            descriptor.as_ref(),
            stack_or_empty(cursor),
        )
    }) else {
        return false;
    };
    let current = player.world();
    if std::ptr::eq(remote, current.as_ref())
        || super::linked_world_server(remote, &current).is_none()
        || request.local_count != 2
        || request.local_guards.is_null()
        || request.remote_cells.is_null()
        || !(3..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 2).contains(&request.remote_count)
        || request.fluid.ptr.is_null()
        || !(1..=1024).contains(&request.fluid.len)
        || !charged(&request.device)
    {
        return false;
    }
    // SAFETY: both initialized spans and the fluid text are non-null, bounded and lent.
    let (local, cells, fluid) = unsafe {
        (
            std::slice::from_raw_parts(request.local_guards, request.local_count),
            std::slice::from_raw_parts(request.remote_cells, request.remote_count),
            request.fluid.str(),
        )
    };
    let filled = match fluid {
        "minecraft:water" => &Item::WATER_BUCKET,
        "minecraft:lava" => &Item::LAVA_BUCKET,
        _ => return false,
    };
    let (Some(local), Some(remote_cells), Some(end)) = (
        participants(local, 2),
        participants(cells, 2),
        bucket_end(
            request.end,
            request.expected_slot,
            &cursor,
            filled,
            Some(request.device.slot),
            true,
        ),
    ) else {
        return false;
    };
    player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), &cursor)),
        &ItemStack::new(1, filled),
        &end,
        MenuTarget::LinkedDeviceCohort {
            local: &local,
            remote: &remote_cells,
        },
        Some(&request.device),
    )
}

pub(super) fn charged(edit: &abi::PlayerSlotEdit) -> bool {
    let (Some(before), Some(after)) = (
        read_exact_stack(edit.expected),
        read_exact_stack(edit.replacement),
    ) else {
        return false;
    };
    matches!(edit.slot, 0..=8 | 40)
        && !before.is_empty()
        && before.item_count == 1
        && after.item_count == 1
        && before.item == after.item
        && !before.are_items_and_components_equal(&after)
}

pub(super) fn participants(
    entries: &[abi::ContentEntityEdit],
    guards: usize,
) -> Option<Vec<ContentEntitySettlement>> {
    let cells = entries
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()?;
    (cells
        .iter()
        .filter(|cell| cell.expected.entity.as_ref() == Some(&cell.replacement))
        .count()
        == guards
        && !cells.iter().enumerate().any(|(i, cell)| {
            cells[..i]
                .iter()
                .any(|other| other.position == cell.position)
        }))
    .then_some(cells)
}

pub(super) fn bucket_end(
    end: i32,
    expected_slot: Str,
    cursor: &ItemStack,
    filled: &'static Item,
    blocked_slot: Option<u32>,
    allow_cursor_fill: bool,
) -> Option<PlayerEnd> {
    let native = ItemStack::new(1, filled);
    match end {
        abi::CATALOGUE_TO_CURSOR | abi::CATALOGUE_TO_INVENTORY
            if cursor.is_empty() && expected_slot.len == 0 =>
        {
            Some(PlayerEnd::LinkedBucketResult {
                quick: end == abi::CATALOGUE_TO_INVENTORY,
                carried: true,
                cursor_paid: false,
            })
        }
        abi::CATALOGUE_TO_CURSOR | abi::CATALOGUE_TO_INVENTORY
            if allow_cursor_fill
                && blocked_slot.is_some()
                && expected_slot.len == 0
                && player_transactions::same(cursor, &ItemStack::new(1, &Item::BUCKET)) =>
        {
            Some(PlayerEnd::LinkedBucketResult {
                quick: end == abi::CATALOGUE_TO_INVENTORY,
                carried: true,
                cursor_paid: true,
            })
        }
        abi::CATALOGUE_FROM_CURSOR
            if expected_slot.len == 0 && player_transactions::same(cursor, &native) =>
        {
            Some(PlayerEnd::LinkedCarriedDeposit { slot: None, filled })
        }
        s @ 0..=35
            if cursor.is_empty()
                && blocked_slot.is_none_or(|blocked| i64::from(blocked) != i64::from(s)) =>
        {
            let source = read_exact_stack(expected_slot)?;
            player_transactions::same(&source, &native).then_some(PlayerEnd::LinkedCarriedDeposit {
                slot: Some(s as usize),
                filled,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod cursor_bucket_tests {
    use super::{Item, ItemStack, PlayerEnd, Str, abi, bucket_end};
    use pumpkin_data::data_component_impl::CustomDataImpl;
    use pumpkin_nbt::compound::NbtCompound;

    #[test]
    fn only_direct_charged_plain_singleton_cursor_admits_both_result_gestures() {
        let plain = ItemStack::new(1, &Item::BUCKET);
        let mut marked = plain.clone();
        let mut custom = NbtCompound::new();
        custom.put_int("CursorBucketMark", 71);
        marked.set_data_component(CustomDataImpl::new(custom));
        for (end, quick) in [
            (abi::CATALOGUE_TO_CURSOR, false),
            (abi::CATALOGUE_TO_INVENTORY, true),
        ] {
            let plan = |cursor: &ItemStack, allow| {
                bucket_end(end, Str::EMPTY, cursor, &Item::WATER_BUCKET, Some(1), allow)
            };
            assert!(matches!(
                plan(&plain, true),
                Some(PlayerEnd::LinkedBucketResult {
                    quick: actual,
                    carried: true,
                    cursor_paid: true,
                }) if actual == quick
            ));
            assert!(bucket_end(end, Str::EMPTY, &plain, &Item::WATER_BUCKET, None, true).is_none());
            assert!(bucket_end(end, Str::from("other payer"), &plain, &Item::WATER_BUCKET, Some(1), true).is_none());
            assert!(plan(&plain, false).is_none());
            assert!(plan(&marked, true).is_none());
            assert!(plan(&ItemStack::new(2, &Item::BUCKET), true).is_none());
            assert!(plan(&ItemStack::new(1, &Item::LAVA_BUCKET), true).is_none());
            assert!(matches!(
                plan(ItemStack::EMPTY, true),
                Some(PlayerEnd::LinkedBucketResult {
                    cursor_paid: false,
                    carried: true,
                    ..
                })
            ));
        }
    }
}
