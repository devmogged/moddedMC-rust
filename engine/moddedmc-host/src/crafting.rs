//! The engine crafting matcher exposed to mods.

mod catalog;
mod paid;
pub use paid::{PaidRegistration, register_paid_recipes};
pub mod machine_recipe_view;
mod recipe_keys;
mod selection;
pub mod transfer;
pub use recipe_keys::attach as attach_recipe_keys;
pub use selection::RECIPE_SELECTION;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, PlayerRef, Sink, Str, WorldRef};
use pumpkin_core::data::datapack::DatapackManager;
use pumpkin_data::{
    item::Item,
    item_stack::ItemStack,
    recipes::{CRAFTING_RECIPE_IDS, CraftingRecipeTypes, RECIPES_CRAFTING, SpecialCraftingRecipe},
    tag::{Taggable, get_item_tag_definition},
};
use pumpkin_inventory::crafter_screen_handler::CrafterScreenHandler;
use pumpkin_inventory::crafting::crafting_screen_handler::CraftingTableScreenHandler;
use pumpkin_inventory::crafting::{
    crafting_inventory::CraftingInventory,
    crafting_screen_handler::{
        RecipeResult, crafting_recipe_identity, for_each_matching_crafting_recipe,
        match_crafting_recipe, match_crafting_recipe_with,
    },
    recipe_provider::{GenericRecipe, IngredientRef},
    recipes::RecipeInputInventory,
};

use pumpkin_inventory::stonecutter_screen_handler::get_stonecutter_recipes;
use pumpkin_inventory::{
    crafting::recipe_provider::RecipeProvider, player::player_screen_handler::PlayerScreenHandler,
};
use pumpkin_nbt::Nbt;
use pumpkin_protocol::codec::recipe::{DynamicRecipe, OwnedCraftingRecipe, OwnedRecipeIngredient};

use crate::{content::world, stacks::read_stack};
use pumpkin_core::block::entities::{BlockEntity, crafter::CrafterBlockEntity};
use pumpkin_inventory::Inventory;

fn recipe_definition(recipe: GenericRecipe<'_>) -> (Option<String>, &str) {
    use CraftingRecipeTypes as Recipe;
    use SpecialCraftingRecipe as Special;

    let serializer = match recipe {
        GenericRecipe::Vanilla(recipe) => match recipe {
            Recipe::CraftingShaped { .. } => "minecraft:crafting_shaped",
            Recipe::CraftingShapeless { .. } => "minecraft:crafting_shapeless",
            Recipe::CraftingTransmute { .. } => "minecraft:crafting_transmute",
            Recipe::CraftingDecoratedPot { .. } => "minecraft:crafting_decorated_pot",
            Recipe::CraftingSpecial(special) => match special {
                Special::Dye { .. } => "minecraft:crafting_dye",
                Special::Imbue { .. } => "minecraft:crafting_imbue",
                Special::ShieldDecoration { .. } => "minecraft:crafting_special_shielddecoration",
                Special::BannerDuplicate { .. } => "minecraft:crafting_special_bannerduplicate",
                Special::BookCloning { .. } => "minecraft:crafting_special_bookcloning",
                Special::FireworkStar { .. } => "minecraft:crafting_special_firework_star",
                Special::FireworkStarFade { .. } => "minecraft:crafting_special_firework_star_fade",
                Special::FireworkRocket { .. } => "minecraft:crafting_special_firework_rocket",
                Special::MapExtending { .. } => "minecraft:crafting_special_mapextending",
                Special::RepairItem => "minecraft:crafting_special_repairitem",
            },
        },
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Native {
            recipe_id,
            serializer,
        }) => {
            return (Some(recipe_id.to_string()), serializer);
        }
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Shaped { recipe_id, .. }) => {
            return (
                recipe_id.as_deref().map(str::to_owned),
                "minecraft:crafting_shaped",
            );
        }
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Dye { recipe_id, .. }) => {
            return (
                recipe_id.as_deref().map(str::to_owned),
                "minecraft:crafting_dye",
            );
        }
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Shapeless { recipe_id, .. }) => {
            return (
                recipe_id.as_deref().map(str::to_owned),
                "minecraft:crafting_shapeless",
            );
        }
    };
    (crafting_recipe_identity(recipe), serializer)
}

/// Decode all untrusted grid stacks before visiting recipes. A malformed
/// ingredient must not cause a partial list of seemingly valid alternatives.
unsafe fn read_grid(width: u8, height: u8, grid: *const Str) -> Option<CraftingInventory> {
    if grid.is_null()
        || !(1..=abi::MAX_CRAFTING_SIDE).contains(&width)
        || !(1..=abi::MAX_CRAFTING_SIDE).contains(&height)
    {
        return None;
    }
    // SAFETY: the caller provides exactly width * height live stack slices.
    let grid =
        unsafe { std::slice::from_raw_parts(grid, usize::from(width) * usize::from(height)) };
    let items = grid
        .iter()
        .map(|&stack| {
            if stack.len == 0 {
                Some(ItemStack::EMPTY.clone())
            } else {
                read_stack(stack)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    Some(CraftingInventory {
        width,
        height,
        items: RwLock::new(items),
    })
}

unsafe extern "C" fn match_recipe(
    raw: WorldRef,
    width: u8,
    height: u8,
    grid: *const Str,
    out: Sink,
) -> bool {
    // SAFETY: the caller borrows a world and width * height initialized slices for this call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        unsafe { read_grid(width, height, grid) },
    ) else {
        return false;
    };
    let provider = server.recipe_manager.as_ref();
    let before = placement_versions(Some(provider), None);
    let Some(fields) = match_crafting_recipe_with(&input, Some(provider), |recipe, result| {
        let saved = saved_stack(&result.to_item_stack())?;
        let (id, serializer) = recipe_definition(recipe);
        let mut fields = vec![(0, saved)];
        if let Some(id) = id {
            fields.push((1, id.into_bytes()));
        }
        fields.push((2, serializer.as_bytes().to_vec()));
        Some(fields)
    })
    .flatten() else {
        return false;
    };
    emit_placement_if_current(
        before,
        versions_after_recipe_visit(Some(provider), None),
        fields,
        &out,
    )
}

/// Recover the ingredient assigned by the already-selected engine definition.
/// Normal orientation wins when both orientations match, just as in the matcher.
fn shaped_slots<'a>(
    grid: &[ItemStack],
    width: usize,
    pattern: &[&str],
    key: impl Fn(char) -> Option<IngredientRef<'a>>,
    mirror: bool,
) -> Option<Vec<Option<IngredientRef<'a>>>> {
    let x0 = grid
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .map(|(i, _)| i % width)
        .min()?;
    let y0 = grid.iter().enumerate().find(|(_, s)| !s.is_empty())?.0 / width;
    for reversed in [false, true] {
        if reversed && !mirror {
            break;
        }
        let mut slots = vec![None; grid.len()];
        let mut valid = true;
        for (y, row) in pattern.iter().enumerate() {
            for (x, symbol) in row.chars().enumerate() {
                let x = if reversed { row.len() - 1 - x } else { x };
                let index = (y0 + y) * width + x0 + x;
                let stack = grid.get(index)?;
                if symbol == ' ' {
                    valid &= stack.is_empty();
                } else if let Some(ingredient) = key(symbol) {
                    valid &= !stack.is_empty() && ingredient.match_item(stack.item);
                    slots[index] = Some(ingredient);
                } else {
                    valid = false;
                }
            }
        }
        if valid {
            return Some(slots);
        }
    }
    None
}

fn shapeless_slots<'a>(
    grid: &[ItemStack],
    ingredients: &[IngredientRef<'a>],
) -> Vec<Option<IngredientRef<'a>>> {
    let mut used = vec![false; ingredients.len()];
    grid.iter()
        .map(|stack| {
            if stack.is_empty() {
                return None;
            }
            let (index, ingredient) = ingredients
                .iter()
                .enumerate()
                .find(|(i, ingredient)| !used[*i] && ingredient.match_item(stack.item))?;
            used[index] = true;
            Some(*ingredient)
        })
        .collect()
}

fn placement_slots<'a>(
    recipe: GenericRecipe<'a>,
    grid: &[ItemStack],
    width: usize,
) -> Vec<Option<IngredientRef<'a>>> {
    use CraftingRecipeTypes as Recipe;
    match recipe {
        GenericRecipe::Vanilla(Recipe::CraftingShaped { key, pattern, .. }) => shaped_slots(
            grid,
            width,
            pattern,
            |c| {
                key.iter()
                    .find(|(k, _)| *k == c)
                    .map(|(_, v)| IngredientRef::Vanilla(v))
            },
            true,
        ),
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Shaped { key, pattern, .. }) => shaped_slots(
            grid,
            width,
            &pattern.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            |c| {
                key.iter()
                    .find(|(k, _)| *k == c)
                    .map(|(_, v)| IngredientRef::Dynamic(v))
            },
            false,
        ),
        GenericRecipe::Vanilla(Recipe::CraftingShapeless { ingredients, .. }) => {
            Some(shapeless_slots(
                grid,
                &ingredients
                    .iter()
                    .map(IngredientRef::Vanilla)
                    .collect::<Vec<_>>(),
            ))
        }
        GenericRecipe::Dynamic(OwnedCraftingRecipe::Shapeless { ingredients, .. }) => {
            Some(shapeless_slots(
                grid,
                &ingredients
                    .iter()
                    .map(IngredientRef::Dynamic)
                    .collect::<Vec<_>>(),
            ))
        }
        _ => None,
    }
    .unwrap_or_else(|| vec![None; grid.len()])
}

