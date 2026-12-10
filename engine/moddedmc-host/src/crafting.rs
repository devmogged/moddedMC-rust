//! The engine crafting matcher exposed to mods.

mod catalog;
mod selection;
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
    match_crafting_recipe_with(
        &input,
        Some(server.recipe_manager.as_ref()),
        |recipe, result| {
            let Some(saved) = result.to_item_stack().to_nbt() else {
                return false;
            };
            let data = Nbt::from(saved).write_canonical();
            if data.len() > abi::MAX_STACK_BYTES {
                return false;
            }
            let (id, serializer) = recipe_definition(recipe);
            let emit = |key, bytes: &[u8]| {
                // SAFETY: the sink is synchronous and the bytes are borrowed for each call.
                unsafe { (out.put)(out.ctx, key, Str::new(bytes)) };
            };
            emit(0, &data);
            if let Some(id) = &id {
                emit(1, id.as_bytes());
            }
            emit(2, serializer.as_bytes());
            true
        },
    )
    .unwrap_or(false)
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

fn emit_placement(
    input: &CraftingInventory,
    provider: Option<&dyn RecipeProvider>,
    manager: Option<&DatapackManager>,
    out: &Sink,
) -> bool {
    match_crafting_recipe_with(input, provider, |recipe, result| {
        let Some(fields) = placement_fields(input, recipe, &result, manager) else {
            return false;
        };
        emit_placement_fields(fields, out);
        true
    })
    .unwrap_or(false)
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
    emit_placement_fields(fields, out);
    true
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
    let Some(fields) = discovery_fields(
        &query,
        server.recipe_manager.as_ref(),
        &server.datapack_manager,
    ) else {
        return false;
    };
    emit_placement_fields(fields, &out);
    true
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
    let mut emitted: u16 = 0;
    let mut truncated = false;
    let mut invalid = false;
    for_each_matching_crafting_recipe(input, Some(provider), |recipe, result| {
        if emitted == limit {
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
        let base = u64::from(emitted) * 3;
        // SAFETY: `put` is synchronous and borrows all arguments for this call.
        unsafe { (out.put)(out.ctx, base, Str::new(&data)) };
        if let Some(id) = &id {
            // SAFETY: as above.
            unsafe { (out.put)(out.ctx, base + 1, Str::from(id.as_str())) };
        }
        // SAFETY: as above.
        unsafe { (out.put)(out.ctx, base + 2, Str::from(serializer)) };
        emitted += 1;
        true
    });
    if invalid {
        0
    } else {
        emitted | if truncated { 0x8000 } else { 0 }
    }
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
    let changed = screen_type
        .downcast_ref::<CraftingTableScreenHandler>()
        .map_or_else(
            || {
                screen_type
                    .downcast_ref::<PlayerScreenHandler>()
                    .is_some_and(|inventory| inventory.select_crafting_recipe_by_id(recipe))
            },
            |table| table.select_crafting_recipe_by_id(recipe),
        );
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

#[expect(clippy::too_many_lines, reason = "one validated transaction")]
unsafe extern "C" fn select_machine_recipe(player: PlayerRef, index: u16) -> bool {
    if index >= abi::MAX_CRAFTING_CHOICES {
        return false;
    }
    // SAFETY: the handle is live for this callback.
    let Some(player) = (unsafe { crate::native::player(player) }) else {
        return false;
    };
    if let Some(changed) = selection::select_other_machine(player, usize::from(index)) {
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
    let screen = crate::lock(&player.current_screen_handler).clone();
    let mut screen = crate::lock(&screen);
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
            if ordinal == usize::from(index) {
                chosen = crafting_recipe_identity(definition);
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
            ?index,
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
fn saved_stack(stack: &ItemStack) -> Option<Vec<u8>> {
    let data = Nbt::from(stack.to_nbt()?).write_canonical();
    (data.len() <= abi::MAX_STACK_BYTES).then(|| data.to_vec())
}

unsafe extern "C" fn stonecutting_results(raw: WorldRef, input: Str, limit: u16, out: Sink) -> u16 {
    // SAFETY: the caller borrows the world and input stack for this call.
    let (Some(server), Some(input)) = (
        unsafe { world(raw) }.and_then(|world| world.server.upgrade()),
        read_stack(input),
    ) else {
        return 0;
    };
    let mut emitted = 0;
    for choice in get_stonecutter_recipes(&input, Some(server.recipe_manager.as_ref())) {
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
    let Some(data) = pumpkin_inventory::smithing_table_screen_handler::smithing_result(
        &template,
        &base,
        &addition,
        Some(server.recipe_manager.as_ref()),
    )
    .filter(|result| !result.is_empty())
    .and_then(|result| saved_stack(&result)) else {
        return false;
    };
    // SAFETY: the sink is synchronous and the bytes are borrowed for the call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&data)) };
    true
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
    let Some(recipe) = pumpkin_core::server::recipe::cooking_recipe(world, input.item, kind) else {
        return false;
    };
    let Some(experience) = server.recipe_manager.cooking_experience(&recipe.id) else {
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
    NATIVE_SERIALIZERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(serializer)
}

pub fn register_native_serializers(registrations: Vec<NativeRegistration>) {
    if registrations.is_empty() {
        return;
    }
    let _ = pumpkin_inventory::crafting::crafting_screen_handler::set_native_crafting_matcher(
        native_serializer_registered,
        match_native,
    );
    let mut serializers = NATIVE_SERIALIZERS
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    for entry in registrations {
        serializers.insert(entry.serializer.clone(), entry);
    }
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
    let mut out = crate::native::Returned::new();
    // SAFETY: input and output views last through the synchronous callback.
    unsafe {
        callback(
            serializer.into(),
            recipe.into(),
            width as u8,
            height as u8,
            views.as_ptr(),
            crate::native::sink(&mut out),
        )
    }
    .then_some(())?;
    let result = decode_finished(out, grid.len(), mode == NativeRecipeMode::ExactRemainders)?;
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

fn decode_finished(
    out: crate::native::Returned,
    len: usize,
    exact_remainders: bool,
) -> Option<RecipeResult> {
    let mut finished = None;
    let mut remainders = vec![None; len];
    for (key, raw) in out {
        let target = if key == 0 {
            &mut finished
        } else {
            remainders.get_mut(usize::try_from(key - 1).ok()?)?
        };
        let stack = read_stack(Str::new(&raw))?;
        if target.is_some() || stack.is_empty() || stack.item_count > stack.get_max_stack_size() {
            return None;
        }
        *target = Some(stack);
    }
    if exact_remainders {
        for remainder in &mut remainders {
            // An explicit empty stack suppresses the ingredient's native remainder.
            remainder.get_or_insert_with(|| ItemStack::EMPTY.clone());
        }
    }
    Some(RecipeResult::from_finished_stack(finished?, remainders))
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

fn has_packaged_recipe(package: &std::path::Path, id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    namespace != "minecraft"
        && crate::resources::valid_namespace(namespace)
        && crate::resources::valid_path(path)
        && package
            .join("data")
            .join(namespace)
            .join("recipe")
            .join(format!("{path}.json"))
            .is_file()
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
    let mut out = crate::native::Returned::new();
    // SAFETY: every borrowed input outlives this synchronous call; the sink copies its output.
    if !unsafe {
        callback(
            Str::new(recipe.as_bytes()),
            views.as_ptr(),
            views.len(),
            Str::new(&plain),
            crate::native::sink(&mut out),
        )
    } {
        return false;
    }
    let mut finished = None;
    let mut remainders = vec![None; grid.len()];
    for (key, bytes) in out {
        let stack = read_stack(Str::new(&bytes));
        match key {
            0 => finished = stack,
            slot => match remainders.get_mut(usize::try_from(slot - 1).unwrap_or(usize::MAX)) {
                Some(entry) if stack.is_some() => *entry = stack,
                _ => return false,
            },
        }
    }
    let Some(finished) = finished.filter(|stack| !stack.is_empty()) else {
        return false;
    };
    *result = RecipeResult::from_finished_stack(finished, remainders);
    true
}

unsafe extern "C" fn enable_result_cycle() -> bool {
    pumpkin_inventory::crafting::crafting_screen_handler::enable_recipe_result_cycling();
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod placement_tests {
    use super::*;
    use pumpkin_data::recipes::RecipeCategoryTypes;
    use pumpkin_protocol::codec::recipe::{DynamicRecipe, OwnedRecipeResult};

    #[test]
    fn native_recipe_results_keep_positioned_remainders_and_reject_duplicate_outputs() {
        let output = saved_stack(&ItemStack::new(1, &Item::PAPER)).unwrap();
        let bowl = saved_stack(&ItemStack::new(1, &Item::BOWL)).unwrap();
        let matched =
            decode_finished(vec![(0, output.clone()), (4, bowl.clone())], 4, false).unwrap();
        assert_eq!(matched.to_item_stack().item, &Item::PAPER);
        let stick = ItemStack::new(1, &Item::STICK);
        assert!(matched.remaining_item_for_slot(0, &stick).is_none());
        assert_eq!(
            matched.remaining_item_for_slot(3, &stick).unwrap().item,
            &Item::BOWL
        );
        assert!(
            decode_finished(vec![(0, output.clone()), (0, output.clone())], 4, false).is_none()
        );
        assert!(decode_finished(vec![(0, output), (5, bowl)], 4, false).is_none());
    }

    #[test]
    fn exact_native_remainders_suppress_default_container_items() {
        let output = saved_stack(&ItemStack::new(1, &Item::PAPER)).unwrap();
        let bucket = ItemStack::new(1, &Item::WATER_BUCKET);
        let inherited = decode_finished(vec![(0, output.clone())], 1, false).unwrap();
        let exact = decode_finished(vec![(0, output)], 1, true).unwrap();
        assert_eq!(
            inherited.remaining_item_for_slot(0, &bucket).unwrap().item,
            &Item::BUCKET
        );
        assert!(
            exact
                .remaining_item_for_slot(0, &bucket)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn packaged_finishers_require_an_exact_non_vanilla_recipe() -> std::io::Result<()> {
        let package = std::env::temp_dir().join(format!("mmc-recipe-{}", uuid::Uuid::new_v4()));
        let recipes = package.join("data/storage/recipe/upgrade");
        let vanilla = package.join("data/minecraft/recipe");
        std::fs::create_dir_all(&recipes)?;
        std::fs::create_dir_all(&vanilla)?;
        std::fs::write(recipes.join("copper.json"), b"{}")?;
        std::fs::write(vanilla.join("copper.json"), b"{}")?;
        let accepted = has_packaged_recipe(&package, "storage:upgrade/copper");
        let rejected = [
            "minecraft:copper",
            "storage:upgrade/iron",
            "storage:upgrade/../upgrade/copper",
            "storage:upgrade/copper.json",
        ]
        .into_iter()
        .all(|id| !has_packaged_recipe(&package, id));
        std::fs::remove_dir_all(&package)?;
        assert!(accepted && rejected);
        Ok(())
    }

    struct Provider(OwnedCraftingRecipe);

    impl RecipeProvider for Provider {
        fn get_dynamic_recipes(&self) -> std::sync::Arc<[DynamicRecipe]> {
            std::sync::Arc::from([DynamicRecipe::Crafting(self.0.clone())])
        }
    }

    fn grid(entries: &[(usize, &'static Item)]) -> CraftingInventory {
        let mut items = vec![ItemStack::EMPTY.clone(); 9];
        for &(index, item) in entries {
            items[index] = ItemStack::new(1, item);
        }
        CraftingInventory {
            width: 3,
            height: 3,
            items: RwLock::new(items),
        }
    }

    fn query(
        input: &CraftingInventory,
        provider: Option<&dyn RecipeProvider>,
    ) -> (bool, crate::native::Returned) {
        let mut out = Vec::new();
        let found = emit_placement(input, provider, None, &crate::native::sink(&mut out));
        (found, out)
    }

    fn values(out: &crate::native::Returned, key: u64) -> Vec<&str> {
        out.iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, bytes)| std::str::from_utf8(bytes).unwrap())
            .collect()
    }

    fn output() -> OwnedRecipeResult {
        OwnedRecipeResult {
            item_id: "minecraft:gold_ingot".into(),
            count: 1,
        }
    }

    #[test]
    fn discovery_preserves_shaped_holes_and_candidate_bytes() {
        let provider = Provider(OwnedCraftingRecipe::Shaped {
            recipe_id: Some("test:discovery".into()),
            exclusions: vec![],
            category: RecipeCategoryTypes::Misc,
            group: None,
            show_notification: false,
            pattern: vec!["A ".into(), " B".into()],
            key: vec![
                (
                    'A',
                    OwnedRecipeIngredient::Simple("minecraft:diamond".into()),
                ),
                (
                    'B',
                    OwnedRecipeIngredient::Simple("minecraft:milk_bucket".into()),
                ),
            ],
            result: output(),
        });
        let candidate = |item| {
            let stack = ItemStack::new(1, item);
            DiscoveryCandidate {
                bytes: saved_stack(&stack).unwrap(),
                stack,
            }
        };
        let candidates = [candidate(&Item::DIAMOND), candidate(&Item::MILK_BUCKET)];
        let manager = DatapackManager::new();
        let mut query = DiscoveryQuery {
            output: &Item::GOLD_INGOT,
            candidates: &candidates,
            excluded_serializer_tag: "",
            excluded_id_suffix: "",
        };
        let fields = discovery_fields(&query, &provider, &manager).unwrap();
        assert_eq!(values(&fields, 1), ["test:discovery"]);
        assert_eq!(fields.iter().find(|(k, _)| *k == 3).unwrap().1, [2, 2, 1]);
        assert_eq!(
            fields.iter().find(|(k, _)| *k == 4).unwrap().1,
            candidates[0].bytes
        );
        assert_eq!(
            fields.iter().find(|(k, _)| *k == 7).unwrap().1,
            candidates[1].bytes
        );
        assert!(!fields.iter().any(|(k, _)| [5, 6].contains(k)));
        query.excluded_id_suffix = "discovery";
        assert!(discovery_fields(&query, &provider, &manager).is_none());
        query.excluded_id_suffix = "";
        query.candidates = &candidates[..1];
        assert!(discovery_fields(&query, &provider, &manager).is_none());
    }

    #[test]
    fn smithing_roles_follow_live_recipe_provider() {
        use pumpkin_inventory::smithing_table_screen_handler::smithing_result;
        use pumpkin_protocol::codec::recipe::OwnedSmithingTransformRecipe;

        struct SmithingProvider(Vec<DynamicRecipe>);
        impl RecipeProvider for SmithingProvider {
            fn get_dynamic_recipes(&self) -> std::sync::Arc<[DynamicRecipe]> {
                std::sync::Arc::from(self.0.clone())
            }
        }
        let ingredient = |id: &str| OwnedRecipeIngredient::Simple(id.into());
        let mut provider = SmithingProvider(vec![DynamicRecipe::SmithingTransform(
            OwnedSmithingTransformRecipe {
                recipe_id: "test:smithing".into(),
                template: ingredient("minecraft:paper"),
                base: ingredient("minecraft:stick"),
                addition: ingredient("minecraft:bowl"),
                result: output(),
            },
        )]);
        let template = ItemStack::new(1, &Item::PAPER);
        let base = ItemStack::new(1, &Item::STICK);
        let addition = ItemStack::new(1, &Item::BOWL);
        let matches = |role, stack: &ItemStack, provider: &SmithingProvider| {
            matches_smithing_role(role, Str::new(&saved_stack(stack).unwrap()), provider)
        };
        assert!(matches(0, &template, &provider));
        assert!(matches(1, &base, &provider));
        assert!(matches(2, &addition, &provider));
        assert!(!matches(0, &base, &provider));
        assert!(!matches(1, &addition, &provider));
        assert!(!matches(2, &template, &provider));
        assert!(!matches(3, &template, &provider));
        assert!(!matches_smithing_role(0, Str::new(&[]), &provider));
        assert_eq!(
            smithing_result(&template, &base, &addition, Some(&provider))
                .unwrap()
                .item
                .id,
            Item::GOLD_INGOT.id
        );
        provider.0.clear();
        assert!(!matches(0, &template, &provider));
        assert!(!matches(1, &base, &provider));
        assert!(!matches(2, &addition, &provider));
        assert!(matches(
            0,
            &ItemStack::new(1, &Item::NETHERITE_UPGRADE_SMITHING_TEMPLATE),
            &provider
        ));
    }

    #[test]
    fn offset_shaped_alternatives_and_remainders() {
        let provider = Provider(OwnedCraftingRecipe::Shaped {
            recipe_id: Some("test:offset".into()),
            exclusions: vec![],
            category: RecipeCategoryTypes::Misc,
            group: None,
            show_notification: false,
            pattern: vec!["AB".into()],
            key: vec![
                (
                    'A',
                    OwnedRecipeIngredient::OneOf(vec![
                        "minecraft:emerald".into(),
                        "minecraft:diamond".into(),
                    ]),
                ),
                (
                    'B',
                    OwnedRecipeIngredient::Simple("minecraft:milk_bucket".into()),
                ),
            ],
            result: output(),
        });
        let (found, out) = query(
            &grid(&[(4, &Item::DIAMOND), (5, &Item::MILK_BUCKET)]),
            Some(&provider),
        );
        assert!(found);
        assert_eq!(values(&out, 1), ["test:offset"]);
        assert_eq!(values(&out, 11), ["minecraft:emerald", "minecraft:diamond"]);
        assert_eq!(values(&out, 13), ["minecraft:milk_bucket"]);
        let remainder = out.iter().find(|(key, _)| *key == 14).unwrap();
        assert_eq!(
            read_stack(Str::new(&remainder.1)).unwrap().item.id,
            Item::BUCKET.id
        );
        assert!(
            !out.iter()
                .any(|(key, _)| *key >= 3 && ![11, 13, 14].contains(key))
        );
    }

    #[test]
    fn mirrored_vanilla_axe_preserves_original_slots() {
        let (found, out) = query(
            &grid(&[
                (1, &Item::IRON_INGOT),
                (2, &Item::IRON_INGOT),
                (4, &Item::STICK),
                (5, &Item::IRON_INGOT),
                (7, &Item::STICK),
            ]),
            None,
        );
        assert!(found);
        let result = out.iter().find(|(key, _)| *key == 0).unwrap();
        assert_eq!(
            read_stack(Str::new(&result.1)).unwrap().item.id,
            Item::IRON_AXE.id
        );
        for (slot, id) in [
            (1, "minecraft:iron_ingot"),
            (2, "minecraft:iron_ingot"),
            (4, "minecraft:stick"),
            (5, "minecraft:iron_ingot"),
            (7, "minecraft:stick"),
        ] {
            assert_eq!(values(&out, 3 + 2 * slot), [id]);
        }
        assert_eq!(out.iter().filter(|(key, _)| *key >= 3).count(), 5);
    }

    #[test]
    fn shapeless_uses_each_ingredient_once_in_grid_order() {
        let provider = Provider(OwnedCraftingRecipe::Shapeless {
            recipe_id: Some("test:shapeless".into()),
            exclusions: vec![],
            category: RecipeCategoryTypes::Misc,
            group: None,
            ingredients: vec![
                OwnedRecipeIngredient::OneOf(vec![
                    "minecraft:emerald".into(),
                    "minecraft:diamond".into(),
                ]),
                OwnedRecipeIngredient::Simple("minecraft:diamond".into()),
                OwnedRecipeIngredient::Simple("minecraft:milk_bucket".into()),
            ],
            result: output(),
        });
        let (found, out) = query(
            &grid(&[
                (1, &Item::EMERALD),
                (3, &Item::MILK_BUCKET),
                (8, &Item::DIAMOND),
            ]),
            Some(&provider),
        );
        assert!(found);
        assert_eq!(values(&out, 1), ["test:shapeless"]);
        assert_eq!(values(&out, 5), ["minecraft:emerald", "minecraft:diamond"]);
        assert_eq!(values(&out, 9), ["minecraft:milk_bucket"]);
        assert_eq!(values(&out, 19), ["minecraft:diamond"]);
        assert!(out.iter().any(|(key, _)| *key == 10));
    }

    #[test]
    fn no_match_emits_nothing() {
        let (found, out) = query(&grid(&[]), None);
        assert!(!found);
        assert!(out.is_empty());
        let (found, out) = query(&grid(&[(4, &Item::BEDROCK), (8, &Item::BEDROCK)]), None);
        assert!(!found);
        assert!(out.is_empty());
    }

    #[test]
    fn selected_placement_resolves_conflicts_and_rejects_stale_or_duplicate_identity() {
        struct Conflicts(Vec<OwnedCraftingRecipe>);
        impl RecipeProvider for Conflicts {
            fn get_dynamic_recipes(&self) -> std::sync::Arc<[DynamicRecipe]> {
                self.0
                    .iter()
                    .cloned()
                    .map(DynamicRecipe::Crafting)
                    .collect()
            }
        }
        let recipe = |id: &str, alternative: &str| OwnedCraftingRecipe::Shapeless {
            recipe_id: Some(id.into()),
            exclusions: vec![],
            category: RecipeCategoryTypes::Misc,
            group: None,
            ingredients: vec![
                OwnedRecipeIngredient::OneOf(vec!["minecraft:diamond".into(), alternative.into()]),
                OwnedRecipeIngredient::Simple("minecraft:milk_bucket".into()),
            ],
            result: output(),
        };
        let first = recipe("test:first", "minecraft:emerald");
        let selected = recipe("test:selected", "minecraft:coal");
        let mut provider = Conflicts(vec![first, selected.clone()]);
        let input = grid(&[(4, &Item::DIAMOND), (8, &Item::MILK_BUCKET)]);
        let (found, default) = query(&input, Some(&provider));
        assert!(found);
        assert_eq!(values(&default, 1), ["test:first"]);
        let mut choices = Vec::new();
        assert_eq!(
            emit_choices(&input, &provider, 64, &crate::native::sink(&mut choices)),
            2
        );
        let result = &choices.iter().find(|(key, _)| *key == 3).unwrap().1;
        let lookup = |provider: &Conflicts, id, serializer, result| {
            let mut out = Vec::new();
            let found = emit_selected_placement(
                &input,
                Some(provider),
                None,
                &SelectedRecipe {
                    id,
                    serializer,
                    result,
                },
                &crate::native::sink(&mut out),
            );
            (found, out)
        };
        let serializer = "minecraft:crafting_shapeless";
        let (found, out) = lookup(&provider, "test:selected", serializer, result);
        assert!(found);
        assert_eq!(values(&out, 1), ["test:selected"]);
        assert_eq!(values(&out, 11), ["minecraft:diamond", "minecraft:coal"]);
        let remainder = out.iter().find(|(key, _)| *key == 20).unwrap();
        assert_eq!(
            read_stack(Str::new(&remainder.1)).unwrap().item.id,
            Item::BUCKET.id
        );
        for (id, kind, saved) in [
            ("test:missing", serializer, result.as_slice()),
            (
                "test:selected",
                "minecraft:crafting_shaped",
                result.as_slice(),
            ),
            ("test:selected", serializer, &[1u8][..]),
        ] {
            let (found, out) = lookup(&provider, id, kind, saved);
            assert!(!found && out.is_empty());
        }
        provider.0.push(selected);
        let (found, out) = lookup(&provider, "test:selected", serializer, result);
        assert!(!found && out.is_empty());
        provider.0.truncate(1);
        let (found, out) = lookup(&provider, "test:selected", serializer, result);
        assert!(!found && out.is_empty());
    }
}
