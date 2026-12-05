use std::{ptr, sync::Mutex};

use moddedmc_api::abi::{self, PlayerRef, Reg, Sink, Str, code};
use pumpkin_core::entity::{
    EntityBase,
    player::{Player, install_player_pre_damage_hook},
};
use pumpkin_data::damage::DamageType;

use crate::{lock, mob_ai::damage_type_name, native};

#[derive(Clone, Copy)]
pub(crate) enum Veto {
    Legacy(abi::PlayerPreDamageFn),
    WithSource(abi::PlayerPreDamageWithSourceFn),
}

static CALLBACKS: Mutex<Vec<Veto>> = Mutex::new(Vec::new());

pub static PLAYER_DAMAGE: abi::PlayerDamageV1 = abi::PlayerDamageV1 {
    size: size_of::<abi::PlayerDamageV1>(),
    on_pre_damage,
    last_damage_type,
    on_pre_damage_with_source,
};

unsafe extern "C" fn on_pre_damage(reg: Reg, callback: abi::PlayerPreDamageFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    stage(
        &mut unsafe { native::staging(reg) }.player_damage,
        Veto::Legacy(callback),
    )
}

unsafe extern "C" fn on_pre_damage_with_source(
    reg: Reg,
    callback: abi::PlayerPreDamageWithSourceFn,
) -> i32 {
    // SAFETY: reg is the active mod registration.
    stage(
        &mut unsafe { native::staging(reg) }.player_damage,
        Veto::WithSource(callback),
    )
}

fn stage(slot: &mut Option<Veto>, callback: Veto) -> i32 {
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register(callback: Option<Veto>) {
    let Some(callback) = callback else { return };
    let mut callbacks = lock(&CALLBACKS);
    if callbacks.is_empty() && !install_player_pre_damage_hook(dispatch) {
        tracing::error!("moddedmc: player pre-damage hook is already installed");
        return;
    }
    callbacks.push(callback);
}

fn dispatch(
    player: &Player,
    damage: &DamageType,
    amount: f32,
    direct: Option<&dyn EntityBase>,
    causing: Option<&dyn EntityBase>,
) -> bool {
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let name = damage_type_name(&server, damage);
    let callbacks = lock(&CALLBACKS).clone();
    let world = std::sync::Arc::as_ptr(&world).cast();
    let player = PlayerRef(ptr::from_ref(player).cast());
    let source = abi::PlayerDamageSource {
        damage_type: Str::from(name.as_str()),
        direct: direct
            .as_ref()
            .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
        causing: causing
            .as_ref()
            .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
        amount,
    };
    // SAFETY: the world, player, source handles and registry key live through dispatch.
    callbacks.into_iter().any(|callback| unsafe {
        match callback {
            Veto::Legacy(callback) => callback(world, player, source.damage_type),
            Veto::WithSource(callback) => callback(world, player, source),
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