fn tag_members(manager: Option<&DatapackManager>, tag: &str, depth: u8, ids: &mut Vec<String>) {
    if depth > 32 {
        return;
    }
    let tag = tag.trim_start_matches('#');
    let tag = if tag.contains(':') {
        tag.to_owned()
    } else {
        format!("minecraft:{tag}")
    };
    let loaded = manager.and_then(|manager| manager.get_tag("item", &tag));
    let mut add = |value: &str| {
        if value.starts_with('#') {
            tag_members(manager, value, depth + 1, ids);
        } else if let Some(item) = Item::from_registry_key(value) {
            ids.push(item.identifier().into_owned());
        }
    };
    if !loaded.as_ref().is_some_and(|entry| entry.replace) {
        for value in get_item_tag_definition(&tag) {
            add(value);
        }
    }
    for value in loaded.iter().flat_map(|entry| &entry.values) {
        add(value);
    }
    // The matcher also retains generated vanilla memberships.
    for value in Item::get_tag_values(&tag).unwrap_or_default() {
        if let Some(item) = Item::from_registry_key(value) {
            ids.push(item.identifier().into_owned());
        }
    }
}

fn alternatives(ingredient: IngredientRef<'_>, manager: Option<&DatapackManager>) -> Vec<String> {
    use pumpkin_data::recipes::RecipeIngredientTypes as Vanilla;
    let mut ids = Vec::new();
    let mut add = |id: &str| {
        if let Some(item) = Item::from_registry_key(id) {
            ids.push(item.identifier().into_owned());
        }
    };
    match ingredient {
        IngredientRef::Vanilla(Vanilla::Simple(id)) => add(id),
        IngredientRef::Dynamic(OwnedRecipeIngredient::Simple(id)) => add(id),
        IngredientRef::Vanilla(Vanilla::OneOf(values)) => {
            for id in *values {
                add(id);
            }
        }
        IngredientRef::Dynamic(OwnedRecipeIngredient::OneOf(values)) => {
            for id in values {
                add(id);
            }
        }
        IngredientRef::Vanilla(Vanilla::Tagged(tag)) => tag_members(manager, tag, 0, &mut ids),
        IngredientRef::Dynamic(OwnedRecipeIngredient::Tagged(tag)) => {
            tag_members(manager, tag, 0, &mut ids);
        }
    }
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| {
        seen.insert(id.clone())
            && Item::from_registry_key(id).is_some_and(|item| ingredient.match_item(item))
    });
    ids
}

type PlacementVersions = (Option<u64>, Option<u64>);

fn placement_versions(
    provider: Option<&dyn RecipeProvider>,
    manager: Option<&DatapackManager>,
) -> PlacementVersions {
    (
        provider.and_then(
            pumpkin_inventory::crafting::recipe_provider::RecipeProvider::recipe_revision,
        ),
        manager.map(DatapackManager::generation),
    )
}

// The engine can stop visiting after a vanilla match or the choice limit,
// before taking the dynamic catalog lock. RecipeManager publishes its new
// revision under that same lock *after* updating the blocked vanilla set.
fn versions_after_recipe_visit(
    provider: Option<&dyn RecipeProvider>,
    manager: Option<&DatapackManager>,
) -> PlacementVersions {
    if let Some(provider) = provider {
        drop(provider.get_dynamic_recipes());
    }
    placement_versions(provider, manager)
}

fn emit_placement_if_current(
    before: PlacementVersions,
    after: PlacementVersions,
    fields: Vec<(u64, Vec<u8>)>,
    out: &Sink,
) -> bool {
    if before != after {
        return false;
    }
    emit_placement_fields(fields, out);
    true
}

fn emit_placement(
    input: &CraftingInventory,
    provider: Option<&dyn RecipeProvider>,
    manager: Option<&DatapackManager>,
    out: &Sink,
) -> bool {
    let before = placement_versions(provider, manager);
    let Some(fields) = match_crafting_recipe_with(input, provider, |recipe, result| {
        placement_fields(input, recipe, &result, manager)
    })
    .flatten() else {
        return false;
    };
    emit_placement_if_current(
        before,
        versions_after_recipe_visit(provider, manager),
        fields,
        out,
    )
}

static DUPLICATE_VANILLA_CRAFTING_IDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut seen = HashSet::new();
    CRAFTING_RECIPE_IDS
        .iter()
        .copied()
        .filter(|id| !seen.insert(*id))
        .collect()
});

fn vanilla_source_id(recipe: GenericRecipe<'_>) -> Option<&'static str> {
    let GenericRecipe::Vanilla(recipe) = recipe else {
        return None;
    };
    let recipes = &*RECIPES_CRAFTING;
    if recipes.len() != CRAFTING_RECIPE_IDS.len() {
        return None;
    }
    // The normal matcher borrows an element of this exact static slice.
    // Its address locates that element only; an equal copied definition
    // has no authority to claim the source ID.
    let address = std::ptr::from_ref(recipe).addr();
    let index = recipes
        .binary_search_by_key(&address, |candidate| std::ptr::from_ref(candidate).addr())
        .ok()?;
    let source = CRAFTING_RECIPE_IDS[index];
    (std::ptr::eq(
        std::ptr::from_ref(&recipes[index]),
        std::ptr::from_ref(recipe),
    ) && !DUPLICATE_VANILLA_CRAFTING_IDS.contains(source)
        && source.len() <= 256
        && source.starts_with("minecraft:")
        && crate::valid_resource_id(source))
    .then_some(source)
}

fn placement_fields(
    input: &CraftingInventory,
    recipe: GenericRecipe<'_>,
    result: &RecipeResult,
    manager: Option<&DatapackManager>,
) -> Option<Vec<(u64, Vec<u8>)>> {
    let saved = saved_stack(&result.to_item_stack())?;
    let grid = input
        .items
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let slots = placement_slots(recipe, &grid, usize::from(input.width));
    let mut fields = Vec::new();
    for (i, stack) in grid.iter().enumerate() {
        if stack.is_empty() {
            continue;
        }
        let mut ids =
            slots[i].map_or_else(Vec::new, |ingredient| alternatives(ingredient, manager));
        if ids.is_empty() {
            ids.push(stack.item.identifier().into_owned());
        }
        let key = 3 + 2 * i as u64;
        fields.extend(ids.into_iter().map(|id| (key, id.into_bytes())));
        if let Some(remainder) = result
            .remaining_item_for_slot(i, stack)
            .filter(|s| !s.is_empty())
        {
            let saved = saved_stack(&remainder)?;
            fields.push((key + 1, saved));
        }
    }
    let (id, serializer) = recipe_definition(recipe);
    let mut output = vec![(0, saved)];
    if let Some(id) = id {
        output.push((1, id.into_bytes()));
    }
    output.push((2, serializer.as_bytes().to_vec()));
    if let Some(source) = vanilla_source_id(recipe) {
        output.push((
            abi::CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY,
            source.as_bytes().to_vec(),
        ));
    }
    output.extend(fields);
    Some(output)
}

fn emit_placement_fields(fields: Vec<(u64, Vec<u8>)>, out: &Sink) {
    for (key, bytes) in fields {
        // SAFETY: sink is synchronous and borrows the bytes only for this call.
        unsafe { (out.put)(out.ctx, key, Str::new(&bytes)) };
    }
}

struct SelectedRecipe<'a> {
    id: &'a str,
    serializer: &'a str,
    result: &'a [u8],
}

fn emit_selected_placement(
    input: &CraftingInventory,
    provider: Option<&dyn RecipeProvider>,
    manager: Option<&DatapackManager>,
    selected: &SelectedRecipe<'_>,
    out: &Sink,
) -> bool {
    if selected.id.is_empty()
        || selected.serializer.is_empty()
        || selected.result.is_empty()
        || selected.result.len() > abi::MAX_STACK_BYTES
    {
        return false;
    }
    let before = placement_versions(provider, manager);
    let mut found = None;
    let mut count = 0;
    for_each_matching_crafting_recipe(input, provider, |recipe, result| {
        let (id, serializer) = recipe_definition(recipe);
        if id.as_deref() != Some(selected.id) || serializer != selected.serializer {
            return true;
        }
        if saved_stack(&result.to_item_stack()).as_deref() != Some(selected.result) {
            return true;
        }
        count += 1;
        if count != 1 {
            return false;
        }
        found = placement_fields(input, recipe, &result, manager);
        true
    });
    if count != 1 {
        return false;
    }
    let Some(fields) = found else {
        return false;
    };
    emit_placement_if_current(
        before,
        versions_after_recipe_visit(provider, manager),
        fields,
        out,
    )
}

unsafe extern "C" fn match_placement(
    raw: WorldRef,
    width: u8,
    height: u8,
    grid: *const Str,
    out: Sink,
) -> bool {
    // SAFETY: world and grid slices are borrowed for the synchronous call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        unsafe { read_grid(width, height, grid) },
    ) else {
        return false;
    };
    emit_placement(
        &input,
        Some(server.recipe_manager.as_ref()),
        Some(&server.datapack_manager),
        &out,
    )
}

