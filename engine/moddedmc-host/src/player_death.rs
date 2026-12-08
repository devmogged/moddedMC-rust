use std::{ffi::c_void, ptr, sync::Mutex};

use moddedmc_api::abi::{self, PlayerRef, Reg, Str, code};
use pumpkin_core::{
    entity::player::{
        Player, PlayerDeathCause, PlayerInventoryDrop, install_player_death_drop_hook,
        install_player_death_with_kept_inventory_hook,
    },
    world::World,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

use crate::{lock, native, player_transactions, saved_data};

#[derive(Clone, Copy)]
pub enum Callback {
    Legacy(abi::PlayerDeathCallback),
    Context(abi::PlayerDeathCauseCallback),
}

static CALLBACKS: Mutex<Vec<(&'static str, Callback)>> = Mutex::new(Vec::new());
static KEPT_INVENTORY_CALLBACKS: Mutex<Vec<abi::PlayerDeathWithKeptInventoryCallback>> =
    Mutex::new(Vec::new());

pub static PLAYER_DEATH: abi::PlayerDeathV1Context = abi::PlayerDeathV1Context {
    base: abi::PlayerDeathV1 {
        size: size_of::<abi::PlayerDeathV1Context>(),
        on_drops,
    },
    on_drops_with_context,
};

pub static PLAYER_DEATH_WITH_KEPT_INVENTORY: abi::PlayerDeathWithKeptInventoryV1 =
    abi::PlayerDeathWithKeptInventoryV1 {
        size: size_of::<abi::PlayerDeathWithKeptInventoryV1>(),
        observe: stage_kept_inventory,
    };

unsafe extern "C" fn stage_kept_inventory(
    reg: Reg,
    callback: abi::PlayerDeathWithKeptInventoryCallback,
) -> i32 {
    // SAFETY: the handle belongs to this mod's live registration.
    let stage = unsafe { native::staging(reg) };
    if stage.player_death_with_kept_inventory.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.player_death_with_kept_inventory = Some(callback);
    code::OK
}

pub fn register_kept_inventory(callback: Option<abi::PlayerDeathWithKeptInventoryCallback>) {
    let Some(callback) = callback else {
        return;
    };
    let mut callbacks = lock(&KEPT_INVENTORY_CALLBACKS);
    if callbacks.is_empty()
        && !install_player_death_with_kept_inventory_hook(dispatch_kept_inventory)
    {
        tracing::error!("moddedmc: player death with kept inventory hook is already installed");
        return;
    }
    callbacks.push(callback);
}

fn damage_type_name(world: &World, cause: PlayerDeathCause) -> String {
    world.server.upgrade().map_or_else(
        || pumpkin_data::data_component_impl::IDSetContent::to_string(&cause.damage_type),
        |server| crate::mob_ai::damage_type_name(&server, &cause.damage_type),
    )
}

fn dispatch_kept_inventory(
    player: &Player,
    world: &World,
    position: Vector3<f64>,
    cause: PlayerDeathCause,
) {
    let callbacks = lock(&KEPT_INVENTORY_CALLBACKS).clone();
    let damage_type = damage_type_name(world, cause);
    let causing_player = cause.causing_player.map(|uuid| *uuid.as_bytes());
    let context = abi::PlayerDeathWithKeptInventoryContext {
        world: ptr::from_ref(world).cast(),
        player: PlayerRef(ptr::from_ref(player).cast()),
        player_uuid: *player.gameprofile.id.as_bytes(),
        position: [position.x, position.y, position.z],
        causing_player_uuid: causing_player.as_ref().map_or(ptr::null(), ptr::from_ref),
        damage_type: Str::from(damage_type.as_str()),
    };
    for callback in callbacks {
        // SAFETY: the context and all borrowed fields are live for the callback.
        unsafe { callback(&raw const context) };
    }
}

unsafe extern "C" fn on_drops(reg: Reg, callback: abi::PlayerDeathCallback) -> i32 {
    // SAFETY: forwarded from the registration entry point.
    unsafe { stage(reg, Callback::Legacy(callback)) }
}

unsafe extern "C" fn on_drops_with_context(
    reg: Reg,
    callback: abi::PlayerDeathCauseCallback,
) -> i32 {
    // SAFETY: forwarded from the registration entry point.
    unsafe { stage(reg, Callback::Context(callback)) }
}

const unsafe fn stage(reg: Reg, callback: Callback) -> i32 {
    // SAFETY: the handle belongs to the mod's live registration.
    let stage = unsafe { native::staging(reg) };
    if stage.player_death.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.player_death = Some(callback);
    code::OK
}

pub fn register(owner: &'static str, callback: Option<Callback>) {
    let Some(callback) = callback else { return };
    let mut callbacks = lock(&CALLBACKS);
    if callbacks.is_empty() && !install_player_death_drop_hook(dispatch) {
        tracing::error!("moddedmc: player death drop hook is already installed");
        return;
    }
    callbacks.push((owner, callback));
}

struct Claim<'a> {
    player: &'a Player,
    world: &'a World,
    drops: &'a [PlayerInventoryDrop],
    owner: &'static str,
    committed: bool,
}

unsafe extern "C" fn claim(transaction: *mut c_void, key: u64, value: Str) -> bool {
    // SAFETY: this opaque handle borrows the current callback's claim.
    let Some(transaction) = (unsafe { transaction.cast::<Claim<'_>>().as_mut() }) else {
        return false;
    };
    if transaction.committed
        || transaction.drops.is_empty()
        || value.len > abi::MAX_SAVED_DATA_BYTES
        || (value.len != 0 && value.ptr.is_null())
    {
        return false;
    }
    let Some((key, expected)) =
        saved_data::death_claim_archive(transaction.world, transaction.owner, key)
    else {
        return false;
    };
    // SAFETY: the bounded record is borrowed for this synchronous call.
    let replacement = unsafe { value.bytes() }.to_vec();
    transaction.committed = player_transactions::commit_death_claim(
        transaction.world,
        transaction.player,
        transaction.drops,
        key,
        expected,
        replacement,
    )
    .is_some();
    transaction.committed
}

fn dispatch(
    player: &Player,
    world: &World,
    position: Vector3<f64>,
    cause: PlayerDeathCause,
    drops: &[PlayerInventoryDrop],
) -> bool {
    let callbacks = lock(&CALLBACKS).clone();
    if callbacks.is_empty() {
        return false;
    }

    let Some(saved): Option<Vec<_>> = drops
        .iter()
        .map(|drop| {
            drop.stack
                .to_nbt()
                .map(|stack| Nbt::from(stack).write_canonical())
        })
        .collect()
    else {
        return false;
    };
    let entries: Vec<_> = drops
        .iter()
        .zip(&saved)
        .map(|(drop, stack)| abi::PlayerDeathStack {
            slot: drop.slot,
            stack: Str::new(stack),
        })
        .collect();
    let damage_type = damage_type_name(world, cause);
    let causing_player = cause.causing_player.map(|uuid| *uuid.as_bytes());
    callbacks.into_iter().any(|(owner, callback)| {
        if drops.is_empty() && matches!(callback, Callback::Legacy(_)) {
            return false;
        }
        let raw_world = ptr::from_ref(world).cast();
        let mut transaction = Claim {
            player,
            world,
            drops,
            owner,
            committed: false,
        };
        let context = abi::PlayerDeathContext {
            world: raw_world,
            player: PlayerRef(ptr::from_ref(player).cast()),
            player_uuid: *player.gameprofile.id.as_bytes(),
            position: [position.x, position.y, position.z],
            drops: entries.as_ptr(),
            count: entries.len(),
            transaction: (&raw mut transaction).cast(),
            claim,
        };
        match callback {
            Callback::Legacy(callback) => {
                // SAFETY: the world, player, transaction and saved stacks are live for this call.
                unsafe { callback(&raw const context) };
            }
            Callback::Context(callback) => {
                let extended = abi::PlayerDeathContextWithCause {
                    base: context,
                    causing_player_uuid: causing_player.as_ref().map_or(ptr::null(), ptr::from_ref),
                    damage_type: Str::from(damage_type.as_str()),
                };
                // SAFETY: the base and added attribution values are borrowed for this call.
                unsafe { callback(&raw const extended) };
            }
        }
        transaction.committed
    })
}
