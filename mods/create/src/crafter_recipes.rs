//! Create's mechanical crafting recipe type.
use super::{Json, ResultStack, Value, read_ingredient};
use moddedmc_processing_ingredients::RecipeInput;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(crate) const MAX_GRID_SIDE: usize = 9;

/// Fixed Java crafting inputs shared by the ordinary mixer and press routes.
/// Expanded ingredients retain their source identity so different, coincident
/// tag/alternative lists are not mistaken for Create's equal ordered lists.
pub(super) struct AutomaticCraft {
    pub id: String,
    pub serializer: String,
    pub from_vanilla_catalog: bool,
    pub shaped: bool,
    pub width: u8,
    pub height: u8,
    pub cells: Vec<Option<HashSet<String>>>,
    /// None when port tag order cannot prove the release's comparison.
    pub square_compression: Option<bool>,
    // The native dynamic loader must represent every original operand losslessly
    // before its order proof can resolve an explicit raw source.
    native_order_fallback: bool,
}

impl AutomaticCraft {
    pub(super) fn matches_source(&self, vanilla: Option<&str>, selected: Option<&str>) -> bool {
        if self.from_vanilla_catalog {
            vanilla == Some(&self.id)
        } else {
            vanilla.is_none()
                && selected.is_some_and(|id| {
                    !id.starts_with("moddedmc:generated_crafting/") && id == self.id
                })
        }
    }

    /// An explicit ordinary raw resource may lack only ordered tag evidence.
    /// The native dynamic row must prove the same definition, never override
    /// an already-known raw route or revive an unrecognized recipe.
    pub(super) fn accepts_native_order(&self, native: &Self) -> bool {
        self.native_order_fallback
            && self.square_compression.is_none()
            && native.square_compression.is_some()
            && !native.from_vanilla_catalog
            && self.id == native.id
            && self.serializer == native.serializer
            && self.shaped == native.shaped
            && self.width == native.width
            && self.height == native.height
            && self.cells == native.cells
    }

    pub(super) fn native_catalog(
        sourced: moddedmc_api::crafting::SourcedRecipeCatalogEntry,
    ) -> Option<Self> {
        use moddedmc_api::crafting::{NativeCraftingCatalogSource, RecipeKind};
        let recipe = sourced.entry.recipe;
        let from_vanilla_catalog = match sourced.source.as_ref().map(|source| source.origin) {
            Some(NativeCraftingCatalogSource::Compiled) if recipe.id.starts_with("minecraft:") => {
                true
            }
            Some(NativeCraftingCatalogSource::Dynamic)
                if !recipe.id.starts_with("moddedmc:generated_crafting/") =>
            {
                false
            }
            // The old catalog had no source information. Its exact legacy
            // compiled admission and conservative operand fallback remain.
            None if recipe.id.starts_with("minecraft:") => true,
            _ => return None,
        };
        if recipe.kind != RecipeKind::Crafting
            || sourced.entry.output.is_none()
            || recipe.id.ends_with("_manual_only")
            || !(1..=9).contains(&recipe.ingredients.len())
        {
            return None;
        }
        let shaped = recipe.shape.is_some();
        let size = recipe.ingredients.len();
        let (width, height) = recipe
            .shape
            .unwrap_or((size.min(3) as u8, size.div_ceil(3) as u8));
        if !(1..=3).contains(&width)
            || !(1..=3).contains(&height)
            || (shaped && usize::from(width) * usize::from(height) != size)
        {
            return None;
        }
        let mut cells: Vec<_> = recipe
            .ingredients
            .into_iter()
            .map(|cell| cell.map(|items| items.into_iter().collect::<HashSet<_>>()))
            .collect();
        if cells.iter().flatten().any(HashSet::is_empty) {
            return None;
        }
        // A legacy set proves only singleton equality or unequal membership.
        // A current native row can additionally prove the released ordered
        // comparison without confusing equal sets in different operand order.
        let square_compression = if !matches!(size, 4 | 9)
            || cells.iter().any(|cell| cell.is_none() || *cell != cells[0])
        {
            Some(false)
        } else if let Some(ordered) = sourced
            .source
            .as_ref()
            .filter(|source| source.ordered_ingredients.len() == size)
            .and_then(|source| {
                source
                    .ordered_ingredients
                    .iter()
                    .map(Option::as_ref)
                    .collect::<Option<Vec<_>>>()
            })
        {
            Some(ordered.iter().all(|cell| *cell == ordered[0]))
        } else if sourced.source.is_none() && cells[0].as_ref()?.len() == 1 {
            // Preserve the old source-less singleton catalog, never promote
            // an explicitly unavailable current proof (e.g. ambiguous choices).
            Some(true)
        } else {
            None
        };
        cells.resize(usize::from(width) * usize::from(height), None);
        Some(Self {
            id: recipe.id,
            from_vanilla_catalog,
            serializer: if shaped {
                "minecraft:crafting_shaped"
            } else {
                "minecraft:crafting_shapeless"
            }
            .into(),
            shaped,
            width,
            height,
            cells,
            square_compression,
            native_order_fallback: false,
        })
    }

