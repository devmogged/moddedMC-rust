//! Stage exact-stack recipes until content item IDs have been installed.
use std::{collections::HashMap, io, sync::Mutex};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{entity::effect::resolve_status_effect, item::potion::install_named_effects};
use pumpkin_data::{item::Item, item_stack::ItemStack, potion::Effect};
use pumpkin_inventory::brewing::registered::{self, Recipe};
use pumpkin_nbt::compound::NbtCompound;

pub static BREWING: abi::BrewingV1 = abi::BrewingV1 {
    size: size_of::<abi::BrewingV1>(),
    add_recipe,
    add_named_effect,
};

struct PendingRecipe {
    input: NbtCompound,
    ingredient: String,
    output: NbtCompound,
}

struct PendingEffect {
    name: String,
    effect: String,
    duration: i32,
    amplifier: u8,
}

#[derive(Default)]
pub struct Registration {
    recipes: Vec<PendingRecipe>,
    effects: Vec<PendingEffect>,
}

static PENDING: Mutex<Registration> = Mutex::new(Registration {
    recipes: Vec::new(),
    effects: Vec::new(),
});

unsafe extern "C" fn add_recipe(reg: Reg, input: Str, ingredient: Str, output: Str) -> i32 {
    // SAFETY: the registrar and stack/text buffers are borrowed by the caller.
    let (staging, ingredient) = unsafe { (crate::native::staging(reg), ingredient.str()) };
    if staging.brewing.recipes.len() >= 256 || !crate::content::known_item(staging, ingredient) {
        return code::INVALID_DEFINITION;
    }
    let parse = |raw: Str| {
        if raw.len == 0 || raw.len > abi::MAX_STACK_BYTES || raw.ptr.is_null() {
            return None;
        }
        // SAFETY: the recipe registration caller provides the bounded stack image.
        let stack = crate::content::read_nbt(unsafe { raw.bytes() })?;
        (stack.get_numeric_int("count").unwrap_or(1) == 1
            && crate::content::known_item(staging, stack.get_string("id")?))
        .then_some(stack)
    };
    let (Some(input), Some(output)) = (parse(input), parse(output)) else {
        return code::INVALID_DEFINITION;
    };
    if staging
        .brewing
        .recipes
        .iter()
        .any(|recipe| recipe.input == input && recipe.ingredient == ingredient)
    {
        return code::DUPLICATE_ID;
    }
    staging.brewing.recipes.push(PendingRecipe {
        input,
        ingredient: ingredient.into(),
        output,
    });
    code::OK
}

unsafe extern "C" fn add_named_effect(
    reg: Reg,
    name: Str,
    effect: Str,
    duration: i32,
    amplifier: u8,
) -> i32 {
    // SAFETY: registration and strings remain borrowed for this call.
    let (staging, name, effect) =
        unsafe { (crate::native::staging(reg), name.str(), effect.str()) };
    let Some((namespace, path)) = name.split_once('.') else {
        return code::INVALID_DEFINITION;
    };
    if crate::module(staging.mod_idx).is_none_or(|module| module.id != namespace)
        || staging.brewing.effects.len() >= 256
        || name.len() > 256
        || path.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || effect.len() > 256
        || duration == 0
        || duration < -1
    {
        return code::INVALID_DEFINITION;
    }
    if staging
        .brewing
        .effects
        .iter()
        .any(|entry| entry.name == name)
    {
        return code::DUPLICATE_ID;
    }
    staging.brewing.effects.push(PendingEffect {
        name: name.into(),
        effect: effect.into(),
        duration,
        amplifier,
    });
    code::OK
}

pub fn commit(registration: Registration) {
    let mut pending = crate::lock(&PENDING);
    pending.recipes.extend(registration.recipes);
    pending.effects.extend(registration.effects);
}

pub fn install() -> io::Result<()> {
    let pending = std::mem::take(&mut *crate::lock(&PENDING));
    let recipes = pending
        .recipes
        .iter()
        .map(|recipe| {
            Some(Recipe {
                input: ItemStack::read_item_stack(&recipe.input)?,
                ingredient: Item::from_registry_key(&recipe.ingredient)?.id,
                output: ItemStack::read_item_stack(&recipe.output)?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| io::Error::other("invalid registered brewing recipe stack"))?;
    let mut effects = HashMap::new();
    for effect in pending.effects {
        let effect_type = resolve_status_effect(&effect.effect)
            .ok_or_else(|| io::Error::other(format!("unknown brewing effect {}", effect.effect)))?;
        let definition = Effect {
            effect_type,
            duration: effect.duration,
            amplifier: effect.amplifier,
            ambient: false,
            show_particles: true,
            show_icon: true,
            blend: false,
        };
        if effects.insert(effect.name, definition).is_some() {
            return Err(io::Error::other("duplicate named brewing effect"));
        }
    }
    if (!recipes.is_empty() && !registered::install(recipes))
        || (!effects.is_empty() && !install_named_effects(effects))
    {
        return Err(io::Error::other(
            "duplicate or repeated brewing registration",
        ));
    }
    Ok(())
}
