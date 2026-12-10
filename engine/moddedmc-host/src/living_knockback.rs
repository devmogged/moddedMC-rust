use std::{ptr, sync::Arc};

use moddedmc_api::abi::{self, Reg, code};
use pumpkin_core::entity::{EntityBase, install_living_knockback_strength_hook};

use crate::native::{self, HookList};

static CALLBACKS: HookList<abi::LivingKnockbackFn> = HookList::new();

pub static TABLE: abi::LivingKnockbackV1 = abi::LivingKnockbackV1 {
    size: size_of::<abi::LivingKnockbackV1>(),
    on_strength,
};

unsafe extern "C" fn on_strength(reg: Reg, callback: abi::LivingKnockbackFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { native::staging(reg) }.living_knockback;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register(callback: Option<abi::LivingKnockbackFn>) {
    let Some(callback) = callback else { return };
    if !CALLBACKS.push_if_installed(callback, || {
        install_living_knockback_strength_hook(dispatch)
    }) {
        tracing::error!("moddedmc: living knockback strength hook is already installed");
    }
}

fn dispatch(victim: &dyn EntityBase, original: f64) -> f64 {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return original;
    };
    let Some(living) = victim.get_living_entity() else {
        return original;
    };
    let world = victim.get_entity().world.load_full();
    let credit = living.get_kill_credit();
    let credit = credit.as_deref();
    let credit_ref = credit
        .as_ref()
        .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast());
    let victim_ref = ptr::from_ref(&victim).cast();
    let world_ref = Arc::as_ptr(&world).cast();
    let mut current = original;
    for callback in callbacks.iter() {
        // SAFETY: all handles are borrowed until the callback returns; no registry lock is held.
        let modified = unsafe { callback(world_ref, victim_ref, credit_ref, original, current) };
        if modified.is_finite() {
            current = modified;
        }
    }
    current
}
