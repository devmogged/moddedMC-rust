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

pub static MATCHING: abi::BrewingV2 = abi::BrewingV2 {
    size: size_of::<abi::BrewingV2>(),
    vanilla_result,
};

pub static REGISTERED: abi::RegisteredBrewingV1 = abi::RegisteredBrewingV1 {
    size: size_of::<abi::RegisteredBrewingV1>(),
    result: registered_result,
};

unsafe extern "C" fn registered_result(
    world: abi::WorldRef,
    input: Str,
    reagent: Str,
    out: abi::Sink,
) -> bool {
    // SAFETY: the synchronous callback borrows valid ABI arguments.
    unsafe {
        quote(world, input, reagent, &out, |input, reagent| {
            crate::crafting::saved_stack(registered::result(input, reagent.get_item().id)?)
        })
    }
}

unsafe extern "C" fn vanilla_result(
    world: abi::WorldRef,
    input: Str,
    reagent: Str,
    out: abi::Sink,
) -> bool {
    // SAFETY: the synchronous callback borrows valid ABI arguments.
    unsafe { quote(world, input, reagent, &out, vanilla_saved_result) }
}

unsafe fn quote(
    world: abi::WorldRef,
    input: Str,
    reagent: Str,
    out: &abi::Sink,
    resolve: impl FnOnce(&ItemStack, &ItemStack) -> Option<Vec<u8>>,
) -> bool {
    // SAFETY: the caller borrows a live world for this synchronous lookup.
    let Some(_world) = (unsafe { crate::content::world(world) }) else {
        return false;
    };
    let Some(bytes) = lookup(input, reagent, resolve) else {
        return false;
    };
    // SAFETY: the sink receives a borrow for the duration of this call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn lookup(
    input: Str,
    reagent: Str,
    resolve: impl FnOnce(&ItemStack, &ItemStack) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let input = crate::stacks::read_exact_stack(input)?;
    let reagent = crate::stacks::read_exact_stack(reagent)?;
    if input.is_empty() || reagent.is_empty() {
        return None;
    }
    resolve(&input, &reagent)
}

fn vanilla_saved_result(input: &ItemStack, reagent: &ItemStack) -> Option<Vec<u8>> {
    let result = pumpkin_core::block::entities::brewing_stand::resolve_vanilla_brewing_output(
        input, reagent,
    )?;
    crate::crafting::saved_stack(&result)
}

#[cfg(test)]
fn vanilla_result_bytes(input: Str, reagent: Str) -> Option<Vec<u8>> {
    lookup(input, reagent, vanilla_saved_result)
}

#[test]
fn vanilla_brewing_refuses_malformed_and_nonmatching_saved_stacks() -> Result<(), &'static str> {
    let stone = crate::crafting::saved_stack(&ItemStack::new(1, &Item::STONE))
        .ok_or("stone fixture must serialize")?;
    let wart = crate::crafting::saved_stack(&ItemStack::new(1, &Item::NETHER_WART))
        .ok_or("nether wart fixture must serialize")?;
    let mut trailing = stone.clone();
    trailing.push(0);
    assert!(vanilla_result_bytes(Str::new(&trailing), Str::new(&wart)).is_none());
    assert!(vanilla_result_bytes(Str::new(&stone), Str::new(&[])).is_none());
    assert!(vanilla_result_bytes(Str::new(&stone), Str::new(&wart)).is_none());
    assert!(vanilla_result_bytes(Str::new(&[10, 0]), Str::new(&wart)).is_none());
    Ok(())
}

#[test]
fn vanilla_brewing_returns_canonical_component_bearing_saved_result() -> Result<(), &'static str> {
    use pumpkin_data::{data_component_impl::PotionContentsImpl, potion::Potion};
    let water = Potion::from_name("water").ok_or("vanilla water potion registry entry missing")?;
    let awkward =
        Potion::from_name("awkward").ok_or("vanilla awkward potion registry entry missing")?;
    let mut potion = ItemStack::new(1, &Item::POTION);
    potion.set_data_component(PotionContentsImpl {
        potion_id: Some(i32::from(water.id)),
        custom_color: None,
        custom_effects: Vec::new(),
        custom_name: None,
    });
    let potion =
        crate::crafting::saved_stack(&potion).ok_or("water potion fixture must serialize")?;
    let wart = crate::crafting::saved_stack(&ItemStack::new(1, &Item::NETHER_WART))
        .ok_or("nether wart fixture must serialize")?;
    let result = vanilla_result_bytes(Str::new(&potion), Str::new(&wart))
        .ok_or("water and nether wart must produce a saved potion")?;
    let result = crate::stacks::read_exact_stack(Str::new(&result))
        .ok_or("brewing result must round-trip through saved stack decoding")?;
    assert_eq!(result.get_item().id, Item::POTION.id);
    assert_eq!(
        result
            .get_data_component::<PotionContentsImpl>()
            .and_then(|contents| contents.potion_id),
        Some(i32::from(awkward.id))
    );
    Ok(())
}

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
