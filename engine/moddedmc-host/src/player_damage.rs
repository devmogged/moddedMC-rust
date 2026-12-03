use std::{ptr, sync::Mutex};

use moddedmc_api::abi::{self, PlayerRef, Reg, Sink, Str, code};
use pumpkin_core::entity::player::{Player, install_player_pre_damage_hook};
use pumpkin_data::damage::DamageType;

use crate::{lock, mob_ai::damage_type_name, native};

static CALLBACKS: Mutex<Vec<abi::PlayerPreDamageFn>> = Mutex::new(Vec::new());

pub static PLAYER_DAMAGE: abi::PlayerDamageV1 = abi::PlayerDamageV1 {
    size: size_of::<abi::PlayerDamageV1>(),
    on_pre_damage,
    last_damage_type,
};

unsafe extern "C" fn on_pre_damage(reg: Reg, callback: abi::PlayerPreDamageFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { native::staging(reg) }.player_damage;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register(callback: Option<abi::PlayerPreDamageFn>) {
    let Some(callback) = callback else { return };
    let mut callbacks = lock(&CALLBACKS);
    if callbacks.is_empty() && !install_player_pre_damage_hook(dispatch) {
        tracing::error!("moddedmc: player pre-damage hook is already installed");
        return;
    }
    callbacks.push(callback);
}

fn dispatch(player: &Player, damage: &DamageType) -> bool {
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let name = damage_type_name(&server, damage);
    let callbacks = lock(&CALLBACKS).clone();
    callbacks.into_iter().any(|callback| {
        // SAFETY: the world, player and registry key live through this synchronous callback.
        unsafe {
            callback(
                std::sync::Arc::as_ptr(&world).cast(),
                PlayerRef(ptr::from_ref(player).cast()),
                Str::from(name.as_str()),
            )
        }
    })
}

unsafe extern "C" fn last_damage_type(raw: PlayerRef, sink: Sink) -> bool {
    // SAFETY: the caller passes a live player handle.
    let Some(player) = (unsafe { native::player(raw) }) else {
        return false;
    };
    let Some(damage) = player.living_entity.get_last_damage_type() else {
        return false;
    };
    let Some(server) = player.world().server.upgrade() else {
        return false;
    };
    let name = damage_type_name(&server, &damage);
    // SAFETY: the sink copies the borrowed key synchronously.
    unsafe { (sink.put)(sink.ctx, 0, Str::from(name.as_str())) };
    true
}
