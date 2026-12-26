use std::{
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::item::Item;

use super::{selector_kind, types};
use crate::native;

static INSTALLED: OnceLock<bool> = OnceLock::new();
// Generated vanilla Item::registry_key is bare ("iron_sword"); the SDK uses
// resource identifiers ("minecraft:iron_sword"). Cache only items actually seen.
static ITEM_IDS: [OnceLock<String>; Item::VANILLA_COUNT as usize] =
    [const { OnceLock::new() }; Item::VANILLA_COUNT as usize];
static HAS_SUBSCRIBER: AtomicBool = AtomicBool::new(false);
static TABLE: abi::VanillaTargetMeleeV1 = abi::VanillaTargetMeleeV1 {
    size: size_of::<abi::VanillaTargetMeleeV1>(),
    on_hit,
};

pub fn vanilla_target_melee_table() -> *const std::ffi::c_void {
    if *INSTALLED.get_or_init(|| {
        pumpkin_core::item::registry::install_vanilla_primary_melee_damage(direct_vanilla_hit)
    }) {
        ptr::from_ref(&TABLE).cast()
    } else {
        ptr::null()
    }
}

pub(super) fn subscriber_registered() {
    HAS_SUBSCRIBER.store(true, Ordering::Release);
}

unsafe extern "C" fn on_hit(reg: Reg, kind: Str, callback: abi::MeleeDamageFn) -> i32 {
    // SAFETY: the staging handle and kind are borrowed for this registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.vanilla_melee.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.vanilla_melee = Some(callback);
    code::OK
}

fn vanilla_item_id(item: &Item) -> Option<&'static str> {
    let slot = ITEM_IDS.get(usize::from(item.id))?;
    let key = item.registry_key;
    if key.contains(':') {
        return key.starts_with("minecraft:").then_some(key);
    }
    Some(slot.get_or_init(|| format!("minecraft:{key}")).as_str())
}

fn direct_vanilla_hit(item: &Item, target: &dyn EntityBase, damage: f32) -> f32 {
    if !HAS_SUBSCRIBER.load(Ordering::Acquire) {
        return damage;
    }
    let Some(kind) = selector_kind(target.get_entity()) else {
        return damage;
    };
    // Copy the function pointer before calling the mod: its callback may read
    // the effective tag registry or query the target, including this same table.
    let callback = types().get(kind).and_then(|mob| mob.vanilla_melee);
    let Some(callback) = callback else {
        return damage;
    };
    let Some(item_id) = vanilla_item_id(item) else {
        return damage;
    };
    // SAFETY: both string borrows survive this synchronous call. The engine
    // validates the resulting damage, including for callers outside the Rust SDK.
    unsafe { callback(item_id.into(), kind.into(), damage) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_vanilla_sword_uses_the_namespaced_key() {
        assert_eq!(
            vanilla_item_id(&Item::IRON_SWORD),
            Some("minecraft:iron_sword")
        );
        assert_eq!(vanilla_item_id(&Item::STICK), Some("minecraft:stick"));
    }
}
