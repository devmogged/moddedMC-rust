//! Read-only snapshots of the active fixed-input recipe catalog.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use moddedmc_api::abi::{
    RECIPE_CATALOG_ORDER_MAX_BYTES, RECIPE_CATALOG_ORDER_MAX_ID_BYTES,
    RECIPE_CATALOG_ORDER_MAX_MEMBERS, RECIPE_CATALOG_ORDERED_SOURCE_KEY, RECIPE_CATALOG_OUTPUT_KEY,
    Sink, Str,
};
use pumpkin_core::data::datapack::DatapackManager;
use pumpkin_data::item::Item;
use pumpkin_data::recipes::{
    CRAFTING_RECIPE_IDS, CookingRecipeType, RECIPES_COOKING, RECIPES_CRAFTING,
    RecipeIngredientTypes,
};
use pumpkin_data::tag::get_item_tag_definition;
use pumpkin_inventory::{
    crafting::recipe_provider::{GenericRecipe, IngredientRef, RecipeProvider},
    smithing_table_screen_handler::{SmithingDefinition, smithing_definitions},
};
use pumpkin_protocol::codec::recipe::{
    DynamicRecipe, OwnedCookingRecipeType, OwnedRecipeIngredient,
};

use super::{alternatives, discovery_layout, vanilla_source_id};

// Resolve actual direct tag declarations and merged operations in registry order.
// As with the native tag loader, unknown optional items are not members. Unlike
// legacy catalog membership, never append an unordered generated fallback.
type TagOrders = HashMap<String, Option<Vec<String>>>;
const MAX_TAG_PROOF_STEPS: usize = 16_384;

fn ordered_tag_members(
    manager: &DatapackManager,
    tag: &str,
    cache: &mut TagOrders,
    active: &mut HashSet<String>,
    depth: u8,
    remaining: &mut usize,
) -> Option<Vec<String>> {
    *remaining = remaining.checked_sub(1)?;
    if depth > 32 {
        return None;
    }
    let tag = tag.trim_start_matches('#');
    let tag = if tag.contains(':') {
        tag.to_owned()
    } else {
        format!("minecraft:{tag}")
    };
    if active.contains(&tag) {
        return None;
    }
    if depth == 0
        && let Some(known) = cache.get(&tag)
    {
        return known.clone();
    }
    active.insert(tag.clone());
    let loaded = manager.get_tag("item", &tag);
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let result = {
        let mut apply = |value: &str, remove: bool| -> Option<()> {
            *remaining = remaining.checked_sub(1)?;
            let members = if let Some(nested) = value.strip_prefix('#') {
                ordered_tag_members(manager, nested, cache, active, depth + 1, remaining)?
            } else {
                Item::from_registry_key(value)
                    .map(|item| item.identifier().into_owned())
                    .into_iter()
                    .collect()
            };
            if remove {
                for member in members {
                    if seen.remove(&member) {
                        ids.retain(|id| id != &member);
                    }
                }
            } else {
                for member in members {
                    if seen.insert(member.clone()) {
                        if ids.len() == RECIPE_CATALOG_ORDER_MAX_MEMBERS {
                            return None;
                        }
                        ids.push(member);
                    }
                }
            }
            Some(())
        };
        (|| {
            if !loaded.as_ref().is_some_and(|entry| entry.replace) {
                for value in get_item_tag_definition(&tag) {
                    apply(value, false)?;
                }
            }
            if let Some(entry) = &loaded {
                for (value, remove) in entry.operations() {
                    apply(value, remove)?;
                }
            }
            Some(())
        })()
    };
    active.remove(&tag);
    let result = result.map(|()| ids);
    // Only root results are memoized: a nested depth or work limit is
    // not authority for the same tag encountered independently.
    if depth == 0 && cache.len() < RECIPE_CATALOG_ORDER_MAX_MEMBERS {
        cache.insert(tag, result.clone());
    }
    result
}

fn plain_order<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<Vec<String>> {
    ids.into_iter()
        .map(|id| Item::from_registry_key(id).map(|item| item.identifier().into_owned()))
        .collect()
}