unsafe extern "C" fn match_selected_placement(
    raw: WorldRef,
    width: u8,
    height: u8,
    grid: *const Str,
    id: Str,
    serializer: Str,
    result: Str,
    out: Sink,
) -> bool {
    // SAFETY: world, grid and identity slices are borrowed for this call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        unsafe { read_grid(width, height, grid) },
    ) else {
        return false;
    };
    // SAFETY: all three identity slices are borrowed for this synchronous call.
    let (id, serializer, result) = unsafe { (id.bytes(), serializer.bytes(), result.bytes()) };
    let (Ok(id), Ok(serializer)) = (std::str::from_utf8(id), std::str::from_utf8(serializer))
    else {
        return false;
    };
    emit_selected_placement(
        &input,
        Some(server.recipe_manager.as_ref()),
        Some(&server.datapack_manager),
        &SelectedRecipe {
            id,
            serializer,
            result,
        },
        &out,
    )
}

struct DiscoveryLayout<'a> {
    output: &'a str,
    width: u8,
    height: u8,
    shaped: bool,
    ingredients: Vec<Option<IngredientRef<'a>>>,
}

fn discovery_shaped<'a>(
    output: &'a str,
    rows: impl IntoIterator<Item = &'a str>,
    key: impl Fn(char) -> Option<IngredientRef<'a>>,
) -> Option<DiscoveryLayout<'a>> {
    let mut ingredients = Vec::new();
    let mut width = 0;
    let mut height = 0;
    for row in rows {
        let len = row.chars().count();
        if !(1..=3).contains(&len) || (width != 0 && width != len) || height == 3 {
            return None;
        }
        width = len;
        height += 1;
        for symbol in row.chars() {
            ingredients.push(if symbol == ' ' {
                None
            } else {
                Some(key(symbol)?)
            });
        }
    }
    (height > 0).then_some(DiscoveryLayout {
        output,
        width: width as u8,
        height,
        shaped: true,
        ingredients,
    })
}

fn discovery_shapeless<'a>(
    output: &'a str,
    ingredients: impl IntoIterator<Item = IngredientRef<'a>>,
) -> Option<DiscoveryLayout<'a>> {
    let mut ingredients: Vec<_> = ingredients.into_iter().map(Some).collect();
    let count = ingredients.len();
    if !(1..=9).contains(&count) {
        return None;
    }
    let width = count.min(3);
    let height = count.div_ceil(width);
    ingredients.resize(width * height, None);
    Some(DiscoveryLayout {
        output,
        width: width as u8,
        height: height as u8,
        shaped: false,
        ingredients,
    })
}

fn discovery_layout(recipe: GenericRecipe<'_>) -> Option<DiscoveryLayout<'_>> {
    use CraftingRecipeTypes as Vanilla;
    use OwnedCraftingRecipe as Dynamic;
    match recipe {
        GenericRecipe::Vanilla(Vanilla::CraftingShaped {
            key,
            pattern,
            result,
            ..
        }) => discovery_shaped(result.id, pattern.iter().copied(), |symbol| {
            key.iter()
                .find(|(k, _)| *k == symbol)
                .map(|(_, v)| IngredientRef::Vanilla(v))
        }),
        GenericRecipe::Vanilla(Vanilla::CraftingShapeless {
            ingredients,
            result,
            ..
        }) => discovery_shapeless(result.id, ingredients.iter().map(IngredientRef::Vanilla)),
        GenericRecipe::Dynamic(Dynamic::Shaped {
            key,
            pattern,
            result,
            ..
        }) => discovery_shaped(
            &result.item_id,
            pattern.iter().map(AsRef::as_ref),
            |symbol| {
                key.iter()
                    .find(|(k, _)| *k == symbol)
                    .map(|(_, v)| IngredientRef::Dynamic(v))
            },
        ),
        GenericRecipe::Dynamic(Dynamic::Shapeless {
            ingredients,
            result,
            ..
        }) => discovery_shapeless(
            &result.item_id,
            ingredients.iter().map(IngredientRef::Dynamic),
        ),
        // Special recipes have no fixed ingredient layout to discover.
        _ => None,
    }
}

struct DiscoveryCandidate {
    bytes: Vec<u8>,
    stack: ItemStack,
}

/// Each ingredient picks the first accepted candidate, in caller order.
/// Reject recipes that would leave a supplied distinct item type unused.
fn discovery_assignment(
    layout: &DiscoveryLayout<'_>,
    candidates: &[DiscoveryCandidate],
) -> Option<Vec<Option<usize>>> {
    let mut used = HashSet::new();
    let mut cells = Vec::with_capacity(layout.ingredients.len());
    for ingredient in &layout.ingredients {
        if let Some(ingredient) = ingredient {
            let index = candidates
                .iter()
                .position(|candidate| ingredient.match_item(candidate.stack.item))?;
            used.insert(candidates[index].stack.item.id);
            cells.push(Some(index));
        } else {
            cells.push(None);
        }
    }
    (used.len() == candidates.len()).then_some(cells)
}

/// Resolve arbitrary datapack serializer tags, respecting nested references and
/// additions/removals. Cyclic or overly deep tags fail closed.
fn serializer_tag_contains(
    manager: &DatapackManager,
    tag: &str,
    serializer: &str,
    active: &mut HashSet<String>,
) -> Option<bool> {
    let tag = tag.trim_start_matches('#');
    let tag = if tag.contains(':') {
        tag.to_owned()
    } else {
        format!("minecraft:{tag}")
    };
    if active.len() >= 32 || !active.insert(tag.clone()) {
        return None;
    }
    let mut contains = false;
    if let Some(entry) = manager.get_tag("recipe_serializer", &tag) {
        for (value, remove) in entry.operations() {
            let matches = if value.starts_with('#') {
                serializer_tag_contains(manager, value, serializer, active)?
            } else {
                value == serializer || serializer.strip_prefix("minecraft:") == Some(value)
            };
            if matches {
                contains = !remove;
            }
        }
    }
    active.remove(&tag);
    Some(contains)
}

struct DiscoveryQuery<'a> {
    output: &'a Item,
    candidates: &'a [DiscoveryCandidate],
    excluded_serializer_tag: &'a str,
    excluded_id_suffix: &'a str,
}

fn discovery_result(
    input: &CraftingInventory,
    provider: &dyn RecipeProvider,
    id: &str,
    serializer: &str,
    output: &Item,
) -> Option<Vec<u8>> {
    // Re-evaluate the selected layout through the live matcher, including
    // datapack exclusions and finishers; reject ambiguous identities.
    let mut result = None;
    let mut matches = 0;
    for_each_matching_crafting_recipe(input, Some(provider), |candidate, assembled| {
        let (other_id, other_serializer) = recipe_definition(candidate);
        if other_id.as_deref() == Some(id) && other_serializer == serializer {
            matches += 1;
            let stack = assembled.to_item_stack();
            if stack.item.id == output.id && !stack.is_empty() {
                result = saved_stack(&stack);
            }
            if matches > 1 {
                return false;
            }
        }
        true
    });
    if matches == 1 { result } else { None }
}

fn discovery_fields(
    query: &DiscoveryQuery<'_>,
    provider: &dyn RecipeProvider,
    manager: &DatapackManager,
) -> Option<Vec<(u64, Vec<u8>)>> {
    let revision = provider.recipe_revision();
    let datapack_generation = manager.generation();
    let blocked = provider.blocked_vanilla_recipes();
    let dynamic = provider.get_dynamic_recipes();
    let recipes = RECIPES_CRAFTING
        .iter()
        .zip(CRAFTING_RECIPE_IDS)
        .filter_map(|(recipe, id)| {
            (!blocked.as_ref().is_some_and(|ids| ids.contains(id)))
                .then_some((GenericRecipe::Vanilla(recipe), Some(*id)))
        })
        .chain(dynamic.iter().filter_map(|recipe| {
            let DynamicRecipe::Crafting(crafting) = recipe else {
                return None;
            };
            Some((GenericRecipe::Dynamic(crafting), recipe.recipe_id()))
        }));
    for (definition, source_id) in recipes {
        let Some(layout) = discovery_layout(definition) else {
            continue;
        };
        if Item::from_registry_key(layout.output).is_none_or(|item| item.id != query.output.id) {
            continue;
        }
        let Some(cells) = discovery_assignment(&layout, query.candidates) else {
            continue;
        };
        let (Some(id), serializer) = recipe_definition(definition) else {
            continue;
        };
        if (!query.excluded_id_suffix.is_empty()
            && source_id.is_some_and(|id| {
                id.split_once(':')
                    .map_or(id, |(_, path)| path)
                    .ends_with(query.excluded_id_suffix)
            }))
            || (!query.excluded_serializer_tag.is_empty()
                && serializer_tag_contains(
                    manager,
                    query.excluded_serializer_tag,
                    serializer,
                    &mut HashSet::new(),
                )?)
        {
            continue;
        }
        let input = CraftingInventory {
            width: layout.width,
            height: layout.height,
            items: RwLock::new(
                cells
                    .iter()
                    .map(|cell| {
                        cell.map_or_else(
                            || ItemStack::EMPTY.clone(),
                            |i| query.candidates[i].stack.clone(),
                        )
                    })
                    .collect(),
            ),
        };
        let Some(result) = discovery_result(&input, provider, &id, serializer, query.output) else {
            continue;
        };
        if provider.recipe_revision() != revision || manager.generation() != datapack_generation {
            return None;
        }
        let mut fields = vec![
            (0, result),
            (1, id.into_bytes()),
            (2, serializer.as_bytes().to_vec()),
            (
                3,
                vec![layout.width, layout.height, u8::from(layout.shaped)],
            ),
        ];
        fields.extend(cells.into_iter().enumerate().filter_map(|(i, candidate)| {
            Some((4 + i as u64, query.candidates[candidate?].bytes.clone()))
        }));
        return Some(fields);
    }
    None
}

