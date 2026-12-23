use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::living::install_armor_set_fire_immunity_hook;
use pumpkin_data::item_stack::ItemStack;

use crate::native::{self, HookList};

#[derive(Clone)]
pub struct Rule {
    head: Box<str>,
    callback: abi::ArmorSetFireImmunityFn,
}

static RULES: HookList<Rule> = HookList::new();

pub static TABLE: abi::ArmorSetFireImmunityV1 = abi::ArmorSetFireImmunityV1 {
    size: size_of::<abi::ArmorSetFireImmunityV1>(),
    qualify,
};

unsafe extern "C" fn qualify(reg: Reg, head: Str, callback: abi::ArmorSetFireImmunityFn) -> i32 {
    // SAFETY: the mod lends the head key for the registration call.
    let key = unsafe { head.str() };
    let Some((namespace, path)) = key.split_once(':') else {
        return code::INVALID_DEFINITION;
    };
    if namespace.is_empty() || path.is_empty() || key.len() > 256 || path.contains(':') {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod owns the live staging registrar.
    let slot = &mut unsafe { native::staging(reg) }.armor_fire_immunity;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(Rule {
        head: key.into(),
        callback,
    });
    code::OK
}

pub fn register(rule: Option<Rule>) {
    let Some(rule) = rule else { return };
    if !RULES.push_if_installed(rule, || install_armor_set_fire_immunity_hook(dispatch)) {
        tracing::error!("moddedmc: armor set fire immunity hook is already installed");
    }
}

fn dispatch(armor: &[ItemStack; 4]) -> bool {
    let Some(rules) = RULES.snapshot() else {
        return false;
    };
    let head = armor[0].item.registry_key;
    if !rules.iter().any(|rule| rule.head.as_ref() == head) {
        return false;
    }
    let encode = |item: &ItemStack| {
        item.to_nbt()
            .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical())
    };
    let Some(head_nbt) = encode(&armor[0]) else {
        return false;
    };
    let Some(chest) = encode(&armor[1]) else {
        return false;
    };
    let Some(legs) = encode(&armor[2]) else {
        return false;
    };
    let Some(feet) = encode(&armor[3]) else {
        return false;
    };
    let snapshot = abi::WornArmorSet {
        head: Str::new(&head_nbt),
        chest: Str::new(&chest),
        legs: Str::new(&legs),
        feet: Str::new(&feet),
    };
    rules
        .iter()
        .filter(|rule| rule.head.as_ref() == head)
        .any(|rule| {
            // SAFETY: the module is loaded; all borrowed shapes live through this invocation.
            unsafe { (rule.callback)(snapshot) }
        })
}