    pub(super) fn parse(
        path: &str,
        bytes: &[u8],
        tags: &mut impl FnMut(&str) -> Vec<String>,
        ordered: &mut impl FnMut(&str) -> Option<Arc<[String]>>,
    ) -> Option<Self> {
        let (namespace, path) = path.split_once(":recipe/")?;
        let path = path.strip_suffix(".json")?;
        if path.ends_with("_manual_only") {
            return None;
        }
        let recipe: Json = serde_json::from_slice(bytes).ok()?;
        let serializer = recipe.get("type")?.as_str()?;
        let shaped = serializer == "minecraft:crafting_shaped";
        let mut raw = Vec::new();
        let (width, height) = if shaped {
            let rows = recipe
                .get("pattern")?
                .as_array()?
                .iter()
                .map(|row| Some(row.as_str()?.chars().collect::<Vec<_>>()))
                .collect::<Option<Vec<_>>>()?;
            let grid = trimmed(&rows)?;
            for row in &grid {
                for key in row.iter() {
                    raw.push(if *key == ' ' {
                        None
                    } else {
                        Some(recipe.get("key")?.get(key.to_string())?)
                    });
                }
            }
            (grid.first()?.len(), grid.len())
        } else if serializer == "minecraft:crafting_shapeless" {
            raw = recipe
                .get("ingredients")?
                .as_array()?
                .iter()
                .map(Some)
                .collect();
            (raw.len().min(3), raw.len().div_ceil(3))
        } else {
            return None;
        };
        if !(1..=3).contains(&width) || !(1..=3).contains(&height) || raw.len() > 9 {
            return None;
        }
        let mut cells = raw
            .iter()
            .map(|ingredient| {
                let Some(ingredient) = ingredient else {
                    return Some(None);
                };
                if !ordinary_ingredient(ingredient, true) {
                    return None;
                }
                let mut values = HashSet::new();
                read_ingredient(ingredient, tags, &mut values);
                (!values.is_empty()).then_some(Some(values))
            })
            .collect::<Option<Vec<_>>>()?;
        let square_compression = square_from_raw(&raw, &cells, ordered);
        let native_order_fallback = raw.iter().flatten().copied().all(native_order_operand);
        cells.resize(width * height, None);
        Some(Self {
            id: format!("{namespace}:{path}"),
            from_vanilla_catalog: false,
            serializer: serializer.into(),
            shaped,
            width: width as u8,
            height: height as u8,
            cells,
            square_compression,
            native_order_fallback,
        })
    }
}

// Native recipe_loader::parse_ingredient accepts a single tagged operand,
// but its flat alternative array accepts only item IDs and item objects.
// Its legacy parser silently ignores unsupported tag objects inside arrays.
// Equal matching membership alone must never hide that lossy declaration.
fn native_order_operand(value: &Json) -> bool {
    let plain = |id: &str| !id.is_empty() && !id.starts_with('#');
    let leaf = |value: &Json| match value {
        Json::String(id) => plain(id),
        Json::Object(map) if map.len() == 1 => {
            map.get("item").and_then(Json::as_str).is_some_and(plain)
        }
        _ => false,
    };
    match value {
        Json::Array(items) => !items.is_empty() && items.iter().all(leaf),
        Json::String(id) => plain(id.strip_prefix('#').unwrap_or(id)),
        Json::Object(map) if map.len() == 1 => ["item", "tag"]
            .into_iter()
            .any(|key| map.get(key).and_then(Json::as_str).is_some_and(plain)),
        _ => false,
    }
}

