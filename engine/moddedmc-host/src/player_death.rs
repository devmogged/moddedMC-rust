use std::{ffi::c_void, ptr, sync::Mutex};

use moddedmc_api::abi::{self, PlayerRef, Reg, Str, code};
use pumpkin_core::{
    entity::player::{Player, PlayerInventoryDrop, install_player_death_drop_hook},
    world::World,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

use crate::{lock, native, player_transactions, saved_data};

static CALLBACKS: Mutex<Vec<(&'static str, abi::PlayerDeathCallback)>> = Mutex::new(Vec::new());

pub static PLAYER_DEATH: abi::PlayerDeathV1 = abi::PlayerDeathV1 {
    size: size_of::<abi::PlayerDeathV1>(),
    on_drops,
};

unsafe extern "C" fn on_drops(reg: Reg, callback: abi::PlayerDeathCallback) -> i32 {
    // SAFETY: the handle belongs to the mod's live registration.
    let stage = unsafe { native::staging(reg) };
    if stage.player_death.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.player_death = Some(callback);
    code::OK
}

pub fn register(owner: &'static str, callback: Option<abi::PlayerDeathCallback>) {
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
    callbacks.into_iter().any(|(owner, callback)| {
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
        // SAFETY: the world, player, transaction and saved stacks are live for this call.
        unsafe { callback(&raw const context) };
        transaction.committed
    })
}