fn ordered_catalog_items(
    ingredient: IngredientRef<'_>,
    manager: &DatapackManager,
    members: &[String],
    cache: &mut TagOrders,
) -> Option<Vec<String>> {
    let mut tag_order = |tag: &str| {
        let mut remaining = MAX_TAG_PROOF_STEPS;
        ordered_tag_members(manager, tag, cache, &mut HashSet::new(), 0, &mut remaining)
    };
    let ordered = match ingredient {
        IngredientRef::Vanilla(RecipeIngredientTypes::Simple(id)) => plain_order([*id])?,
        IngredientRef::Dynamic(OwnedRecipeIngredient::Simple(id)) => plain_order([id.as_ref()])?,
        IngredientRef::Vanilla(RecipeIngredientTypes::OneOf(ids)) => {
            plain_order(ids.iter().copied())?
        }
        IngredientRef::Dynamic(OwnedRecipeIngredient::OneOf(ids)) => {
            plain_order(ids.iter().map(AsRef::as_ref))?
        }
        IngredientRef::Vanilla(RecipeIngredientTypes::Tagged(tag)) => tag_order(tag)?,
        IngredientRef::Dynamic(OwnedRecipeIngredient::Tagged(tag)) => tag_order(tag)?,
    };
    if ordered.is_empty()
        || ordered.len() > RECIPE_CATALOG_ORDER_MAX_MEMBERS
        || ordered
            .iter()
            .any(|id| id.len() > RECIPE_CATALOG_ORDER_MAX_ID_BYTES || !crate::valid_resource_id(id))
    {
        return None;
    }
    // An ordered claim is useful only if it covers exactly the native matching
    // membership in the unchanged legacy catalog. Ambiguous overlapping direct
    // alternatives or an incomplete raw tag definition cannot prove order.
    let mut sorted = ordered.clone();
    sorted.sort_unstable();
    (sorted == members && !sorted.windows(2).any(|pair| pair[0] == pair[1])).then_some(ordered)
}

fn append_ordered_cell(bytes: &mut Vec<u8>, order: Option<&[String]>) -> bool {
    let size = 2 + order.map_or(0, |items| {
        items.iter().map(|id| 2 + id.len()).sum::<usize>()
    });
    if bytes.len() + size > RECIPE_CATALOG_ORDER_MAX_BYTES {
        return false;
    }
    let Some(order) = order else {
        bytes.extend_from_slice(&u16::MAX.to_le_bytes());
        return true;
    };
    bytes.extend_from_slice(&(order.len() as u16).to_le_bytes());
    for id in order {
        bytes.extend_from_slice(&(id.len() as u16).to_le_bytes());
        bytes.extend_from_slice(id.as_bytes());
    }
    true
}

struct RecipeCatalog<'a> {
    out: Sink,
    datapacks: &'a DatapackManager,
    tag_orders: RefCell<TagOrders>,
}

impl RecipeCatalog<'_> {
    fn emit(
        &self,
        id: &str,
        kind: u8,
        shape: (u8, u8),
        cells: &[Option<IngredientRef<'_>>],
        source: Option<u8>,
    ) {
        let mut proof = source.map(|origin| vec![1, origin, cells.len() as u8]);
        let mut header = Vec::with_capacity(4 + id.len());
        header.extend_from_slice(&[kind, shape.0, shape.1, cells.len() as u8]);
        header.extend_from_slice(id.as_bytes());
        // SAFETY: the host calls the sink synchronously with borrowed bytes.
        unsafe { (self.out.put)(self.out.ctx, 0, Str::new(&header)) };
        for (index, cell) in cells.iter().enumerate() {
            let key = index as u64 + 1;
            if let Some(ingredient) = cell {
                let mut items = alternatives(*ingredient, Some(self.datapacks));
                items.sort_unstable();
                if let Some(bytes) = &mut proof {
                    let ordered = ordered_catalog_items(
                        *ingredient,
                        self.datapacks,
                        &items,
                        &mut self.tag_orders.borrow_mut(),
                    );
                    if !append_ordered_cell(bytes, ordered.as_deref()) {
                        proof = None;
                    }
                }
                for item in items {
                    // SAFETY: the item string is borrowed for this call.
                    unsafe { (self.out.put)(self.out.ctx, key, Str::from(item.as_str())) };
                }
            } else {
                // SAFETY: an empty value marks an empty cell.
                unsafe { (self.out.put)(self.out.ctx, key, Str::EMPTY) };
                if let Some(bytes) = &mut proof
                    && !append_ordered_cell(bytes, Some(&[]))
                {
                    proof = None;
                }
            }
        }
        if let Some(bytes) = proof {
            // SAFETY: old sinks ignore the optional nonlegacy key; bytes are live for the call.
            unsafe {
                (self.out.put)(
                    self.out.ctx,
                    RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                    Str::new(&bytes),
                );
            }
        }
    }

    fn crafting(&self, id: &str, recipe: GenericRecipe<'_>) {
        if let Some(mut layout) = discovery_layout(recipe) {
            let shape = if layout.shaped {
                (layout.width, layout.height)
            } else {
                layout.ingredients.retain(Option::is_some);
                (0, 0)
            };
            let output = Item::from_registry_key(layout.output).map(Item::identifier);
            let origin = if output.is_none() || id.len() > 256 || !crate::valid_resource_id(id) {
                None
            } else {
                match recipe {
                    GenericRecipe::Vanilla(_) if vanilla_source_id(recipe) == Some(id) => Some(0),
                    GenericRecipe::Dynamic(_)
                        if !id.starts_with("moddedmc:generated_crafting/") =>
                    {
                        Some(1)
                    }
                    _ => None,
                }
            };
            self.emit(id, 0, shape, &layout.ingredients, origin);
            if let Some(output) = output {
                // SAFETY: the output ID is borrowed for this synchronous sink call.
                unsafe {
                    (self.out.put)(
                        self.out.ctx,
                        RECIPE_CATALOG_OUTPUT_KEY,
                        Str::from(output.as_ref()),
                    );
                }
            }
        } else {
            self.emit(id, 0, (0, 0), &[], None);
        }
    }
}