unsafe extern "C" fn discover_recipe(
    raw: WorldRef,
    output: Str,
    count: u8,
    candidates: *const Str,
    excluded_serializer_tag: Str,
    excluded_id_suffix: Str,
    out: Sink,
) -> bool {
    if candidates.is_null()
        || !(1..=9).contains(&count)
        || [output, excluded_serializer_tag, excluded_id_suffix]
            .iter()
            .any(|s| s.len > 256)
    {
        return false;
    }
    // SAFETY: world and bounded argument slices are borrowed synchronously.
    let Some(server) = (unsafe { world(raw) }).and_then(|world| world.server.upgrade()) else {
        return false;
    };
    // SAFETY: the caller lends the strings and exactly count stack views for this call.
    let (output, tag, suffix, views) = unsafe {
        (
            output.bytes(),
            excluded_serializer_tag.bytes(),
            excluded_id_suffix.bytes(),
            std::slice::from_raw_parts(candidates, usize::from(count)),
        )
    };
    let (Ok(output), Ok(tag), Ok(suffix)) = (
        std::str::from_utf8(output),
        std::str::from_utf8(tag),
        std::str::from_utf8(suffix),
    ) else {
        return false;
    };
    let Some(output) = Item::from_registry_key(output).filter(|item| item.id != Item::AIR.id)
    else {
        return false;
    };
    let mut decoded: Vec<DiscoveryCandidate> = Vec::new();
    for &view in views {
        let Some(mut stack) = read_stack(view).filter(|stack| !stack.is_empty()) else {
            return false;
        };
        // The caller supplies representative stacks, not an inventory budget.
        stack.item_count = 1;
        if let Some(previous) = decoded
            .iter()
            .find(|candidate| candidate.stack.item.id == stack.item.id)
        {
            // Same item with distinct components has no unambiguous gauge
            // identity. Equivalent duplicate representatives can be collapsed.
            if !previous.stack.are_items_and_components_equal(&stack) {
                return false;
            }
            continue;
        }
        // SAFETY: view was decoded above and its bytes remain live for this call.
        let bytes = unsafe { view.bytes() }.to_vec();
        decoded.push(DiscoveryCandidate { bytes, stack });
    }
    let query = DiscoveryQuery {
        output,
        candidates: &decoded,
        excluded_serializer_tag: tag,
        excluded_id_suffix: suffix,
    };
    let provider = server.recipe_manager.as_ref();
    let manager = &server.datapack_manager;
    let before = placement_versions(Some(provider), Some(manager));
    let Some(fields) = discovery_fields(&query, provider, manager) else {
        return false;
    };
    emit_placement_if_current(
        before,
        placement_versions(Some(provider), Some(manager)),
        fields,
        &out,
    )
}

unsafe extern "C" fn enumerate_recipes(
    raw: WorldRef,
    width: u8,
    height: u8,
    grid: *const Str,
    limit: u16,
    out: Sink,
) -> u16 {
    if limit == 0 || limit > abi::MAX_CRAFTING_CHOICES {
        return 0;
    }
    // SAFETY: the world and every grid element are live for the call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        unsafe { read_grid(width, height, grid) },
    ) else {
        return 0;
    };
    emit_choices(&input, server.recipe_manager.as_ref(), limit, &out)
}

fn emit_choices(
    input: &CraftingInventory,
    provider: &dyn RecipeProvider,
    limit: u16,
    out: &Sink,
) -> u16 {
    let before = placement_versions(Some(provider), None);
    let mut fields = Vec::new();
    let mut count: u16 = 0;
    let mut truncated = false;
    let mut invalid = false;
    for_each_matching_crafting_recipe(input, Some(provider), |recipe, result| {
        if count == limit {
            truncated = true;
            return false;
        }
        let Some(saved) = result.to_item_stack().to_nbt() else {
            invalid = true;
            return false;
        };
        let data = Nbt::from(saved).write_canonical();
        if data.len() > abi::MAX_STACK_BYTES {
            invalid = true;
            return false;
        }
        let (id, serializer) = recipe_definition(recipe);
        let base = u64::from(count) * 3;
        fields.push((base, data.to_vec()));
        if let Some(id) = id {
            fields.push((base + 1, id.into_bytes()));
        }
        fields.push((base + 2, serializer.as_bytes().to_vec()));
        count += 1;
        true
    });
    if invalid
        || !emit_placement_if_current(
            before,
            versions_after_recipe_visit(Some(provider), None),
            fields,
            out,
        )
    {
        return 0;
    }
    count | if truncated { 0x8000 } else { 0 }
}

fn open_crafting_grid(player: &pumpkin_core::entity::player::Player) -> Option<CraftingInventory> {
    let screen = crate::lock(&player.current_screen_handler).clone();
    let screen = crate::lock(&screen);
    let (width, height, grid) =
        if let Some(table) = screen.as_any().downcast_ref::<CraftingTableScreenHandler>() {
            (3, 3, table.crafting_grid())
        } else {
            let inventory = screen.as_any().downcast_ref::<PlayerScreenHandler>()?;
            (2, 2, inventory.crafting_grid())
        };
    if grid.len() != width * height {
        return None;
    }
    Some(CraftingInventory {
        width: width as u8,
        height: height as u8,
        items: RwLock::new(grid),
    })
}

unsafe extern "C" fn menu_context(player: PlayerRef) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};

    // SAFETY: the caller borrows a live player for the synchronous lookup.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return 0;
    };
    let Some(server) = player.world().server.upgrade() else {
        return 0;
    };
    let active = crate::lock(&player.current_screen_handler).clone();
    let mut context = DefaultHasher::new();
    std::ptr::from_ref(player).addr().hash(&mut context);
    std::sync::Arc::as_ptr(&active).addr().hash(&mut context);
    crate::lock(&active).sync_id().hash(&mut context);
    server.recipe_manager.recipe_revision().hash(&mut context);
    context.finish().max(1)
}

unsafe extern "C" fn current_choices(player: PlayerRef, limit: u16, out: Sink) -> u16 {
    if !(1..=abi::MAX_CRAFTING_CHOICES).contains(&limit) {
        return 0;
    }
    // SAFETY: player belongs to the active command callback; no handle escapes.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return 0;
    };
    let Some(input) = open_crafting_grid(player) else {
        return 0;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return 0;
    };
    emit_choices(&input, server.recipe_manager.as_ref(), limit, &out) | 0x4000
}

unsafe extern "C" fn select_recipe(player: PlayerRef, index: u16) -> bool {
    if index >= abi::MAX_CRAFTING_CHOICES {
        return false;
    }
    // SAFETY: the handle is live for this callback.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return false;
    };
    let screen = crate::lock(&player.current_screen_handler).clone();
    let mut screen = crate::lock(&screen);
    let menu = screen.as_any_mut();
    let changed = if menu.is::<CraftingTableScreenHandler>() {
        menu.downcast_mut::<CraftingTableScreenHandler>()
            .is_some_and(|table| table.select_crafting_recipe(usize::from(index)))
    } else {
        menu.downcast_mut::<PlayerScreenHandler>()
            .is_some_and(|inventory| inventory.select_crafting_recipe(usize::from(index)))
    };
    if changed {
        // Send the result produced by the exact selected recipe, without
        // reopening the menu or modifying any player inventory slots.
        screen.send_content_updates();
    }
    changed
}

unsafe extern "C" fn select_recipe_id(player: PlayerRef, menu: u8, recipe: Str) -> bool {
    // SAFETY: both arguments are borrowed for the duration of the call.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return false;
    };
    // SAFETY: the caller lends the recipe identifier for this call.
    let recipe = unsafe { recipe.str() };
    if recipe.is_empty() || recipe.len() > 256 || player.is_spectator() {
        return false;
    }
    let active = crate::lock(&player.current_screen_handler);
    let mut screen = crate::lock(&active);
    if screen.sync_id() != menu {
        return false;
    }
    let screen_type = screen.as_any();
    let changed = if let Some(table) = screen_type.downcast_ref::<CraftingTableScreenHandler>() {
        table.select_crafting_recipe_by_id(recipe)
    } else if let Some(inventory) = screen_type.downcast_ref::<PlayerScreenHandler>() {
        inventory.select_crafting_recipe_by_id(recipe)
    } else {
        drop(screen);
        drop(active);
        return select_machine(player, MachineChoice::Transfer { menu, recipe });
    };
    if changed {
        screen.send_content_updates();
    }
    changed
}

