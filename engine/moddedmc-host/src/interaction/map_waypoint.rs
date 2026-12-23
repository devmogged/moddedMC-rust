//! The only payer is the native filled map offered during a real owned block use.
use std::{ptr, sync::PoisonError};

use moddedmc_api::abi;
use pumpkin_core::{entity::EntityBase, world::map::MapOverlay};
use pumpkin_data::{
    BlockStateId, data_component_impl::MapIdImpl, item::Item, item_stack::ItemStack,
};

use super::{HAND_USE, HandTarget, TransactionAccess, transaction_hand};
use crate::content::{block_owner, block_pos, entity};

pub static TABLE: abi::HeldMapWaypointV1 = abi::HeldMapWaypointV1 {
    size: size_of::<abi::HeldMapWaypointV1>(),
    toggle,
};

unsafe extern "C" fn toggle(
    raw_player: abi::EntityRef,
    stack: abi::StackRef,
    anchor: abi::Pos,
    sprite: abi::Str,
    caption: abi::Str,
) -> bool {
    // SAFETY: the active callback lends its own player and the two bounded text views.
    let (Some(player), sprite, caption) = (unsafe {
        (
            entity(raw_player).and_then(EntityBase::get_player),
            sprite.str(),
            caption.str(),
        )
    }) else {
        return false;
    };
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return false;
    };
    let Some(used) = HAND_USE.get() else {
        return false;
    };
    let (Some(original), HandTarget::Block(source, state)) = (used.original, hand.target) else {
        return false;
    };
    let Some(state) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    let world = player.world();
    if hand.committed()
        || !ptr::eq(used.player, player)
        || !ptr::eq(hand.stack, stack.cast::<ItemStack>())
        || !ptr::eq(hand.world, world.as_ref())
        || !player.living_entity.is_alive()
        || !player.can_interact_with_block_at(&source, 0.0)
        || world.get_block_state_id_if_loaded(&source) != Some(state)
        || sprite.is_empty()
        || sprite.len() > 96
        || sprite.contains(':')
        || caption.len() > 256
    {
        return false;
    }
    let Some(owner) = block_owner(state.to_block()) else {
        return false;
    };
    // SAFETY: the original is owned by the active guarded callback. No reference escapes.
    let offered = unsafe { (&*original).clone() };
    if offered.item.id != Item::FILLED_MAP.id || !hand.matches(player, hand.slot, &offered) {
        return false;
    }
    let Some(map_id) = offered.get_data_component::<MapIdImpl>().map(|id| id.id) else {
        return false;
    };
    let Some(server) = crate::native::SERVER.get() else {
        return false;
    };
    if server.stop_token.is_cancelled() {
        return false;
    }
    let Some(map) = server.map_manager.get_map(map_id) else {
        return false;
    };
    let marker = MapOverlay {
        kind: format!("{owner}:{sprite}"),
        source,
        anchor: block_pos(anchor),
        caption: caption.to_owned(),
    };
    let applied = map
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .toggle_overlay(marker);
    if applied {
        // Settle this gesture once, keeping precisely the original held map.
        hand.mirror(hand.slot, &offered);
    }
    applied
}