pub(super) unsafe extern "C" fn recipe_catalog(out: Sink) -> bool {
    let Some(server) = crate::native::SERVER.get() else {
        return false;
    };
    let provider = server.recipe_manager.as_ref();
    let revision = provider.recipe_revision();
    let datapack_generation = server.datapack_manager.generation();
    let blocked = provider.blocked_vanilla_recipes();
    let allowed = |id: &str| !blocked.as_ref().is_some_and(|ids| ids.contains(id));
    let dynamic = provider.get_dynamic_recipes();
    let catalog = RecipeCatalog {
        out,
        datapacks: &server.datapack_manager,
        tag_orders: RefCell::default(),
    };
    for (recipe, &id) in RECIPES_CRAFTING.iter().zip(CRAFTING_RECIPE_IDS) {
        if allowed(id) {
            catalog.crafting(id, GenericRecipe::Vanilla(recipe));
        }
    }
    for recipe in RECIPES_COOKING {
        let (kind, recipe) = match recipe {
            CookingRecipeType::Smelting(recipe) => (1, recipe),
            CookingRecipeType::Blasting(recipe) => (2, recipe),
            CookingRecipeType::Smoking(recipe) => (3, recipe),
            CookingRecipeType::CampfireCooking(_) => continue,
        };
        if allowed(recipe.recipe_id) {
            catalog.emit(
                recipe.recipe_id,
                kind,
                (0, 0),
                &[Some(IngredientRef::Vanilla(&recipe.ingredient))],
                None,
            );
        }
    }
    for definition in smithing_definitions(&dynamic) {
        let id = definition.id();
        if !matches!(
            definition,
            SmithingDefinition::VanillaTransform(_) | SmithingDefinition::VanillaTrim(_)
        ) || allowed(&id)
        {
            catalog.emit(&id, 4, (0, 0), &definition.ingredients().map(Some), None);
        }
    }
    for recipe in dynamic.iter() {
        match recipe {
            DynamicRecipe::Crafting(crafting) => {
                if let Some(id) = recipe.recipe_id() {
                    catalog.crafting(id, GenericRecipe::Dynamic(crafting));
                }
            }
            DynamicRecipe::SpecialCrafting(recipe) => {
                catalog.emit(&recipe.recipe_id, 0, (0, 0), &[], None);
            }
            DynamicRecipe::Cooking(cooking) => {
                let (kind, recipe) = match cooking {
                    OwnedCookingRecipeType::Smelting(recipe) => (1, recipe),
                    OwnedCookingRecipeType::Blasting(recipe) => (2, recipe),
                    OwnedCookingRecipeType::Smoking(recipe) => (3, recipe),
                    OwnedCookingRecipeType::CampfireCooking(_) => continue,
                };
                catalog.emit(
                    &recipe.recipe_id,
                    kind,
                    (0, 0),
                    &[Some(IngredientRef::Dynamic(&recipe.ingredient))],
                    None,
                );
            }
            _ => {}
        }
    }
    provider.recipe_revision() == revision
        && server.datapack_manager.generation() == datapack_generation
}