fn opened_machine(
    player: &pumpkin_core::entity::player::Player,
) -> Option<std::sync::Arc<dyn pumpkin_inventory::crafting::recipes::RecipeInputInventory>> {
    let screen = crate::lock(&player.current_screen_handler).clone();
    let screen = crate::lock(&screen);
    let crafter = screen.as_any().downcast_ref::<CrafterScreenHandler>()?;
    (!crafter.is_spectator).then(|| crafter.container.clone())
}

unsafe extern "C" fn current_machine_choices(player: PlayerRef, limit: u16, out: Sink) -> u16 {
    if !(1..=abi::MAX_CRAFTING_CHOICES).contains(&limit) {
        return 0;
    }
    // SAFETY: the handle is live for this callback.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return 0;
    };
    if let Some(choices) = selection::other_machine_choices(player, limit, &out) {
        return choices;
    }
    let Some(container) = opened_machine(player) else {
        return 0;
    };
    let Some(crafter) = container.as_any().downcast_ref::<CrafterBlockEntity>() else {
        return 0;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return 0;
    };
    let inventory = CraftingInventory::new(3, 3);
    for (slot, ingredient) in crafter.ingredient_snapshot().iter().enumerate() {
        inventory.set_stack(slot, ingredient.clone());
    }
    emit_choices(&inventory, server.recipe_manager.as_ref(), limit, &out) | 0x4000
}

unsafe extern "C" fn select_machine_recipe(player: PlayerRef, index: u16) -> bool {
    if index >= abi::MAX_CRAFTING_CHOICES {
        return false;
    }
    // SAFETY: the handle is live for this callback.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return false;
    };
    select_machine(player, MachineChoice::Index(usize::from(index)))
}

#[derive(Clone, Copy, Debug)]
enum MachineChoice<'a> {
    Index(usize),
    Transfer { menu: u8, recipe: &'a str },
}

impl MachineChoice<'_> {
    const fn accepts(self, current: u8) -> bool {
        !matches!(self, Self::Transfer { menu, .. } if menu != current)
    }
}

#[expect(clippy::too_many_lines, reason = "one validated transaction")]
fn select_machine(
    player: &pumpkin_core::entity::player::Player,
    choice: MachineChoice<'_>,
) -> bool {
    if let Some(changed) = selection::select_other_machine(player, choice) {
        return changed;
    }
    let Some(container) = opened_machine(player) else {
        return false;
    };
    let Some(crafter) = container.as_any().downcast_ref::<CrafterBlockEntity>() else {
        return false;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let machine_position = crafter.get_position();
    if world.get_block(&machine_position) != &pumpkin_data::Block::CRAFTER {
        tracing::warn!(
            "polymorph machine selection rejected: not crafter block at {machine_position:?}"
        );
        return false;
    }
    let Some(live_machine) = world.get_block_entity(&machine_position) else {
        tracing::warn!(
            "polymorph machine selection rejected: block entity missing at {machine_position:?}"
        );
        return false;
    };
    if !std::ptr::addr_eq(
        std::ptr::from_ref(live_machine.as_any()),
        std::ptr::from_ref(crafter),
    ) {
        tracing::warn!(
            "polymorph machine selection rejected: stale block entity at {machine_position:?}"
        );
        return false;
    }
    // Keep the current menu fixed throughout validation and application.
    // A disconnect, switch to another Crafter, or menu replacement must not
    // make an old viewer's command mutate an unrelated machine.
    let active = crate::lock(&player.current_screen_handler);
    let mut screen = crate::lock(&active);
    if !choice.accepts(screen.sync_id()) || player.is_spectator() {
        return false;
    }
    let Some(menu) = screen.as_any_mut().downcast_mut::<CrafterScreenHandler>() else {
        tracing::warn!("polymorph machine selection rejected: menu not Crafter");
        return false;
    };
    if menu.is_spectator || !std::sync::Arc::ptr_eq(&menu.container, &container) {
        tracing::warn!("polymorph machine selection rejected: menu container changed or spectator");
        return false;
    }
    let _craft_guard = crafter
        .craft_transaction
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Do not update a detached incarnation after removal/conversion while a
    // stale menu stays open. The position alone is not the machine identity.
    let Some(still_live) = world.get_block_entity(&machine_position) else {
        tracing::warn!("polymorph machine selection rejected: entity removed during selection");
        return false;
    };
    if !std::ptr::addr_eq(
        std::ptr::from_ref(still_live.as_any()),
        std::ptr::from_ref(crafter),
    ) {
        tracing::warn!("polymorph machine selection rejected: entity replaced during selection");
        return false;
    }
    let frozen = crafter.ingredient_snapshot();
    let inventory = CraftingInventory::new(3, 3);
    for (slot, ingredient) in frozen.iter().enumerate() {
        inventory.set_stack(slot, ingredient.clone());
    }
    let revision_before = server.recipe_manager.recipe_revision();
    let mut chosen = None;
    let mut ordinal = 0;
    for_each_matching_crafting_recipe(
        &inventory,
        Some(server.recipe_manager.as_ref()),
        |definition, _| {
            let id = crafting_recipe_identity(definition);
            if match choice {
                MachineChoice::Index(index) => ordinal == index,
                MachineChoice::Transfer { recipe, .. } => id.as_deref() == Some(recipe),
            } {
                chosen = id;
                return false;
            }
            ordinal += 1;
            ordinal < usize::from(abi::MAX_CRAFTING_CHOICES)
        },
    );
    let current_revision = server.recipe_manager.recipe_revision();
    let input_changed = crafter
        .ingredient_snapshot()
        .iter()
        .zip(frozen.iter())
        .any(|(a, b)| a.item_count != b.item_count || !a.are_items_and_components_equal(b));
    if chosen.is_none() || revision_before != current_revision || input_changed {
        tracing::warn!(
            ?choice,
            ordinal,
            ?revision_before,
            ?current_revision,
            input_changed,
            found = chosen.is_some(),
            "polymorph machine selection rejected: recipe no longer matches"
        );
        return false;
    }
    let Some(selected) = chosen else {
        return false;
    };
    crafter.set_selected_recipe(Some(selected.clone()));
    // The same menu is still locked; expose the chosen genuine recipe through
    // its non-interactive preview without dispensing or removing any items.
    menu.refresh_selected_preview(Some(&selected));
    true
}

unsafe extern "C" fn remainder(stack: Str, out: Sink) -> bool {
    let Some(saved) = read_stack(stack)
        .and_then(|stack| stack.crafting_remainder())
        .and_then(|stack| stack.to_nbt())
    else {
        return false;
    };
    let data = Nbt::from(saved).write_canonical();
    // SAFETY: the remainder's bytes live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&data)) };
    true
}

/// Saved stack NBT within the ABI's stack limit.
pub fn saved_stack(stack: &ItemStack) -> Option<Vec<u8>> {
    let data = Nbt::from(stack.to_nbt()?).write_canonical();
    (data.len() <= abi::MAX_STACK_BYTES).then(|| data.to_vec())
}

fn with_stonecutting_snapshot<T>(
    provider: &dyn RecipeProvider,
    take: impl FnOnce() -> T,
) -> Option<T> {
    let before = provider.recipe_revision()?;
    let choices = take();
    (provider.recipe_revision() == Some(before)).then_some(choices)
}

unsafe extern "C" fn stonecutting_results(raw: WorldRef, input: Str, limit: u16, out: Sink) -> u16 {
    if limit == 0 {
        return 0;
    }
    // SAFETY: the caller borrows the world and input stack for this call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        read_stack(input),
    ) else {
        return 0;
    };
    let provider = server.recipe_manager.as_ref();
    // The native lookup reads blocked vanilla and dynamic recipes separately.
    // Do not emit a list gathered from two completed recipe revisions.
    let Some(choices) =
        with_stonecutting_snapshot(provider, || get_stonecutter_recipes(&input, Some(provider)))
    else {
        return 0;
    };
    let mut emitted = 0;
    for choice in choices {
        if emitted == limit {
            break;
        }
        let Some(data) = saved_stack(&choice.assemble()) else {
            continue;
        };
        // SAFETY: the sink is synchronous and the bytes are borrowed for the call.
        unsafe { (out.put)(out.ctx, u64::from(emitted), Str::new(&data)) };
        emitted += 1;
    }
    emitted
}

#[cfg(test)]
#[test]
fn stonecutting_snapshot_rejects_a_replaced_native_catalog() {
    use pumpkin_core::server::recipe::RecipeManager;
    use std::collections::HashSet;

    let provider = RecipeManager::new();
    let input = ItemStack::new(1, &Item::STONE);
    let collect = || get_stonecutter_recipes(&input, Some(&provider));
    assert!(with_stonecutting_snapshot(&provider, collect).is_some_and(|items| !items.is_empty()));
    assert!(
        with_stonecutting_snapshot(&provider, || {
            let choices = collect();
            provider.set_datapack_recipes(Vec::new(), HashSet::new());
            choices
        })
        .is_none()
    );
    assert!(with_stonecutting_snapshot(&provider, collect).is_some_and(|items| !items.is_empty()));
}

