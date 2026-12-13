//! Journal successive placements from an item stored inside the clicked hand.
use super::{BlockPos, EntityBase, abi, ptr, transaction_item_hands};
use crate::{
    content,
    player_transactions::{self, Edit},
    saved_data,
    stacks::read_exact_stack,
};

pub static TABLE: abi::StoredItemPlacementV1 = abi::StoredItemPlacementV1 {
    size: size_of::<abi::StoredItemPlacementV1>(),
    place,
    insert,
};

unsafe extern "C" fn insert(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    face: u8,
    expected: abi::Str,
    edits: *const abi::StoredItemInsert,
    count: usize,
) -> usize {
    if edits.is_null()
        || !(1..=abi::MAX_STORED_PLACEMENTS).contains(&count)
        || saved_data::external_checkpoint().is_some()
    {
        return 0;
    }
    // SAFETY: the caller lends the player and the bounded slot plan.
    let (Some(player), edits) = (unsafe {
        (
            content::entity(raw).and_then(EntityBase::get_player),
            std::slice::from_raw_parts(edits, count),
        )
    }) else {
        return 0;
    };
    let Some(hands) = transaction_item_hands(player) else {
        return 0;
    };
    let (Some(click), Some(slot), Some(mut before)) = (
        hands.placement_click,
        hands.active_slot(stack),
        read_exact_stack(expected),
    ) else {
        return 0;
    };
    let world = player.world();
    if !ptr::eq(click.world, world.as_ref())
        || !crate::containers::player_may_access_at(&world, player, click.position)
    {
        return 0;
    }
    let pos = abi::Pos {
        x: click.position.0.x,
        y: click.position.0.y,
        z: click.position.0.z,
    };
    for (index, edit) in edits.iter().enumerate() {
        let Some(after) = read_exact_stack(edit.hand_after) else {
            return index;
        };
        if before.is_empty()
            || after.is_empty()
            || after.item_count > after.get_max_stack_size()
            || player_transactions::same(&before, &after)
            || !hands.matches_live(player)
            || !hands.matches(player, slot, &before)
            || !ptr::eq(click.world, player.world().as_ref())
            || !player_transactions::deposit_from_hand(
                &world,
                player,
                hands,
                pos,
                face,
                edit,
                Edit::new(slot, before, after.clone()),
            )
        {
            return index;
        }
        before = after;
    }
    count
}

const fn nearby(origin: BlockPos, position: BlockPos) -> bool {
    let a = origin.0;
    let b = position.0;
    a.x.abs_diff(b.x) <= 8 && a.y.abs_diff(b.y) <= 8 && a.z.abs_diff(b.z) <= 8
}

unsafe extern "C" fn place(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    input: *const abi::StoredItemPlacement,
) -> usize {
    // SAFETY: the player and descriptor are borrowed for this synchronous callback.
    let (Some(player), Some(input)) = (unsafe {
        (
            content::entity(raw).and_then(EntityBase::get_player),
            input.as_ref(),
        )
    }) else {
        return 0;
    };
    if !(1..=abi::MAX_STORED_PLACEMENTS).contains(&input.position_count)
        || !(1..=input.position_count).contains(&input.hand_count)
        || input.positions.is_null()
        || input.hand_after.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return 0;
    }
    let Some(hands) = transaction_item_hands(player) else {
        return 0;
    };
    let (Some(click), Some(slot)) = (hands.placement_click, hands.active_slot(stack)) else {
        return 0;
    };
    let (Some(source), Some(mut expected)) = (
        read_exact_stack(input.source),
        read_exact_stack(input.hand_expected),
    ) else {
        return 0;
    };
    let world = player.world();
    if source.is_empty()
        || source.item_count != 1
        || expected.is_empty()
        || !ptr::eq(click.world, world.as_ref())
        || !hands.matches(player, slot, &expected)
    {
        return 0;
    }
    let Some(player) = world.get_player_by_id(player.entity_id()) else {
        return 0;
    };
    // SAFETY: the caller lends these non-null, bounded arrays for the whole call.
    let (positions, replacements) = unsafe {
        (
            std::slice::from_raw_parts(input.positions, input.position_count),
            std::slice::from_raw_parts(input.hand_after, input.hand_count),
        )
    };
    let mut committed = 0;
    let mut next = replacements.iter().copied().map(read_exact_stack);
    let Some(Some(mut replacement)) = next.next() else {
        return 0;
    };
    for &pos in positions {
        if !ptr::eq(click.world, player.world().as_ref())
            || !hands.matches_live(&player)
            || !hands.matches(&player, slot, &expected)
            || replacement.is_empty()
            || replacement.item_count > replacement.get_max_stack_size()
        {
            break;
        }
        let position = content::block_pos(pos);
        if !nearby(click.position, position)
            || !world.is_in_build_limit(position)
            || !world.is_loaded(&position)
            || !world.is_loaded(&position.offset(click.face.to_offset()))
            || !crate::lock(&world.worldborder).is_within_bounds(
                f64::from(pos.x) + 0.5,
                f64::from(pos.z) + 0.5,
                0.0,
            )
        {
            continue;
        }
        let hit = click.hit(hands.held.hand, position);
        let edit = Edit::new(slot, expected.clone(), replacement.clone());
        if player_transactions::place_from_click(
            &player,
            hands,
            &hit,
            click.face,
            &source,
            vec![edit],
        ) {
            committed += 1;
            expected = replacement;
            let Some(Some(after)) = next.next() else {
                break;
            };
            replacement = after;
        }
    }
    committed
}