fn square_from_raw(
    raw: &[Option<&Json>],
    cells: &[Option<HashSet<String>>],
    ordered: &mut impl FnMut(&str) -> Option<Arc<[String]>>,
) -> Option<bool> {
    if !matches!(raw.len(), 4 | 9) || raw.iter().any(Option::is_none) {
        return Some(false);
    }
    if raw.iter().all(|cell| *cell == raw[0]) {
        return Some(true);
    }
    let decoded = raw
        .iter()
        .flatten()
        .map(|cell| moddedmc_processing_ingredients::ordered_plain_items(cell, ordered))
        .collect::<Option<Vec<_>>>();
    if let Some(real) = decoded {
        // Create ItemHelper.matchAllIngredients compares the exact ordered ItemStack
        // identities, not sets, and ignores their count and components.
        return Some(real.iter().all(|cell| *cell == real[0]));
    }
    if cells.iter().any(|cell| *cell != cells[0]) {
        return Some(false);
    }
    // A direct item and a single-member tag give the same one-entry Java list.
    // The legacy unordered index cannot prove order or multiplicity beyond this.
    (cells[0].as_ref()?.len() == 1
        && raw.iter().flatten().all(|ingredient| {
            !ingredient.is_array()
                || ingredient
                    .as_array()
                    .is_some_and(|values| values.len() == 1)
        }))
    .then_some(true)
}

fn ordinary_ingredient(value: &Json, allow_list: bool) -> bool {
    match value {
        Json::String(id) => !id.is_empty(),
        Json::Array(list) if allow_list => {
            !list.is_empty() && list.iter().all(|child| ordinary_ingredient(child, false))
        }
        Json::Object(map) if map.len() == 1 => ["item", "tag"].into_iter().any(|key| {
            map.get(key)
                .and_then(Json::as_str)
                .is_some_and(|id| !id.is_empty())
        }),
        _ => false,
    }
}

fn trimmed(rows: &[Vec<char>]) -> Option<Vec<&[char]>> {
    let width = rows.first()?.len();
    if width > MAX_GRID_SIDE
        || rows.len() > MAX_GRID_SIDE
        || rows.iter().any(|row| row.len() != width)
    {
        return None;
    }
    let (mut left, mut right, mut top, mut bottom) = (width, 0, rows.len(), 0);
    for (y, row) in rows.iter().enumerate() {
        for (x, &ingredient) in row.iter().enumerate() {
            if ingredient != ' ' {
                left = left.min(x);
                right = right.max(x + 1);
                top = top.min(y);
                bottom = bottom.max(y + 1);
            }
        }
    }
    rows.get(top..bottom)?
        .iter()
        .map(|row| row.get(left..right))
        .collect()
}

#[derive(Deserialize)]
struct RawRecipe {
    pattern: Vec<String>,
    key: HashMap<char, Json>,
    accept_mirrored: bool,
    result: ResultStack,
}

pub(super) struct MechanicalRecipe {
    grid: Vec<Vec<Option<Arc<RecipeInput>>>>,
    accept_mirrored: bool,
    result: Value,
}

