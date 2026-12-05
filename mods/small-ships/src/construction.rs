//! Released dockyard recipe costs and inventory quotes.
use crate::ship::{TYPES, WOODS};
use moddedmc_api::{
    InterfaceUnavailable,
    entities::Entity,
    resources::{self, Resources},
    stacks::{self, ItemStacks, StacksExtension},
    tags::{self, Tags},
};
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, OnceLock},
};

// In TYPES order: planks, white wool, string, iron nuggets, iron ingots, ticks.
// Source: Small Ships 2.0.2 data/smallships/dockyard_recipes/*.json.
const RECIPES: [[u32; 6]; TYPES.len()] = [
    [192, 24, 12, 48, 0, 3600],
    [240, 48, 24, 0, 8, 4200],
    [96, 24, 12, 18, 0, 2400],
    [96, 48, 48, 0, 0, 2400],
    [96, 24, 12, 36, 0, 2400],
    [120, 48, 24, 30, 0, 2700],
    [336, 72, 36, 0, 12, 5400],
];

type Stock = HashMap<String, u32>;
type Cost = (String, u32);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ingredient {
    item: Option<String>,
    tag: Option<String>,
    #[serde(default = "one")]
    count: u32,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    build_time: Option<u32>,
    #[serde(default)]
    ingredients: Vec<Ingredient>,
}

impl Recipe {
    fn valid(&self, known_item: impl Fn(&str) -> bool) -> bool {
        self.build_time
            .is_none_or(|ticks| ticks > 0 && ticks <= i32::MAX as u32)
            && self.ingredients.len() <= 128
            && self.ingredients.iter().all(|ingredient| {
                ingredient.count > 0
                    && ingredient.count <= i32::MAX as u32
                    && match (&ingredient.item, &ingredient.tag) {
                        (Some(item), None) => known_item(item),
                        (None, Some(tag)) => {
                            tag.split_once(':').is_some_and(|(namespace, path)| {
                                !namespace.is_empty() && !path.is_empty()
                            })
                        }
                        _ => false,
                    }
            })
    }
}

static API: OnceLock<(Resources, Tags, ItemStacks)> = OnceLock::new();
type Recipes = [Option<Recipe>; TYPES.len()];
static CACHE: Mutex<Option<(u64, Recipes)>> = Mutex::new(None);

pub fn start() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::RegistryId)?;
    let _ = API.set((resources::require()?, tags::require()?, stacks));
    Ok(())
}

fn overrides() -> Option<Recipes> {
    let Some((resources, _, stacks)) = API.get() else {
        return Some(std::array::from_fn(|_| None));
    };
    let generation = resources.generation();
    if generation == 0 {
        return Some(std::array::from_fn(|_| None));
    }
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((old, recipes)) = cache.as_ref()
        && *old == generation
    {
        return Some(recipes.clone());
    }
    let recipes = std::array::from_fn(|kind| {
        let path = format!("smallships:dockyard_recipes/{}.json", TYPES[kind]);
        let bytes = resources.read(&path)?;
        match serde_json::from_slice::<Recipe>(&bytes) {
            Ok(recipe)
                if recipe.valid(|id| id != "minecraft:air" && stacks.registry_id(id).is_some()) =>
            {
                Some(recipe)
            }
            _ => {
                moddedmc_api::warn(&format!(
                    "Small Ships: invalid {path}; using built-in construction recipe"
                ));
                None
            }
        }
    });
    if resources.generation() != generation {
        return None;
    }
    *cache = Some((generation, recipes.clone()));
    Some(recipes)
}

fn matches(
    ingredient: &Ingredient,
    id: &str,
    wood: &str,
    tags: impl Fn(&str, &str) -> bool,
) -> bool {
    if let Some(item) = &ingredient.item {
        return item == id;
    }
    match ingredient.tag.as_deref() {
        Some("minecraft:planks") => id == wood,
        Some(tag) => tags(tag, id),
        None => false,
    }
}

