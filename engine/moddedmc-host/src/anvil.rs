use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::{EntityBase, player::Player};
use pumpkin_data::{item::Item, item_stack::ItemStack};
use pumpkin_inventory::{
    anvil::{AnvilRecipe, AnvilRecipes, AnvilRules, install_anvil_recipes, install_anvil_rules},
    screen_handler::InventoryPlayer,
};

use crate::{
    crafting::saved_stack,
    native::{HookList, staging},
    stacks::read_exact_stack,
    tags, valid_resource_id,
};

type Recipe = (abi::AnvilPreviewFn, abi::AnvilTakenFn);

static RECIPES: HookList<Recipe> = HookList::new();

pub static ANVIL_RECIPES: abi::AnvilRecipesV1 = abi::AnvilRecipesV1 {
    size: size_of::<abi::AnvilRecipesV1>(),
    register: stage_recipe,
};

unsafe extern "C" fn stage_recipe(
    reg: Reg,
    preview: abi::AnvilPreviewFn,
    taken: abi::AnvilTakenFn,
) -> i32 {
    // SAFETY: the registrar is borrowed exclusively during registration.
    unsafe { staging(reg) }.anvil.recipes.push((preview, taken));
    code::OK
}

struct Preview {
    base: u8,
    available: u8,
    result: Option<AnvilRecipe>,
}

unsafe extern "C" fn emit(
    ctx: *mut std::ffi::c_void,
    output: Str,
    levels: i32,
    base: u8,
    addition_count: u8,
) -> bool {
    // SAFETY: preview lends its local result slot to this synchronous sink.
    let preview = unsafe { &mut *ctx.cast::<Preview>() };
    if preview.result.is_some()
        || levels <= 0
        || base != preview.base
        || !(1..=preview.available).contains(&addition_count)
    {
        return false;
    }
    let Some(output) = read_exact_stack(output).filter(|s| !s.is_empty() && s.item_count == 1)
    else {
        return false;
    };
    preview.result = Some(AnvilRecipe {
        output,
        levels,
        addition_count,
    });
    true
}

fn preview(base: &ItemStack, addition: &ItemStack, name: Option<&str>) -> Option<AnvilRecipe> {
    let recipes = RECIPES.snapshot()?;
    let left = saved_stack(base)?;
    let right = saved_stack(addition)?;
    recipes.iter().find_map(|&(callback, _)| {
        let mut proposal = Preview {
            base: base.item_count,
            available: addition.item_count,
            result: None,
        };
        // SAFETY: the stacks, validated name and result slot outlive the call.
        unsafe {
            callback(
                Str::new(&left),
                Str::new(&right),
                name.is_some(),
                Str::from(name.unwrap_or_default()),
                (&raw mut proposal).cast(),
                emit,
            );
            proposal.result
        }
    })
}

fn taken(player: &dyn InventoryPlayer, base: &ItemStack, addition: &ItemStack, output: &ItemStack) {
    let (Some(recipes), Some(player), Some(base), Some(addition), Some(output)) = (
        RECIPES.snapshot(),
        player.as_any().downcast_ref::<Player>(),
        saved_stack(base),
        saved_stack(addition),
        saved_stack(output),
    ) else {
        return;
    };
    let player: &dyn EntityBase = player;
    for &(_, callback) in recipes.iter() {
        // SAFETY: all three stack images and the player are borrowed for this call.
        unsafe {
            callback(
                (&raw const player).cast(),
                Str::new(&base),
                Str::new(&addition),
                Str::new(&output),
            );
        }
    }
}

#[derive(Default)]
pub struct Registration {
    recipes: Vec<Recipe>,
    materials: BTreeMap<String, BTreeSet<String>>,
    disabled: BTreeSet<String>,
    exempt_empty: bool,
    exempt_tags: BTreeSet<String>,
}

static RULES: LazyLock<RwLock<Registration>> = LazyLock::new(RwLock::default);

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
    for recipe in reg.recipes {
        if RECIPES.push(recipe) {
            install_anvil_recipes(AnvilRecipes { preview, taken });
        }
    }
    if reg.materials.is_empty()
        && reg.disabled.is_empty()
        && !reg.exempt_empty
        && reg.exempt_tags.is_empty()
    {
        return;
    }
    let mut rules = RULES.write().unwrap_or_else(PoisonError::into_inner);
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
    let rules = RULES.read().unwrap_or_else(PoisonError::into_inner);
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
    let rules = RULES.read().unwrap_or_else(PoisonError::into_inner);
    if addition.is_empty() {
        return rules.exempt_empty;
    }
    let id = addition.item.identifier();
    rules.exempt_tags.iter().any(|tag| {
        tags::resolve(Str::new(b"item"), Str::new(tag.as_bytes()))
            .is_some_and(|items| items.contains(id.as_ref()))
    })
}