impl MechanicalRecipe {
    pub(super) fn parse(bytes: &[u8], tags: &mut impl FnMut(&str) -> Vec<String>) -> Option<Self> {
        let raw: RawRecipe = serde_json::from_slice(bytes).ok()?;
        let rows: Vec<Vec<_>> = raw
            .pattern
            .iter()
            .map(|line| line.chars().collect())
            .collect();
        let keys: HashMap<_, _> = raw
            .key
            .into_iter()
            .map(|(symbol, value)| {
                let input = crate::release_machine_recipes::recipe_input(&value, tags)?;
                Some((symbol, Arc::new(input)))
            })
            .collect::<Option<_>>()?;
        let grid = trimmed(&rows)?
            .into_iter()
            .map(|row| {
                row.iter()
                    .map(|symbol| {
                        if *symbol == ' ' {
                            Some(None)
                        } else {
                            keys.get(symbol).cloned().map(Some)
                        }
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            grid,
            accept_mirrored: raw.accept_mirrored,
            result: raw.result.into_processing_nbt()?,
        })
    }

    pub(super) fn matching_result(&self, grid: &[Vec<Option<&Value>>]) -> Option<&Value> {
        if self.matches(grid, false) || self.accept_mirrored && self.matches(grid, true) {
            Some(&self.result)
        } else {
            None
        }
    }

    fn matches(&self, grid: &[Vec<Option<&Value>>], mirrored: bool) -> bool {
        self.grid.len() == grid.len()
            && self.grid.iter().zip(grid).all(|(recipe, row)| {
                recipe.len() == row.len()
                    && recipe.iter().enumerate().all(|(x, required)| {
                        let x = if mirrored { row.len() - 1 - x } else { x };
                        match (required, row[x]) {
                            (None, None) => true,
                            (Some(allowed), Some(stack)) => {
                                super::item_id(stack).is_some_and(|id| {
                                    allowed.matches_stack(id, || fastnbt::to_bytes(stack).ok())
                                })
                            }
                            _ => false,
                        }
                    })
            })
    }
}

#[cfg(test)]
mod mechanical_tests {
    use super::*;

    #[test]
    fn mechanical_grid_keeps_plain_components_and_explicit_mirror_policy() {
        let parse = |mirrored| {
            let raw = serde_json::json!({
                "pattern": ["AB", " C"],
                "key": {
                    "A": {"item": "minecraft:iron_ingot"},
                    "B": {"item": "minecraft:gold_ingot"},
                    "C": {"item": "minecraft:paper"}
                },
                "accept_mirrored": mirrored,
                "result": {"id": "minecraft:calcite", "count": 1}
            });
            MechanicalRecipe::parse(&serde_json::to_vec(&raw).unwrap(), &mut |_| Vec::new())
                .unwrap()
        };
        let stack = |id: &str| {
            Value::Compound(HashMap::from([
                ("id".to_owned(), Value::String(id.to_owned())),
                ("count".to_owned(), Value::Int(1)),
                (
                    "components".to_owned(),
                    Value::Compound(HashMap::from([(
                        "minecraft:custom_data".to_owned(),
                        Value::Compound(HashMap::from([("mark".to_owned(), Value::Int(3))])),
                    )])),
                ),
            ]))
        };
        let iron = stack("minecraft:iron_ingot");
        let gold = stack("minecraft:gold_ingot");
        let paper = stack("minecraft:paper");
        let forward = vec![vec![Some(&iron), Some(&gold)], vec![None, Some(&paper)]];
        let reverse = vec![vec![Some(&gold), Some(&iron)], vec![Some(&paper), None]];
        let extra = vec![
            vec![Some(&iron), Some(&gold)],
            vec![Some(&paper), Some(&paper)],
        ];
        assert!(parse(false).matching_result(&forward).is_some());
        assert!(parse(false).matching_result(&reverse).is_none());
        assert!(parse(true).matching_result(&reverse).is_some());
        assert!(parse(true).matching_result(&extra).is_none());
    }
}

#[cfg(test)]
mod automation_tests {
    use super::*;

    #[test]
    fn automation_proves_origin_before_same_id_can_debit() {
        let mut tags = |_: &str| Vec::new();
        let id = "minecraft:orange_dye_from_red_yellow";
        let synthetic = "moddedmc:generated_crafting/v2/opaque";
        let mut recipe = AutomaticCraft::parse(
            "minecraft:recipe/orange_dye_from_red_yellow.json",
            br#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:red_dye","minecraft:yellow_dye"]}"#,
            &mut tags,
            &mut |_: &str| None,
        ).unwrap();
        assert!(recipe.matches_source(None, Some(id)));
        assert!(!recipe.matches_source(Some(id), Some(synthetic)));
        assert!(!recipe.matches_source(None, Some(synthetic)));
        recipe.from_vanilla_catalog = true;
        assert!(recipe.matches_source(Some(id), Some(synthetic)));
        assert!(!recipe.matches_source(None, Some(id)));
        assert!(!recipe.matches_source(Some("minecraft:another_recipe"), Some(id)));
        assert!(!recipe.matches_source(None, Some(synthetic)));
    }

    use moddedmc_api::crafting::{
        NativeCraftingCatalogSource, OrderedCraftingCatalogSource, RecipeCatalogEntry,
        RecipeDefinition, RecipeKind, SourcedRecipeCatalogEntry,
    };

    fn native_row(
        id: &str,
        origin: Option<NativeCraftingCatalogSource>,
        reversed: bool,
    ) -> SourcedRecipeCatalogEntry {
        let legacy = vec!["minecraft:charcoal".to_owned(), "minecraft:coal".to_owned()];
        let order = vec!["minecraft:coal".to_owned(), "minecraft:charcoal".to_owned()];
        let rhs = if reversed {
            legacy.clone()
        } else {
            order.clone()
        };
        SourcedRecipeCatalogEntry {
            entry: RecipeCatalogEntry {
                recipe: RecipeDefinition {
                    id: id.to_owned(),
                    kind: RecipeKind::Crafting,
                    shape: None,
                    ingredients: vec![Some(legacy); 4],
                },
                output: Some("minecraft:ochre_froglight".to_owned()),
            },
            source: origin.map(|origin| OrderedCraftingCatalogSource {
                origin,
                ordered_ingredients: vec![
                    Some(order.clone()),
                    Some(rhs.clone()),
                    Some(order),
                    Some(rhs),
                ],
            }),
        }
    }

    #[test]
    fn native_catalog_classifies_equal_and_reversed_real_source_operands() {
        let compiled = AutomaticCraft::native_catalog(native_row(
            "minecraft:table",
            Some(NativeCraftingCatalogSource::Compiled),
            false,
        ))
        .unwrap();
        assert_eq!(compiled.square_compression, Some(true));
        assert!(compiled.matches_source(
            Some("minecraft:table"),
            Some("moddedmc:generated_crafting/v2/proof")
        ));
        assert!(!compiled.matches_source(None, Some("minecraft:table")));
        let alias = AutomaticCraft::native_catalog(native_row(
            "example:alias",
            Some(NativeCraftingCatalogSource::Dynamic),
            false,
        ))
        .unwrap();
        assert_eq!(alias.square_compression, Some(true));
        assert!(alias.matches_source(None, Some("example:alias")));
        assert!(!alias.matches_source(Some("example:alias"), Some("example:alias")));
        let reversed = AutomaticCraft::native_catalog(native_row(
            "example:reverse",
            Some(NativeCraftingCatalogSource::Dynamic),
            true,
        ))
        .unwrap();
        assert_eq!(reversed.square_compression, Some(false));
        assert!(reversed.matches_source(None, Some("example:reverse")));
        assert!(!reversed.matches_source(None, Some("example:alias")));
        let order_unknown = br##"{"type":"minecraft:crafting_shapeless","ingredients":["#example:coals",["minecraft:charcoal","minecraft:coal"],"#example:coals",["minecraft:charcoal","minecraft:coal"]]}"##;
        let mut tags = |_: &str| vec!["minecraft:coal".to_owned(), "minecraft:charcoal".to_owned()];
        let mut raw = AutomaticCraft::parse(
            "example:recipe/reverse.json",
            order_unknown,
            &mut tags,
            &mut |_| None,
        )
        .unwrap();
        assert!(raw.accepts_native_order(&reversed));
        assert!(!raw.accepts_native_order(&alias));
        raw.cells[0] = Some(HashSet::from(["minecraft:coal".to_owned()]));
        assert!(!raw.accepts_native_order(&reversed));
        raw.cells = reversed.cells.clone();
        raw.square_compression = Some(false);
        assert!(!raw.accepts_native_order(&reversed));
        let lossy = br##"{"type":"minecraft:crafting_shapeless","ingredients":["#example:coals",["minecraft:charcoal","minecraft:coal",{"tag":"example:coals"}],"#example:coals",["minecraft:charcoal","minecraft:coal"]]}"##;
        let lossy =
            AutomaticCraft::parse("example:recipe/reverse.json", lossy, &mut tags, &mut |_| {
                None
            })
            .unwrap();
        assert_eq!(lossy.cells, reversed.cells);
        assert_eq!(lossy.square_compression, None);
        assert!(!lossy.accepts_native_order(&reversed));
        assert!(!native_order_operand(&serde_json::json!([
            "minecraft:coal",
            "#example:coals"
        ])));
        assert!(native_order_operand(
            &serde_json::json!({"tag":"example:coals"})
        ));
        assert!(native_order_operand(&serde_json::json!("#example:coals")));
        assert!(AutomaticCraft::native_catalog(native_row("example:alias", None, false)).is_none());
        let old =
            AutomaticCraft::native_catalog(native_row("minecraft:table", None, false)).unwrap();
        assert_eq!(old.square_compression, None);
        let mut unknown = native_row(
            "example:unknown",
            Some(NativeCraftingCatalogSource::Dynamic),
            false,
        );
        unknown.source.as_mut().unwrap().ordered_ingredients[0] = None;
        assert_eq!(
            AutomaticCraft::native_catalog(unknown)
                .unwrap()
                .square_compression,
            None
        );
        assert!(
            AutomaticCraft::native_catalog(native_row(
                "moddedmc:generated_crafting/v2/proof",
                Some(NativeCraftingCatalogSource::Dynamic),
                false,
            ))
            .is_none()
        );
    }

    #[test]
    fn automation_keeps_shape_holes_and_exact_compression_operands() {
        let path = "example:recipe/proof.json";
        let mut tags = |_: &str| vec!["minecraft:iron_ingot".to_owned()];
        let shaped = br#"{"type":"minecraft:crafting_shaped","pattern":["   "," XX"," XX"],"key":{"X":{"item":"minecraft:iron_ingot"}}}"#;
        let shape = AutomaticCraft::parse(path, shaped, &mut tags, &mut |_: &str| None).unwrap();
        assert_eq!((shape.width, shape.height), (2, 2));
        assert_eq!(shape.square_compression, Some(true));
        let holed = br#"{"type":"minecraft:crafting_shaped","pattern":["XX","X "],"key":{"X":{"item":"minecraft:iron_ingot"}}}"#;
        let shape = AutomaticCraft::parse(path, holed, &mut tags, &mut |_: &str| None).unwrap();
        assert!(shape.cells[3].is_none());
        assert_eq!(shape.square_compression, Some(false));
        let aliases = br##"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:iron_ingot","minecraft:iron_ingot","minecraft:iron_ingot","#example:iron"]}"##;
        let shape = AutomaticCraft::parse(path, aliases, &mut tags, &mut |_: &str| None).unwrap();
        assert_eq!(shape.square_compression, Some(true));
        let ordered_aliases = br##"{"type":"minecraft:crafting_shapeless","ingredients":[["minecraft:iron_ingot","minecraft:gold_ingot"],["minecraft:gold_ingot","minecraft:iron_ingot"],["minecraft:iron_ingot","minecraft:gold_ingot"],["minecraft:iron_ingot","minecraft:gold_ingot"]]}"##;
        let shape =
            AutomaticCraft::parse(path, ordered_aliases, &mut tags, &mut |_: &str| None).unwrap();
        assert_eq!(shape.square_compression, Some(false));
        let tag_aliases = br##"{"type":"minecraft:crafting_shapeless","ingredients":["#demo:aa","#demo:bb","#demo:aa","#demo:bb"]}"##;
        let first = [
            "minecraft:iron_ingot".to_owned(),
            "minecraft:gold_ingot".to_owned(),
        ];
        let mut members = |_: &str| first.to_vec();
        let unresolved =
            AutomaticCraft::parse(path, tag_aliases, &mut members, &mut |_| None).unwrap();
        assert_eq!(unresolved.square_compression, None);
        let proof = |_: &str| Some(Arc::<[String]>::from(first.clone()));
        let exact = AutomaticCraft::parse(path, tag_aliases, &mut members, &mut { proof }).unwrap();
        assert_eq!(exact.square_compression, Some(true));
        assert!(
            AutomaticCraft::parse(
                "example:recipe/proof_manual_only.json",
                shaped,
                &mut tags,
                &mut |_: &str| None
            )
            .is_none()
        );
        let custom = br#"{"type":"minecraft:crafting_shapeless","ingredients":[{"type":"neoforge:components","item":"minecraft:iron_ingot"}]}"#;
        assert!(AutomaticCraft::parse(path, custom, &mut tags, &mut |_: &str| None).is_none());
    }
}