// Allocate concrete inventory items to ingredient rows with a capacitated
// bipartite flow. One item must not pay twice when datapack tags overlap.
fn allocate(
    ingredients: &[Ingredient],
    wood: &str,
    stock: &Stock,
    tags: impl Fn(&str, &str) -> bool,
) -> Option<Vec<Cost>> {
    let mut items: Vec<_> = stock.iter().filter(|(_, count)| **count > 0).collect();
    items.sort_by_key(|(id, _)| *id);
    let first_row = 1 + items.len();
    let sink = first_row + ingredients.len();
    let mut residual = vec![vec![0u32; sink + 1]; sink + 1];
    let total = ingredients
        .iter()
        .try_fold(0u32, |sum, ingredient| sum.checked_add(ingredient.count))?;
    for (i, (id, count)) in items.iter().enumerate() {
        let node = i + 1;
        residual[0][node] = **count;
        for (j, ingredient) in ingredients.iter().enumerate() {
            if matches(ingredient, id, wood, &tags) {
                residual[node][first_row + j] = **count;
            }
        }
    }
    for (j, ingredient) in ingredients.iter().enumerate() {
        residual[first_row + j][sink] = ingredient.count;
    }
    let mut paid = 0;
    while paid < total {
        let mut parent = vec![None; sink + 1];
        parent[0] = Some(0);
        let mut queue = VecDeque::from([0]);
        while let Some(node) = queue.pop_front() {
            for (next, &capacity) in residual[node].iter().enumerate() {
                if capacity > 0 && parent[next].is_none() {
                    parent[next] = Some(node);
                    queue.push_back(next);
                }
            }
            if parent[sink].is_some() {
                break;
            }
        }
        parent[sink]?;
        let mut amount = total - paid;
        let mut node = sink;
        while node != 0 {
            let previous = parent[node]?;
            amount = amount.min(residual[previous][node]);
            node = previous;
        }
        node = sink;
        while node != 0 {
            let previous = parent[node]?;
            residual[previous][node] -= amount;
            residual[node][previous] += amount;
            node = previous;
        }
        paid += amount;
    }
    Some(
        items
            .into_iter()
            .enumerate()
            .filter_map(|(index, (id, count))| {
                let spent = *count - residual[0][index + 1];
                (spent > 0).then(|| (id.clone(), spent))
            })
            .collect(),
    )
}

// Only the chosen wood matches the recipe's planks tag, even when the
// player carries other plank types. The source uses main inventory only.
fn plank(wood: usize) -> Option<String> {
    Some(format!("minecraft:{}_planks", WOODS.get(wood)?))
}

// Repair uses the live wool tag, not a hard-coded list of vanilla colors.
// Resolve all rows together so an overlapping datapack tag cannot reuse
// the same inventory item for both hull and sail work.
pub(crate) fn repair_costs(
    wood: usize,
    hull: Option<(u32, u32)>,
    wool: u32,
    stock: &Stock,
    creative: bool,
) -> Option<Vec<Cost>> {
    if creative {
        return Some(Vec::new());
    }
    let mut ingredients = Vec::new();
    let plank = plank(wood)?;
    if let Some((planks, nuggets)) = hull {
        ingredients.extend([
            Ingredient {
                item: Some(plank.clone()),
                tag: None,
                count: planks,
            },
            Ingredient {
                item: Some("minecraft:iron_nugget".into()),
                tag: None,
                count: nuggets,
            },
        ]);
    }
    if wool > 0 {
        ingredients.push(Ingredient {
            item: None,
            tag: Some("minecraft:wool".into()),
            count: wool,
        });
    }
    let generation = API.get().map(|(resources, _, _)| resources.generation());
    let costs = allocate(&ingredients, &plank, stock, |tag, id| {
        if let Some((_, tags, _)) = API.get() {
            tags.contains("item", tag, id)
        } else {
            cfg!(test)
                && tag == "minecraft:wool"
                && id
                    .strip_prefix("minecraft:")
                    .and_then(|id| id.strip_suffix("_wool"))
                    .is_some_and(|color| crate::ship::SAIL_COLORS.contains(&color))
        }
    })?;
    (generation == API.get().map(|(resources, _, _)| resources.generation())).then_some(costs)
}