unsafe extern "C" fn smithing_result(
    raw: WorldRef,
    template: Str,
    base: Str,
    addition: Str,
    out: Sink,
) -> bool {
    // SAFETY: the caller borrows the world and the three stacks for this call.
    let (Some(server), Some(template), Some(base), Some(addition)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        read_stack(template),
        read_stack(base),
        read_stack(addition),
    ) else {
        return false;
    };
    let provider = server.recipe_manager.as_ref();
    let before = placement_versions(Some(provider), None);
    let Some(data) = pumpkin_inventory::smithing_table_screen_handler::smithing_result(
        &template,
        &base,
        &addition,
        Some(provider),
    )
    .filter(|result| !result.is_empty())
    .and_then(|result| saved_stack(&result)) else {
        return false;
    };
    emit_placement_if_current(
        before,
        versions_after_recipe_visit(Some(provider), None),
        vec![(0, data)],
        &out,
    )
}

fn matches_smithing_role(role: u8, input: Str, provider: &dyn RecipeProvider) -> bool {
    use pumpkin_inventory::smithing_table_screen_handler::{
        is_smithing_addition_item, is_smithing_base_item, is_smithing_template_item,
    };
    let Some(stack) = read_stack(input).filter(|stack| !stack.is_empty()) else {
        return false;
    };
    match role {
        0 => is_smithing_template_item(stack.item, Some(provider)),
        1 => is_smithing_base_item(stack.item, Some(provider)),
        2 => is_smithing_addition_item(stack.item, Some(provider)),
        _ => false,
    }
}

unsafe extern "C" fn smithing_ingredient(raw: WorldRef, role: u8, input: Str) -> bool {
    // SAFETY: the caller borrows the world and saved stack for this call.
    let Some(server) = (unsafe { world(raw) }).and_then(|world| world.server.upgrade()) else {
        return false;
    };
    matches_smithing_role(role, input, server.recipe_manager.as_ref())
}

unsafe extern "C" fn smithing_menu_ingredient(role: u8, input: Str) -> bool {
    crate::native::SERVER
        .get()
        .is_some_and(|server| matches_smithing_role(role, input, server.recipe_manager.as_ref()))
}

const fn cooking_kind(kind: u8) -> Option<pumpkin_data::recipes::CookingRecipeKind> {
    use pumpkin_data::recipes::CookingRecipeKind::{Blasting, Smelting, Smoking};
    Some(match kind {
        0 => Smelting,
        1 => Smoking,
        2 => Blasting,
        _ => return None,
    })
}

fn cooking_at_one_revision<T>(
    provider: &impl RecipeProvider,
    select: impl FnOnce() -> Option<T>,
) -> Option<T> {
    let before = provider.recipe_revision()?;
    let answer = select()?;
    (provider.recipe_revision() == Some(before)).then_some(answer)
}

unsafe extern "C" fn cooking_recipe(raw: WorldRef, kind: u8, input: Str, out: Sink) -> bool {
    // SAFETY: world and stack bytes are borrowed for this synchronous query.
    let (Some(world), Some(kind), Some(input)) =
        (unsafe { world(raw) }, cooking_kind(kind), read_stack(input))
    else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    // XP is looked up separately by recipe id. Never combine the old
    // result/duration with the replacement recipe's XP during a reload.
    let Some((recipe, experience)) =
        cooking_at_one_revision(server.recipe_manager.as_ref(), || {
            let recipe = pumpkin_core::server::recipe::cooking_recipe(world, input.item, kind)?;
            let experience = server.recipe_manager.cooking_experience(&recipe.id)?;
            Some((recipe, experience))
        })
    else {
        return false;
    };
    let Ok(ticks) = u32::try_from(recipe.ticks) else {
        return false;
    };
    if ticks == 0 || !experience.is_finite() || experience < 0.0 || recipe.count == 0 {
        return false;
    }
    let Some(result) = saved_stack(&ItemStack::new(recipe.count, recipe.result)) else {
        return false;
    };
    let fields: [&[u8]; 4] = [
        &result,
        recipe.id.as_bytes(),
        &ticks.to_le_bytes(),
        &experience.to_le_bytes(),
    ];
    for (key, value) in (0..).zip(fields) {
        // SAFETY: sink copies the borrowed value before returning.
        unsafe { (out.put)(out.ctx, key, Str::new(value)) };
    }
    true
}

unsafe extern "C" fn cooking_experience_by_id(raw: WorldRef, key: Str, out: *mut f32) -> bool {
    if key.len == 0 || key.len > 512 {
        return false;
    }
    // SAFETY: the SDK lends the live world, recipe key and output for this call.
    let (Some(world), Ok(id), Some(out)) = (
        unsafe { world(raw) },
        std::str::from_utf8(unsafe { key.bytes() }),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    if !id.contains(':') {
        return false;
    }
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let provider = server.recipe_manager.as_ref();
    let Some(amount) = cooking_at_one_revision(provider, || provider.cooking_experience(id)) else {
        return false;
    };
    if !amount.is_finite() || amount < 0.0 {
        return false;
    }
    *out = amount;
    true
}

unsafe extern "C" fn cooking_fuel(kind: u8, input: Str, out: Sink) -> u32 {
    let (Some(_), Some(stack)) = (cooking_kind(kind), read_stack(input)) else {
        return 0;
    };
    let ticks = u32::from(stack.cooking_fuel_ticks(kind != 0).unwrap_or(0));
    if ticks == 0 {
        return 0;
    }
    if let Some(remainder) = stack.crafting_remainder() {
        let Some(saved) = saved_stack(&remainder) else {
            return 0;
        };
        // SAFETY: sink copies the borrowed bytes synchronously.
        unsafe { (out.put)(out.ctx, 0, Str::new(&saved)) };
    }
    ticks
}

unsafe extern "C" fn anvil(
    raw: PlayerRef,
    base: Str,
    addition: Str,
    rename: bool,
    name: Str,
    pay: bool,
    ctx: *mut std::ffi::c_void,
    callback: abi::AnvilCommitFn,
) -> bool {
    use pumpkin_inventory::{
        SimpleInventory,
        anvil::anvil_screen_handler::{AnvilScreenHandler, validate_name},
        entity_equipment::EntityEquipment,
        player::player_inventory::PlayerInventory,
    };
    use std::sync::{Arc, Mutex, atomic::Ordering};
    // SAFETY: the caller's player handle is borrowed only during this call.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return false;
    };
    if player.is_spectator() {
        return false;
    }
    let Some(base) = read_stack(base).filter(|s| !s.is_empty()) else {
        return false;
    };
    let addition = if addition.len == 0 {
        ItemStack::EMPTY.clone()
    } else {
        let Some(stack) = read_stack(addition).filter(|s| !s.is_empty()) else {
            return false;
        };
        stack
    };
    if base.item_count > base.get_max_stack_size()
        || addition.item_count > addition.get_max_stack_size()
    {
        return false;
    }
    let name = if rename {
        // SAFETY: name is borrowed for this synchronous call.
        let Ok(name) = std::str::from_utf8(unsafe { name.bytes() }) else {
            return false;
        };
        let Some(name) = validate_name(name) else {
            return false;
        };
        Some(name)
    } else if base.has_custom_name() {
        Some(base.get_hover_name())
    } else {
        None
    };
    let base_count = base.item_count;
    let available = addition.item_count;
    let inventory = Arc::new(SimpleInventory::new(3));
    inventory.set_stack(0, base);
    inventory.set_stack(1, addition);
    let trial_player = Arc::new(PlayerInventory::new(
        Arc::new(Mutex::new(EntityEquipment::new())),
        Arc::clone(&player.inventory().equipment_slots),
    ));
    let creative = player.is_creative();
    let mut handler = AnvilScreenHandler::new(0, &trial_player, inventory.clone());
    handler.item_name = name;
    handler.create_result(creative);
    let levels = handler.get_cost();
    let result = inventory.get_stack(2);
    if levels <= 0 || result.is_empty() {
        return false;
    }
    let count = handler.repair_item_count_cost.load(Ordering::Relaxed);
    let addition_count = if count > 0 {
        let Ok(count) = u8::try_from(count) else {
            return false;
        };
        if count > available {
            return false;
        }
        count
    } else if handler.only_renaming.load(Ordering::Relaxed) {
        0
    } else {
        available
    };
    let Some(saved) = saved_stack(&result) else {
        return false;
    };
    let commit = || {
        // SAFETY: result bytes and context remain valid throughout the single callback.
        unsafe { callback(ctx, Str::new(&saved), levels, base_count, addition_count) }.then_some(())
    };
    if pay && !creative {
        player.try_with_experience_debit(levels, commit).is_some()
    } else {
        commit().is_some()
    }
}

pub static CRAFTING: abi::CraftingV1 = abi::CraftingV1 {
    size: size_of::<abi::CraftingV1>(),
    match_recipe,
    remainder,
    enumerate_recipes,
    current_choices,
    select_recipe,
    enable_result_cycle,
    current_machine_choices,
    select_machine_recipe,
    finish_recipe,
    stonecutting_results,
    smithing_result,
    cooking_recipe,
    cooking_fuel,
    anvil,
    match_placement,
    smithing_ingredient,
    match_selected_placement,
    discover_recipe,
    finish_packaged_recipe,
    smithing_menu_ingredient,
    register_native_serializer,
    recipe_catalog: catalog::recipe_catalog,
    register_native_serializer_exact,
    menu_context,
    select_recipe_id,
    register_fallback_serializer,
    cooking_experience_by_id,
    register_paid_recipe: paid::register,
    register_matched_paid_recipe: paid::register_matched,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeRecipeMode {
    Regular,
    ExactRemainders,
    Fallback,
}

pub struct NativeRegistration {
    serializer: String,
    anchor: String,
    callback: abi::CraftingMatchFn,
    mode: NativeRecipeMode,
}

static NATIVE_SERIALIZERS: LazyLock<RwLock<HashMap<String, NativeRegistration>>> =
    LazyLock::new(RwLock::default);

unsafe extern "C" fn register_native_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe { stage_native_serializer(reg, serializer, anchor, callback, NativeRecipeMode::Regular) }
}

