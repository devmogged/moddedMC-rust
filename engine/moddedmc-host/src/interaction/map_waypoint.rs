//! The only payer is the native filled map offered during a real owned block use.
use std::{
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::abi;
use pumpkin_core::{
    entity::EntityBase,
    world::{
        World,
        map::{MapOverlay, MapOverlaySource, install_overlay_source_hook},
    },
};
use pumpkin_data::{
    BlockStateId, data_component_impl::MapIdImpl, item::Item, item_stack::ItemStack,
};

use super::{HAND_USE, HandTarget, TransactionAccess, transaction_hand};
use crate::content::{block_owner, block_pos, entity};

pub static TABLE: abi::HeldMapWaypointV1SourceRefresh = abi::HeldMapWaypointV1SourceRefresh {
    base: abi::HeldMapWaypointV1 {
        size: size_of::<abi::HeldMapWaypointV1SourceRefresh>(),
        toggle,
    },
    register_source,
};

type Source = (usize, abi::MapWaypointSourceFn);

static SOURCES: LazyLock<Mutex<HashMap<String, Source>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

unsafe extern "C" fn register_source(
    registry: abi::Reg,
    sprite: abi::Str,
    callback: abi::MapWaypointSourceFn,
) -> i32 {
    if sprite.len == 0 || sprite.len > 96 {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: registration supplies a live staging handle and temporary sprite bytes.
    let (stage, sprite) = unsafe { (crate::native::staging(registry), sprite.str()) };
    if !sprite.split('/').all(|part| {
        !part.is_empty()
            && part.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            })
    }) {
        return abi::code::INVALID_DEFINITION;
    }
    if stage.map_waypoint_source.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.map_waypoint_source = Some((sprite.to_owned(), callback));
    abi::code::OK
}

pub(crate) fn commit_source(
    owner: &str,
    owner_index: usize,
    source: Option<(String, abi::MapWaypointSourceFn)>,
) {
    let Some((sprite, callback)) = source else {
        return;
    };
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    if !*INSTALLED.get_or_init(|| install_overlay_source_hook(resolve)) {
        tracing::error!("moddedmc: could not install map waypoint source resolution for {owner}");
        return;
    }
    SOURCES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(format!("{owner}:{sprite}"), (owner_index, callback));
}

fn resolve(world: &World, marker: &MapOverlay) -> MapOverlaySource {
    use abi::map_waypoint_source::{MISSING, PRESENT};

    let Some((owner_index, callback)) = SOURCES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&marker.kind)
        .copied()
    else {
        return MapOverlaySource::Unavailable;
    };
    // Do not evict saved markers merely because their actual source chunk is dormant.
    let Some(state) = world.get_block_state_id_if_loaded(&marker.source) else {
        return MapOverlaySource::Unavailable;
    };
    let Some((owner, _)) = marker.kind.split_once(':') else {
        return MapOverlaySource::Missing;
    };
    if block_owner(state.to_block()) != Some(owner) {
        return MapOverlaySource::Missing;
    }

    let mut anchor = abi::Pos::default();
    let mut caption: Option<String> = None;
    let raw = ptr::from_ref(world).cast();
    let cell = marker.source.0;
    let mut result = 0;
    crate::content::with_tick_owner(raw, owner_index, || {
        // SAFETY: the world and both outputs remain live for the owner's read-only lookup.
        result = unsafe {
            callback(
                raw,
                abi::Pos {
                    x: cell.x,
                    y: cell.y,
                    z: cell.z,
                },
                &raw mut anchor,
                abi::Sink {
                    ctx: (&raw mut caption).cast(),
                    put: copy_caption,
                },
            )
        };
    });
    match (result, caption) {
        (MISSING, _) => MapOverlaySource::Missing,
        (PRESENT, Some(caption)) => MapOverlaySource::Present {
            anchor: block_pos(anchor),
            caption,
        },
        _ => MapOverlaySource::Unavailable,
    }
}

unsafe extern "C" fn copy_caption(output: *mut c_void, _: u64, text: abi::Str) {
    if text.len > 256 {
        return;
    }
    // SAFETY: only the resolver lends this live output and the borrowed bytes.
    let (caption, bytes) = unsafe { (&mut *output.cast::<Option<String>>(), text.bytes()) };
    if caption.is_none()
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        *caption = Some(text.to_owned());
    }
}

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
