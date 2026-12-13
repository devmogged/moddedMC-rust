//! Registered ordinary native item use, separate from pre-use rays and block use.
use std::{
    collections::BTreeMap,
    ptr,
    sync::{PoisonError, RwLock},
};

use moddedmc_api::abi::{self, NativeItemUseFn, Reg, Str, code};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    item::registry,
};
use pumpkin_data::{item::Item, item_stack::ItemStack};
use pumpkin_util::Hand;

static CALLBACKS: RwLock<BTreeMap<u16, Vec<NativeItemUseFn>>> = RwLock::new(BTreeMap::new());

pub static TABLE: abi::NativeItemUseV1 = abi::NativeItemUseV1 {
    size: size_of::<abi::NativeItemUseV1>(),
    on_use,
    exchange,
};

unsafe extern "C" fn on_use(reg: Reg, id: Str, callback: NativeItemUseFn) -> i32 {
    // SAFETY: the registration and item identifier are borrowed for this call.
    let Some(name) = (unsafe { id.str() }).strip_prefix("minecraft:") else {
        return code::INVALID_DEFINITION;
    };
    let Some(item) = Item::from_registry_key(name)
        .filter(|item| item.id < Item::VANILLA_COUNT && *item != &Item::AIR)
    else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the registrar is exclusively borrowed during native mod registration.
    let entries = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .native_item_uses;
    if entries.iter().any(|(id, _)| *id == item.id) {
        return code::DUPLICATE_ID;
    }
    entries.push((item.id, callback));
    code::OK
}

pub fn commit(entries: &[(u16, NativeItemUseFn)]) {
    if entries.is_empty() {
        return;
    }
    let mut callbacks = CALLBACKS.write().unwrap_or_else(PoisonError::into_inner);
    if callbacks.is_empty() && !registry::install_vanilla_item_use_hook(dispatch) {
        tracing::error!("moddedmc: ordinary native item use hook is already installed");
        return;
    }
    for &(item, callback) in entries {
        callbacks.entry(item).or_default().push(callback);
    }
}

fn dispatch(player: &Player, hand: Hand, stack: &ItemStack, yaw: f32, pitch: f32) -> bool {
    let Some(callbacks) = CALLBACKS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&stack.item.id)
        .cloned()
    else {
        return false;
    };
    let current = player.inventory().get_stack_in_hand(hand);
    if !crate::player_transactions::same(&current, stack) {
        return false;
    }
    let Some(saved) = current.to_nbt() else {
        return false;
    };
    let bytes = pumpkin_nbt::Nbt::from(saved).write_canonical();
    let world = player.world();
    let entity: &dyn EntityBase = player;
    let context = abi::NativeItemUseContext {
        world: ptr::from_ref(world.as_ref()).cast(),
        player: ptr::from_ref(&entity).cast(),
        stack: Str::new(&bytes),
        yaw,
        pitch,
        main_hand: hand == Hand::Right,
    };
    callbacks.iter().any(|callback| {
        // SAFETY: the world, player and context remain borrowed through the call.
        unsafe { callback(&raw const context) }
    })
}

unsafe extern "C" fn exchange(
    world: abi::WorldRef,
    player: abi::EntityRef,
    main_hand: bool,
    expected: Str,
    output: Str,
    consume_creative: bool,
) -> bool {
    // SAFETY: the callback lends the live world, player and saved stacks.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(world) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !ptr::eq(world, player.world().as_ref())
        || player.is_spectator()
        || !player.living_entity.is_alive()
    {
        return false;
    }
    let hand = if main_hand { Hand::Right } else { Hand::Left };
    // SAFETY: both stack buffers are borrowed from the live synchronous item callback.
    unsafe {
        crate::player_transactions::exchange_ordinary_hand(
            world,
            player,
            hand,
            expected,
            output,
            consume_creative,
        )
    }
}