unsafe extern "C" fn register_native_serializer_exact(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe {
        stage_native_serializer(
            reg,
            serializer,
            anchor,
            callback,
            NativeRecipeMode::ExactRemainders,
        )
    }
}

unsafe extern "C" fn register_fallback_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
) -> i32 {
    // SAFETY: the registration and both strings are borrowed for the call.
    unsafe {
        stage_native_serializer(
            reg,
            serializer,
            anchor,
            callback,
            NativeRecipeMode::Fallback,
        )
    }
}

unsafe fn stage_native_serializer(
    reg: abi::Reg,
    serializer: Str,
    anchor: Str,
    callback: abi::CraftingMatchFn,
    mode: NativeRecipeMode,
) -> i32 {
    if serializer.len > 256 || anchor.len > 256 {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the caller lends the staging handle and strings for this call.
    let (staging, serializer, anchor) = unsafe {
        (
            crate::native::staging(reg),
            std::str::from_utf8(serializer.bytes()),
            std::str::from_utf8(anchor.bytes()),
        )
    };
    let (Ok(serializer), Ok(anchor)) = (serializer, anchor) else {
        return abi::code::INVALID_DEFINITION;
    };
    let Some((namespace, _)) = serializer.split_once(':') else {
        return abi::code::INVALID_DEFINITION;
    };
    let owns_anchor = anchor
        .split_once(':')
        .is_some_and(|(owner, _)| owner == namespace)
        && crate::content::staged_item(staging, anchor);
    if namespace == "minecraft"
        || !crate::valid_resource_id(serializer)
        || (!anchor.is_empty()
            && (!crate::valid_resource_id(anchor) || !crate::content::known_item(staging, anchor)))
        || (!owns_anchor
            && crate::module(staging.mod_idx).is_none_or(|module| module.id != namespace))
    {
        return abi::code::INVALID_DEFINITION;
    }
    if staging
        .native_crafting
        .iter()
        .any(|entry| entry.serializer == serializer)
        || native_serializer_registered(serializer)
    {
        return abi::code::DUPLICATE_ID;
    }
    staging.native_crafting.push(NativeRegistration {
        serializer: serializer.into(),
        anchor: anchor.into(),
        callback,
        mode,
    });
    abi::code::OK
}

fn native_serializer_registered(serializer: &str) -> bool {
    paid::recipe_registered(serializer) || regular_serializer_registered(serializer)
}

fn regular_serializer_registered(serializer: &str) -> bool {
    NATIVE_SERIALIZERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(serializer)
}

pub fn register_native_serializers(registrations: Vec<NativeRegistration>) {
    if registrations.is_empty() {
        return;
    }
    install_native_matcher();
    let mut serializers = NATIVE_SERIALIZERS
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    for entry in registrations {
        serializers.insert(entry.serializer.clone(), entry);
    }
}

fn install_native_matcher() {
    let _ = pumpkin_inventory::crafting::crafting_screen_handler::set_native_crafting_matcher(
        native_serializer_registered,
        match_native,
    );
}

fn match_native(
    serializer: &str,
    recipe: &str,
    inventory: &dyn RecipeInputInventory,
) -> Option<RecipeResult> {
    let (width, height) = (inventory.get_width(), inventory.get_height());
    if !(1..=usize::from(abi::MAX_CRAFTING_SIDE)).contains(&width)
        || !(1..=usize::from(abi::MAX_CRAFTING_SIDE)).contains(&height)
        || width * height != inventory.size()
    {
        return None;
    }
    if paid::recipe_registered(serializer) {
        return (serializer == recipe)
            .then(|| paid::preview(recipe, inventory))
            .flatten();
    }
    let (anchor, callback, mode) = {
        let serializers = NATIVE_SERIALIZERS
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = serializers.get(serializer)?;
        let anchor = if entry.anchor.is_empty() {
            None
        } else {
            Some(Item::from_registry_key(&entry.anchor)?)
        };
        (anchor, entry.callback, entry.mode)
    };
    if mode == NativeRecipeMode::Fallback && CHECKING_REGULAR_RECIPES.get() {
        return None;
    }
    let grid: Vec<_> = (0..inventory.size())
        .map(|slot| inventory.get_stack(slot))
        .collect();
    if anchor.is_some_and(|item| {
        !grid
            .iter()
            .any(|stack| !stack.is_empty() && stack.item == item)
    }) {
        return None;
    }
    let saved: Vec<_> = grid.iter().map(encode_grid_stack).collect::<Option<_>>()?;
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let mut out = CraftResultSink::new(grid.len());
    // SAFETY: input and output views last through the synchronous callback.
    unsafe {
        callback(
            serializer.into(),
            recipe.into(),
            width as u8,
            height as u8,
            views.as_ptr(),
            out.sink(),
        )
    }
    .then_some(())?;
    let result = out.finish(mode == NativeRecipeMode::ExactRemainders)?;
    if mode == NativeRecipeMode::Fallback {
        let server = crate::native::SERVER.get()?;
        if CHECKING_REGULAR_RECIPES.with(|checking| {
            checking.set(true);
            let found = match_crafting_recipe(inventory, Some(server.recipe_manager.as_ref()));
            checking.set(false);
            found.is_some()
        }) {
            return None;
        }
    }
    Some(result)
}

thread_local! {
    static CHECKING_REGULAR_RECIPES: Cell<bool> = const { Cell::new(false) };
}

fn encode_grid_stack(stack: &ItemStack) -> Option<bytes::Bytes> {
    if stack.is_empty() {
        return Some(bytes::Bytes::new());
    }
    let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some(bytes)
}

struct CraftResultSink {
    output: Option<ItemStack>,
    remainders: Vec<Option<ItemStack>>,
    invalid: bool,
}

impl CraftResultSink {
    fn new(slots: usize) -> Self {
        Self {
            output: None,
            remainders: vec![None; slots],
            invalid: false,
        }
    }

    fn sink(&mut self) -> Sink {
        Sink {
            ctx: std::ptr::from_mut(self).cast(),
            put: collect_craft_result,
        }
    }

    fn finish(mut self, exact_remainders: bool) -> Option<RecipeResult> {
        if self.invalid {
            return None;
        }
        if exact_remainders {
            for remainder in &mut self.remainders {
                // An explicit empty stack suppresses the ingredient's native remainder.
                remainder.get_or_insert_with(|| ItemStack::EMPTY.clone());
            }
        }
        Some(RecipeResult::from_finished_stack(
            self.output?,
            self.remainders,
        ))
    }
}

unsafe extern "C" fn collect_craft_result(ctx: *mut std::ffi::c_void, key: u64, raw: Str) {
    // SAFETY: the host lends this collector for the entire synchronous callback.
    let out = unsafe { &mut *ctx.cast::<CraftResultSink>() };
    if out.invalid {
        return;
    }
    let field = if key == 0 {
        Some(&mut out.output)
    } else {
        usize::try_from(key - 1)
            .ok()
            .and_then(|index| out.remainders.get_mut(index))
    };
    let Some(field) = field.filter(|field| field.is_none()) else {
        out.invalid = true;
        return;
    };
    if raw.len == 0 || raw.len > abi::MAX_STACK_BYTES || raw.ptr.is_null() {
        out.invalid = true;
        return;
    }
    let Some(stack) = read_stack(raw)
        .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
    else {
        out.invalid = true;
        return;
    };
    *field = Some(stack);
}

#[cfg(test)]
#[test]
fn crafting_result_transport_rejects_ambiguous_or_oversized_replacements()
-> Result<(), &'static str> {
    fn put(out: &mut CraftResultSink, key: u64, bytes: Str) {
        let sink = out.sink();
        // SAFETY: the collector is borrowed for this synchronous call.
        unsafe { (sink.put)(sink.ctx, key, bytes) };
    }

    let result = encode_grid_stack(&ItemStack::new(1, &Item::STONE)).ok_or("encode result")?;
    let oversized =
        encode_grid_stack(&ItemStack::new(65, &Item::STONE)).ok_or("encode overstack")?;
    let mut duplicate = CraftResultSink::new(1);
    put(&mut duplicate, 0, Str::new(&result));
    put(&mut duplicate, 0, Str::new(&result));
    assert!(duplicate.finish(false).is_none());

    let mut overstack = CraftResultSink::new(1);
    put(&mut overstack, 0, Str::new(&oversized));
    assert!(overstack.finish(false).is_none());

    let mut unknown = CraftResultSink::new(1);
    put(&mut unknown, 0, Str::new(&result));
    put(&mut unknown, 2, Str::new(&result));
    assert!(unknown.finish(false).is_none());

    for exact in [false, true] {
        let mut valid = CraftResultSink::new(2);
        put(&mut valid, 2, Str::new(&result));
        put(&mut valid, 0, Str::new(&result));
        assert_eq!(
            valid
                .finish(exact)
                .ok_or("valid result")?
                .to_item_stack()
                .item
                .id,
            Item::STONE.id
        );
    }
    Ok(())
}

