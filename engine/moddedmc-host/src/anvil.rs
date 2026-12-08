use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_data::{item::Item, item_stack::ItemStack};
use pumpkin_inventory::anvil::{AnvilRules, install_anvil_rules};

use crate::{lock, native::staging, tags, valid_resource_id};

#[derive(Default)]
pub struct Registration {
    materials: BTreeMap<String, BTreeSet<String>>,
    disabled: BTreeSet<String>,
    exempt_empty: bool,
    exempt_tags: BTreeSet<String>,
}

static RULES: LazyLock<Mutex<Registration>> = LazyLock::new(Mutex::default);

pub static ANVIL_RULES: abi::AnvilRulesV1 = abi::AnvilRulesV1 {
    size: size_of::<abi::AnvilRulesV1>(),
    repair_material: stage_material,
    prevent_wear: stage_exemption,
};

unsafe extern "C" fn stage_material(reg: Reg, item: Str, material: Str) -> i32 {
    // SAFETY: the ABI borrows the registrar and IDs for the call.
    let (stage, item, material) = unsafe { (staging(reg), item.str(), material.str()) };
    if !valid_resource_id(item) || (!material.is_empty() && !valid_resource_id(material)) {
        return code::INVALID_DEFINITION;
    }
    if material.is_empty() {
        stage.anvil.disabled.insert(item.to_owned());
    } else {
        stage
            .anvil
            .materials
            .entry(item.to_owned())
            .or_default()
            .insert(material.to_owned());
    }
    code::OK
}

unsafe extern "C" fn stage_exemption(reg: Reg, tag: Str) -> i32 {
    // SAFETY: the ABI borrows the registrar and tag ID for the call.
    let (stage, tag) = unsafe { (staging(reg), tag.str()) };
    if tag.is_empty() {
        stage.anvil.exempt_empty = true;
    } else if valid_resource_id(tag) {
        stage.anvil.exempt_tags.insert(tag.to_owned());
    } else {
        return code::INVALID_DEFINITION;
    }
    code::OK
}

pub fn commit(reg: Registration) {
    if reg.materials.is_empty()
        && reg.disabled.is_empty()
        && !reg.exempt_empty
        && reg.exempt_tags.is_empty()
    {
        return;
    }
    let mut rules = lock(&RULES);
    for (item, materials) in reg.materials {
        rules.materials.entry(item).or_default().extend(materials);
    }
    rules.disabled.extend(reg.disabled);
    rules.exempt_empty |= reg.exempt_empty;
    rules.exempt_tags.extend(reg.exempt_tags);
    install_anvil_rules(AnvilRules {
        repair_material,
        prevents_wear,
    });
}

fn repair_material(input: &ItemStack, addition: &ItemStack) -> Option<bool> {
    let rules = lock(&RULES);
    let id = input.item.identifier();
    if rules.disabled.contains(id.as_ref()) {
        return Some(false);
    }
    let materials = rules.materials.get(id.as_ref())?;
    if materials.contains(addition.item.identifier().as_ref()) {
        return Some(true);
    }
    // Resolve against the complete item registry, after every mod has registered its items.
    materials
        .iter()
        .any(|id| Item::from_registry_key(id).is_some_and(|item| item != &Item::AIR))
        .then_some(false)
}

fn prevents_wear(addition: &ItemStack) -> bool {
    let rules = lock(&RULES);
    if addition.is_empty() {
        return rules.exempt_empty;
    }
    let id = addition.item.identifier();
    rules.exempt_tags.iter().any(|tag| {
        tags::resolve(Str::new(b"item"), Str::new(tag.as_bytes()))
            .is_some_and(|items| items.contains(id.as_ref()))
    })
}