fn default_recipe(wood: usize, kind: usize) -> Option<(Vec<Cost>, u32)> {
    let [planks, wool, string, nuggets, ingots, ticks] = *RECIPES.get(kind)?;
    let costs = [
        (plank(wood)?, planks),
        ("minecraft:white_wool".into(), wool),
        ("minecraft:string".into(), string),
        ("minecraft:iron_nugget".into(), nuggets),
        ("minecraft:iron_ingot".into(), ingots),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .collect();
    Some((costs, ticks))
}

fn resolve(
    wood: usize,
    kind: usize,
    stock: &Stock,
    creative: bool,
    recipe: Option<&Recipe>,
) -> Option<(Vec<Cost>, u32)> {
    if let Some(recipe) = recipe {
        let ticks = recipe.build_time.unwrap_or(RECIPES.get(kind)?[5]);
        let costs = if creative {
            Vec::new()
        } else {
            let tags = API.get().map(|(_, tags, _)| tags);
            allocate(&recipe.ingredients, &plank(wood)?, stock, |tag, id| {
                tags.is_some_and(|tags| tags.contains("item", tag, id))
            })?
        };
        return Some((costs, ticks));
    }
    default_recipe(wood, kind)
}

pub(crate) fn recipe(
    wood: usize,
    kind: usize,
    stock: &Stock,
    creative: bool,
) -> Option<(Vec<Cost>, u32)> {
    let generation = API.get().map(|(resources, _, _)| resources.generation());
    let recipes = overrides()?;
    let resolved = resolve(wood, kind, stock, creative, recipes.get(kind)?.as_ref())?;
    (generation == API.get().map(|(resources, _, _)| resources.generation())).then_some(resolved)
}

fn count(stock: &Stock, item: &str) -> u32 {
    stock.get(item).copied().unwrap_or(0)
}

pub fn snapshot(rider: Entity<'_>) -> Option<Stock> {
    use fastnbt::Value;
    let mut stock = Stock::new();
    for slot in 0..36 {
        let Some(bytes) = rider.player_inventory_stack(slot) else {
            if rider.player_inventory_item(slot).is_some() {
                return None;
            }
            continue;
        };
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
        let (Value::String(id), Value::Int(amount)) = (stack.get("id")?, stack.get("count")?)
        else {
            return None;
        };
        let amount = u32::try_from(*amount)
            .ok()
            .filter(|n| (1..=99).contains(n))?;
        *stock.entry(id.clone()).or_default() += amount;
    }
    Some(stock)
}

pub fn selectable(wood: usize, creative: bool, stock: &Stock) -> bool {
    WOODS.get(wood).is_some_and(|name| {
        creative
            || !matches!(*name, "warped" | "crimson")
            || plank(wood).is_some_and(|id| count(stock, &id) > 0)
    })
}

fn materials(wood: usize, stock: &Stock) -> Option<[u32; 5]> {
    Some([
        count(stock, &plank(wood)?),
        count(stock, "minecraft:white_wool"),
        count(stock, "minecraft:string"),
        count(stock, "minecraft:iron_nugget"),
        count(stock, "minecraft:iron_ingot"),
    ])
}

fn affordable(recipe: &[u32; 6], available: [u32; 5], creative: bool) -> bool {
    creative
        || recipe[..5]
            .iter()
            .zip(available)
            .all(|(&need, have)| have >= need)
}

fn ingredient_value(ingredient: &Ingredient, tags: impl Fn(&str, &str) -> bool) -> u64 {
    let unit = match (ingredient.item.as_deref(), ingredient.tag.as_deref()) {
        (_, Some("minecraft:planks")) => 1,
        (_, Some("minecraft:logs")) => 4,
        (Some("minecraft:iron_nugget"), _) => 1,
        (Some("minecraft:iron_ingot"), _) => 9,
        (Some("minecraft:iron_block"), _) => 81,
        (Some(item), _) if tags("minecraft:planks", item) => 1,
        (Some(item), _) if tags("minecraft:logs", item) => 4,
        _ => 0,
    };
    u64::from(ingredient.count) * unit
}

fn ordered_kinds(recipes: &Recipes, tags: impl Fn(&str, &str) -> bool) -> [usize; TYPES.len()] {
    let mut kinds = std::array::from_fn(|i| i);
    kinds.sort_by_key(|&i| {
        recipes[i].as_ref().map_or_else(
            || u64::from(RECIPES[i][0] + RECIPES[i][3] + 9 * RECIPES[i][4]),
            |recipe| {
                recipe
                    .ingredients
                    .iter()
                    .map(|ingredient| ingredient_value(ingredient, &tags))
                    .sum()
            },
        )
    });
    kinds
}

pub fn quote(wood: usize, creative: bool, stock: &Stock) -> Option<(String, [usize; TYPES.len()])> {
    if !selectable(wood, creative, stock) {
        return None;
    }
    let available = materials(wood, stock)?;
    let generation = API.get().map(|(resources, _, _)| resources.generation());
    let recipes = overrides()?;
    let name = WOODS[wood];
    let mut body = format!(
        "Construction quotes: {name}. Main inventory: {} planks, {} white wool, {} string, {} iron nuggets, {} iron ingots.",
        available[0], available[1], available[2], available[3], available[4]
    );
    // Release sorts by plank-equivalent wood plus nugget-equivalent iron.
    let kinds = ordered_kinds(&recipes, |tag, id| {
        API.get()
            .is_some_and(|(_, tags, _)| tags.contains("item", tag, id))
    });
    let config = crate::config::get();
    for kind in kinds {
        if !config.buildable(kind) {
            continue;
        }
        if let Some(recipe) = &recipes[kind] {
            let ticks = recipe.build_time.unwrap_or(RECIPES[kind][5]);
            let ingredients = recipe
                .ingredients
                .iter()
                .map(|ingredient| {
                    let label = ingredient.item.clone().unwrap_or_else(|| {
                        if ingredient.tag.as_deref() == Some("minecraft:planks") {
                            format!("{name} planks")
                        } else {
                            format!("#{}", ingredient.tag.as_deref().unwrap_or_default())
                        }
                    });
                    format!("{} {label}", ingredient.count)
                })
                .collect::<Vec<_>>()
                .join(", ");
            let eligibility = if creative {
                "creative: no materials, 0 ticks"
            } else if resolve(wood, kind, stock, false, Some(recipe)).is_some() {
                "materials available"
            } else {
                "materials missing"
            };
            body.push_str(&format!(
                "\n{}: {ingredients}; {ticks} ticks ({eligibility}).",
                TYPES[kind]
            ));
            continue;
        }
        let recipe = &RECIPES[kind];
        let [planks, wool, string, nuggets, ingots, ticks] = *recipe;
        let iron = if nuggets > 0 {
            format!(", {nuggets} iron nuggets")
        } else if ingots > 0 {
            format!(", {ingots} iron ingots")
        } else {
            String::new()
        };
        let eligibility = if creative {
            "creative: no materials, 0 ticks"
        } else if affordable(recipe, available, false) {
            "materials available"
        } else {
            "materials missing"
        };
        body.push_str(&format!(
            "\n{}: {planks} {name} planks, {wool} white wool, {string} string{iron}; {ticks} ticks ({eligibility}).",
            TYPES[kind]
        ));
    }
    body.push_str(
        "\nChoose a hull to start construction; the yard checks the water site and inventory again.",
    );
    (generation == API.get().map(|(resources, _, _)| resources.generation()))
        .then_some((body, kinds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_resolve_exact_wood_and_iron_units() {
        let stock = Stock::from([
            ("minecraft:oak_planks".into(), 192),
            ("minecraft:spruce_planks".into(), 96),
            ("minecraft:white_wool".into(), 24),
            ("minecraft:string".into(), 12),
            ("minecraft:iron_nugget".into(), 48),
        ]);
        assert!(affordable(
            &RECIPES[0],
            materials(0, &stock).unwrap(),
            false
        ));
        assert!(!affordable(
            &RECIPES[0],
            materials(1, &stock).unwrap(),
            false
        ));
        assert!(!affordable(
            &RECIPES[1],
            materials(0, &stock).unwrap(),
            false
        ));
        let (body, _) = quote(0, false, &stock).unwrap();
        assert!(body.contains("cog: 192 oak planks, 24 white wool, 12 string, 48 iron nuggets; 3600 ticks (materials available)"));
        assert!(body.contains("brigg: 240 oak planks, 48 white wool, 24 string, 8 iron ingots; 4200 ticks (materials missing)"));
        assert!(TYPES.iter().all(|kind| body.contains(&format!("{kind}:"))));
    }

    #[test]
    fn nether_wood_requires_matching_plank_except_in_creative() {
        let stock = Stock::from([("minecraft:warped_planks".into(), 1)]);
        assert!(selectable(9, false, &stock));
        assert!(!selectable(10, false, &stock));
        assert!(quote(10, false, &stock).is_none());
        assert!(
            quote(10, true, &stock)
                .unwrap()
                .0
                .contains("creative: no materials, 0 ticks")
        );
        assert!(!selectable(WOODS.len(), true, &stock));
    }

    #[test]
    fn live_recipe_values_sort_hulls_using_wood_and_iron_only() {
        let mut recipes: Recipes = std::array::from_fn(|_| None);
        recipes[0] = Some(serde_json::from_str(r#"{"ingredients":[{"tag":"minecraft:logs","count":2},{"item":"minecraft:iron_block"},{"item":"other:plank","count":2},{"item":"minecraft:string","count":1000}]}"#).unwrap());
        recipes[6] = Some(serde_json::from_str(r#"{"ingredients":[]}"#).unwrap());
        let tags = |tag: &str, id: &str| tag == "minecraft:planks" && id == "other:plank";
        assert_eq!(ordered_kinds(&recipes, tags), [6, 0, 3, 2, 4, 5, 1]);
    }

    #[test]
    fn overlapping_ingredients_allocate_without_double_spending() {
        let recipe: Recipe = serde_json::from_str(r#"{"build_time":20,"ingredients":[{"tag":"minecraft:wool","count":3},{"item":"minecraft:white_wool","count":2}]}"#).unwrap();
        assert!(recipe.valid(|_| true));
        let mut stock = Stock::from([
            ("minecraft:white_wool".into(), 2),
            ("minecraft:red_wool".into(), 3),
        ]);
        let tags = |tag: &str, item: &str| tag == "minecraft:wool" && item.ends_with("_wool");
        let paid = allocate(&recipe.ingredients, "minecraft:oak_planks", &stock, tags).unwrap();
        assert_eq!(
            paid,
            vec![
                ("minecraft:red_wool".into(), 3),
                ("minecraft:white_wool".into(), 2)
            ]
        );
        stock.insert("minecraft:red_wool".into(), 2);
        assert!(allocate(&recipe.ingredients, "minecraft:oak_planks", &stock, tags).is_none());
    }
}