type Finishers = HashMap<String, abi::CraftingFinishFn>;
static FINISHERS: LazyLock<RwLock<Finishers>> = LazyLock::new(RwLock::default);

pub struct FinisherRegistration {
    id: String,
    callback: abi::CraftingFinishFn,
    packaged: bool,
}

unsafe extern "C" fn finish_recipe(
    reg: abi::Reg,
    recipe: Str,
    callback: abi::CraftingFinishFn,
) -> i32 {
    // SAFETY: the registration and recipe id are borrowed during the mod's register call.
    let (staging, recipe) = unsafe { (crate::native::staging(reg), recipe.str()) };
    stage_finisher(staging, recipe, callback, false)
}

unsafe extern "C" fn finish_packaged_recipe(
    reg: abi::Reg,
    recipe: Str,
    callback: abi::CraftingFinishFn,
) -> i32 {
    // SAFETY: the registration and recipe ID are borrowed for the call.
    let (staging, recipe) = unsafe { (crate::native::staging(reg), recipe.str()) };
    if !staging
        .package
        .is_some_and(|package| has_packaged_recipe(package, recipe))
    {
        return abi::code::INVALID_DEFINITION;
    }
    stage_finisher(staging, recipe, callback, true)
}

fn has_packaged_recipe(package: &crate::mmc_archive::PackageResources, id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    if namespace == "minecraft"
        || !crate::resources::valid_namespace(namespace)
        || !crate::resources::valid_path(path)
    {
        return false;
    }
    match package {
        crate::mmc_archive::PackageResources::Dir(dir) => dir
            .join("data")
            .join(namespace)
            .join("recipe")
            .join(format!("{path}.json"))
            .is_file(),
        crate::mmc_archive::PackageResources::Archive(archive) => {
            archive.has_entry(&format!("data/{namespace}/recipe/{path}.json"))
        }
    }
}

fn stage_finisher(
    staging: &mut crate::Staging<'_>,
    recipe: &str,
    callback: abi::CraftingFinishFn,
    packaged: bool,
) -> i32 {
    if recipe.is_empty()
        || staging
            .crafting_finishers
            .iter()
            .any(|entry| entry.id == recipe)
        || FINISHERS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(recipe)
    {
        return abi::code::DUPLICATE_ID;
    }
    staging.crafting_finishers.push(FinisherRegistration {
        id: recipe.to_owned(),
        callback,
        packaged,
    });
    abi::code::OK
}

/// Commit finishers for recipes in the mod's namespace or its exact packaged files.
pub fn register_finishers(module: &str, finishers: Vec<FinisherRegistration>) {
    if finishers.is_empty() {
        return;
    }
    let _ = pumpkin_inventory::crafting::crafting_screen_handler::set_crafting_finisher(finish);
    let mut table = FINISHERS.write().unwrap_or_else(PoisonError::into_inner);
    for FinisherRegistration {
        id: recipe,
        callback,
        packaged,
    } in finishers
    {
        if packaged
            || recipe
                .split_once(':')
                .is_some_and(|(namespace, _)| namespace == module)
        {
            table.insert(recipe, callback);
        } else {
            tracing::error!(
                "moddedmc: {module} cannot finish recipe {recipe} outside its namespace"
            );
        }
    }
}

/// The engine's crafting finisher: hands a matched recipe to the mod that owns it.
pub fn finish(recipe: &str, grid: &[ItemStack], result: &mut RecipeResult) -> bool {
    let Some(callback) = FINISHERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(recipe)
        .copied()
    else {
        return true;
    };
    let (Some(saved), Some(plain)) = (
        grid.iter()
            .map(encode_grid_stack)
            .collect::<Option<Vec<_>>>(),
        encode_grid_stack(&result.to_item_stack()),
    ) else {
        return false;
    };
    let views: Vec<_> = saved.iter().map(|bytes| Str::new(bytes)).collect();
    let mut out = CraftResultSink::new(grid.len());
    // SAFETY: every borrowed input outlives this synchronous call; the sink copies its output.
    if !unsafe {
        callback(
            Str::new(recipe.as_bytes()),
            views.as_ptr(),
            views.len(),
            Str::new(&plain),
            out.sink(),
        )
    } {
        return false;
    }
    let Some(finished) = out.finish(false) else {
        return false;
    };
    *result = finished;
    true
}

unsafe extern "C" fn enable_result_cycle() -> bool {
    pumpkin_inventory::crafting::crafting_screen_handler::enable_recipe_result_cycling();
    true
}

#[cfg(test)]
#[test]
fn cooking_answer_refuses_output_and_xp_across_native_recipe_revision() {
    use pumpkin_core::server::recipe::RecipeManager;
    use std::collections::HashSet;

    let recipes = RecipeManager::new();
    let original = ("old_output", 120, 5);
    assert_eq!(
        cooking_at_one_revision(&recipes, || Some(original)),
        Some(original)
    );
    assert_eq!(
        cooking_at_one_revision(&recipes, || {
            recipes.set_datapack_recipes(Vec::new(), HashSet::new());
            Some((original.0, original.1, 8))
        }),
        None,
    );
    let updated = ("new_output", 60, 8);
    assert_eq!(
        cooking_at_one_revision(&recipes, || Some(updated)),
        Some(updated)
    );
}

#[cfg(test)]
#[test]
fn placement_sink_remains_empty_after_native_recipe_revision_changes() {
    use pumpkin_core::server::recipe::RecipeManager;
    use std::collections::HashSet;

    unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
        // SAFETY: the test owns the sink's typed Vec and each value is borrowed for this call.
        let fields = unsafe { &mut *ctx.cast::<Vec<(u64, Vec<u8>)>>() };
        // SAFETY: the synchronous host sink keeps this byte slice alive for the call.
        let bytes = unsafe { value.bytes() };
        fields.push((key, bytes.to_vec()));
    }

    let recipes = RecipeManager::new();
    let manager = DatapackManager::new();
    let before = placement_versions(Some(&recipes), Some(&manager));
    let mut fields = Vec::<(u64, Vec<u8>)>::new();
    let sink = Sink {
        ctx: std::ptr::from_mut(&mut fields).cast(),
        put: collect,
    };
    let staged = || vec![(0, vec![1]), (1, vec![2])];
    recipes.set_datapack_recipes(Vec::new(), HashSet::new());
    let after = placement_versions(Some(&recipes), Some(&manager));
    assert!(!emit_placement_if_current(before, after, staged(), &sink));
    assert!(fields.is_empty());
    assert!(emit_placement_if_current(after, after, staged(), &sink));
    assert_eq!(fields, staged());
}

#[test]
fn positioned_vanilla_match_reports_its_source_but_keeps_the_selection_id()
-> Result<(), &'static str> {
    use pumpkin_core::server::recipe::RecipeManager;

    let provider = RecipeManager::new();
    let input = CraftingInventory {
        width: 2,
        height: 1,
        items: RwLock::new(vec![
            ItemStack::new(1, &Item::RED_DYE),
            ItemStack::new(1, &Item::YELLOW_DYE),
        ]),
    };
    let fields = match_crafting_recipe_with(&input, Some(&provider), |recipe, result| {
        assert_eq!(result.to_item_stack().item.id, Item::ORANGE_DYE.id);
        placement_fields(&input, recipe, &result, None)
    })
    .flatten()
    .ok_or("expected a live vanilla orange dye placement")?;
    assert!(
        fields
            .iter()
            .any(|(key, id)| { *key == 1 && id.starts_with(b"moddedmc:generated_crafting/v2/") })
    );
    let source = fields
        .iter()
        .find(|(key, _)| *key == abi::CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY)
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or("missing original vanilla source")?;
    assert_eq!(source, b"minecraft:orange_dye_from_red_yellow");
    provider.set_datapack_recipes(
        Vec::new(),
        HashSet::from(["minecraft:orange_dye_from_red_yellow"]),
    );
    assert!(
        match_crafting_recipe_with(&input, Some(&provider), |recipe, _| vanilla_source_id(
            recipe
        ))
        .flatten()
        .is_none()
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn early_vanilla_recipe_visit_checks_completed_provider_publication() {
    use pumpkin_core::server::recipe::RecipeManager;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct PublishOnRead {
        native: RecipeManager,
        next: AtomicBool,
    }

    impl RecipeProvider for PublishOnRead {
        fn get_dynamic_recipes(&self) -> Arc<[DynamicRecipe]> {
            if self.next.swap(false, Ordering::Relaxed) {
                self.native.set_datapack_recipes(Vec::new(), HashSet::new());
            }
            self.native.get_dynamic_recipes()
        }

        fn recipe_revision(&self) -> Option<u64> {
            self.native.recipe_revision()
        }
    }

    let provider = PublishOnRead {
        native: RecipeManager::new(),
        next: AtomicBool::new(true),
    };
    let before = placement_versions(Some(&provider), None);
    // An early vanilla match has not entered the dynamic catalog yet.
    assert_eq!(placement_versions(Some(&provider), None), before);
    let after = versions_after_recipe_visit(Some(&provider), None);
    assert_ne!(before, after);
    assert_eq!(after, versions_after_recipe_visit(Some(&provider), None));
}
