use std::{
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::{EntityBase, player::Player};
use pumpkin_data::{item::Item, item_stack::ItemStack};

use super::{selector_kind, types};
use crate::native;

static INSTALLED: OnceLock<bool> = OnceLock::new();
// Generated vanilla Item::registry_key is bare ("iron_sword"); the SDK uses
// resource identifiers ("minecraft:iron_sword"). Cache only items actually seen.
static ITEM_IDS: [OnceLock<String>; Item::VANILLA_COUNT as usize] =
    [const { OnceLock::new() }; Item::VANILLA_COUNT as usize];
static HAS_SUBSCRIBER: AtomicBool = AtomicBool::new(false);
static HAS_FOREIGN_SUBSCRIBER: AtomicBool = AtomicBool::new(false);
static TABLE: abi::TargetPrimaryMeleeV1 = abi::TargetPrimaryMeleeV1 {
    size: size_of::<abi::TargetPrimaryMeleeV1>(),
    on_hit,
};
static VANILLA_TABLE: abi::VanillaTargetMeleeV1 = abi::VanillaTargetMeleeV1 {
    size: size_of::<abi::VanillaTargetMeleeV1>(),
    on_hit: vanilla_on_hit,
};

fn install_dispatcher() -> bool {
    *INSTALLED.get_or_init(|| {
        pumpkin_core::item::registry::install_vanilla_primary_melee_damage(direct_vanilla_hit)
    })
}

pub fn vanilla_target_melee_table() -> *const std::ffi::c_void {
    if install_dispatcher() {
        ptr::from_ref(&VANILLA_TABLE).cast()
    } else {
        ptr::null()
    }
}

pub fn target_primary_melee_table() -> *const std::ffi::c_void {
    if install_dispatcher() {
        ptr::from_ref(&TABLE).cast()
    } else {
        ptr::null()
    }
}

pub(super) fn subscriber_registered(include_foreign: bool) {
    HAS_SUBSCRIBER.store(true, Ordering::Release);
    if include_foreign {
        HAS_FOREIGN_SUBSCRIBER.store(true, Ordering::Release);
    }
}

unsafe extern "C" fn on_hit(reg: Reg, kind: Str, callback: abi::MeleeDamageFn) -> i32 {
    // SAFETY: forwarding the caller's registration borrows synchronously.
    unsafe { register_scoped(reg, kind, callback, true) }
}

unsafe extern "C" fn vanilla_on_hit(reg: Reg, kind: Str, callback: abi::MeleeDamageFn) -> i32 {
    // SAFETY: same ABI borrows, but a legacy callback never sees custom items.
    unsafe { register_scoped(reg, kind, callback, false) }
}

unsafe fn register_scoped(
    reg: Reg,
    kind: Str,
    callback: abi::MeleeDamageFn,
    include_foreign: bool,
) -> i32 {
    // SAFETY: the staging handle and kind are borrowed for this registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.vanilla_melee.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.vanilla_melee = Some(callback);
    mob.include_foreign_melee = include_foreign;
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

fn should_call_target(
    broad: bool,
    foreign: bool,
    prior_owner: Option<&str>,
    mob_owner: &str,
) -> bool {
    (!foreign || broad) && prior_owner != Some(mob_owner)
}

fn target_callback(
    target: &dyn EntityBase,
    item_owner: Option<&str>,
    foreign_hit: bool,
) -> Option<(&'static str, abi::MeleeDamageFn)> {
    if !HAS_SUBSCRIBER.load(Ordering::Acquire) {
        return None;
    }
    // Native multipart attacks pass the registered parent here; the engine
    // applies the selected region's multiplier later, exactly once.
    let kind = selector_kind(target.get_entity())?;
    let types = types();
    let mob = types.get(kind)?;
    if !should_call_target(
        mob.include_foreign_melee,
        foreign_hit,
        item_owner,
        mob.owner,
    ) {
        return None;
    }
    Some((kind, mob.vanilla_melee?))
}

fn apply(callback: abi::MeleeDamageFn, item_id: &str, target_kind: &str, damage: f32) -> f32 {
    // SAFETY: the string borrows survive this synchronous call. No registration
    // registry guard is held across native code.
    let adjusted = unsafe { callback(item_id.into(), target_kind.into(), damage) };
    if adjusted.is_finite() && adjusted >= 0.0 {
        adjusted
    } else {
        damage
    }
}

fn direct_vanilla_hit(item: &Item, target: &dyn EntityBase, damage: f32) -> f32 {
    let Some((kind, callback)) = target_callback(target, None, false) else {
        return damage;
    };
    vanilla_item_id(item).map_or(damage, |id| apply(callback, id, kind, damage))
}

const fn matches_nonempty_hand(item: &Item, held: &ItemStack) -> bool {
    !held.is_empty() && held.item.id == item.id
}

pub fn apply_foreign_target_melee(
    item: &Item,
    attacker: &Player,
    target: &dyn EntityBase,
    item_owner: usize,
    item_callback_invoked: bool,
    damage: f32,
) -> f32 {
    if !HAS_FOREIGN_SUBSCRIBER.load(Ordering::Acquire) {
        return damage;
    }
    // The legacy content callback receives only the native item identity.
    // A malformed count-zero or replaced physical hand must not earn the
    // new target adjustment. The old item/equipment path is unchanged.
    if !matches_nonempty_hand(item, &attacker.inventory().held_item()) {
        return damage;
    }
    let Some(owner) = crate::module(item_owner) else {
        return damage;
    };
    // Deduplicate the generic handler that actually ran, not merely ownership of the item.
    // The independent equipment path is not that registration. A target-only subscriber
    // with no generic item-owner callback still gets one opportunity.
    let handled_owner = item_callback_invoked.then_some(owner.id);
    let Some((kind, callback)) = target_callback(target, handled_owner, true) else {
        return damage;
    };
    apply(callback, item.registry_key, kind, damage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_module_is_not_called_twice_even_if_its_items_use_another_namespace() {
        assert!(!should_call_target(
            true,
            true,
            Some("one-module"),
            "one-module"
        ));
        assert!(should_call_target(
            true,
            true,
            Some("external-items"),
            "dragon-module"
        ));
        assert!(should_call_target(true, true, None, "dragon-module"));
        assert!(!should_call_target(false, true, None, "dragon-module"));
        assert!(!should_call_target(
            false,
            true,
            Some("external-items"),
            "dragon-module"
        ));
        assert!(should_call_target(false, false, None, "dragon-module"));
    }

    #[test]
    fn empty_and_replaced_hands_do_not_admit_the_target_phase() {
        let mut held = ItemStack::new(1, &Item::PAPER);
        assert!(matches_nonempty_hand(&Item::PAPER, &held));
        assert!(!matches_nonempty_hand(&Item::STICK, &held));
        held.item_count = 0;
        assert!(!matches_nonempty_hand(&Item::PAPER, &held));
    }

    #[test]
    fn tagged_vanilla_sword_uses_the_namespaced_key() {
        assert_eq!(
            vanilla_item_id(&Item::IRON_SWORD),
            Some("minecraft:iron_sword")
        );
        assert_eq!(vanilla_item_id(&Item::STICK), Some("minecraft:stick"));
    }
}