#[cfg(test)]
mod ordered_source_tests {
    use super::*;

    #[test]
    fn native_tag_aliases_and_reversed_direct_choices_keep_release_order() {
        let manager = DatapackManager::new();
        let mut cache = TagOrders::new();
        let coals = OwnedRecipeIngredient::Tagged("minecraft:coals".into());
        let coal_members = vec!["minecraft:charcoal".to_owned(), "minecraft:coal".to_owned()];
        let order = ordered_catalog_items(
            IngredientRef::Dynamic(&coals),
            &manager,
            &coal_members,
            &mut cache,
        );
        assert_eq!(
            order,
            Some(vec![
                "minecraft:coal".to_owned(),
                "minecraft:charcoal".to_owned()
            ]),
        );
        let reverse = OwnedRecipeIngredient::OneOf(vec![
            "minecraft:charcoal".into(),
            "minecraft:coal".into(),
        ]);
        assert_eq!(
            ordered_catalog_items(
                IngredientRef::Dynamic(&reverse),
                &manager,
                &coal_members,
                &mut cache,
            ),
            Some(vec![
                "minecraft:charcoal".to_owned(),
                "minecraft:coal".to_owned()
            ]),
        );
        let expected = vec![
            "minecraft:blackstone".to_owned(),
            "minecraft:cobbled_deepslate".to_owned(),
            "minecraft:cobblestone".to_owned(),
        ];
        for name in [
            "minecraft:stone_crafting_materials",
            "minecraft:stone_tool_materials",
        ] {
            let ingredient = OwnedRecipeIngredient::Tagged(name.into());
            assert_eq!(
                ordered_catalog_items(
                    IngredientRef::Dynamic(&ingredient),
                    &manager,
                    &expected,
                    &mut cache,
                ),
                Some(vec![
                    "minecraft:cobblestone".to_owned(),
                    "minecraft:blackstone".to_owned(),
                    "minecraft:cobbled_deepslate".to_owned(),
                ]),
            );
        }
        assert!(
            ordered_catalog_items(
                IngredientRef::Dynamic(&coals),
                &manager,
                &["minecraft:coal".to_owned()],
                &mut cache,
            )
            .is_none()
        );
        let duplicate =
            OwnedRecipeIngredient::OneOf(vec!["minecraft:coal".into(), "minecraft:coal".into()]);
        assert!(
            ordered_catalog_items(
                IngredientRef::Dynamic(&duplicate),
                &manager,
                &["minecraft:coal".to_owned()],
                &mut cache,
            )
            .is_none()
        );
    }

    #[test]
    fn optional_order_record_never_replaces_the_legacy_stream() {
        type Fields = Vec<(u64, Vec<u8>)>;
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
            // SAFETY: the test lends the exact local vector and this call's borrowed bytes.
            unsafe {
                (&mut *ctx.cast::<Fields>()).push((key, value.bytes().to_vec()));
            }
        }

        let manager = DatapackManager::new();
        let choice = OwnedRecipeIngredient::OneOf(vec![
            "minecraft:coal".into(),
            "minecraft:charcoal".into(),
        ]);
        let make = |fields: &mut Fields, source| {
            let catalog = RecipeCatalog {
                out: Sink {
                    ctx: std::ptr::from_mut(fields).cast(),
                    put: collect,
                },
                datapacks: &manager,
                tag_orders: RefCell::default(),
            };
            catalog.emit(
                "example:actual",
                0,
                (0, 0),
                &[Some(IngredientRef::Dynamic(&choice))],
                source,
            );
        };
        let mut legacy = Fields::new();
        let mut current = Fields::new();
        make(&mut legacy, None);
        make(&mut current, Some(1));
        assert_eq!(
            current.pop(),
            Some((
                RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                [
                    &[1u8, 1, 1, 2, 0, 14, 0][..],
                    b"minecraft:coal",
                    &[18, 0],
                    b"minecraft:charcoal",
                ]
                .concat(),
            )),
        );
        assert_eq!(current, legacy);
    }
}
