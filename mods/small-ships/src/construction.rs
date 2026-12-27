//! Released dockyard recipe costs and inventory quotes.
use crate::ship::{HullGeometry, Ship, TYPES, WOODS};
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
    #[serde(default, deserialize_with = "recipe_ingredient_id")]
    item: Option<String>,
    #[serde(default, deserialize_with = "recipe_ingredient_id")]
    tag: Option<String>,
    #[serde(default = "one")]
    count: u32,
}

fn recipe_ingredient_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let Some(id) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    // Small Ships uses ResourceLocation's default Minecraft namespace, but
    // a dockyard ingredient must name a concrete nonempty resource or tag.
    // In particular, the host's generic tag lookup accepts a leading '#':
    // letting one through here would bypass the chosen-wood planks rule.
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id.as_str()));
    let valid_char = |b| matches!(b, b'0'..=b'9' | b'a'..=b'z' | b'-' | b'_' | b'.');
    if namespace.is_empty()
        || namespace == ".."
        || !namespace.bytes().all(valid_char)
        || path.is_empty()
        || !path.bytes().all(|b| valid_char(b) || b == b'/')
    {
        return Err(serde::de::Error::custom(
            "invalid ingredient resource location",
        ));
    }
    Ok(Some(format!("{namespace}:{path}")))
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

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AddonDefinition {
    base_hull: String,
    fallback_recipe: Recipe,
    geometry: Option<HullGeometry>,
    #[serde(default)]
    factory: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HullChoice {
    pub kind: usize,
    pub addon_id: Option<String>,
}

impl HullChoice {
    pub fn name(&self) -> &str {
        self.addon_id.as_deref().unwrap_or(TYPES[self.kind])
    }
}

#[derive(Clone, Debug)]
struct AddonHull {
    hull: HullChoice,
    recipe: Recipe,
    geometry: Option<HullGeometry>,
    factory: bool,
}

const ADDON_HULLS: &str = "smallships_hulls";
static ADDON_CACHE: Mutex<Option<(u64, Vec<AddonHull>)>> = Mutex::new(None);
static API: OnceLock<(Resources, Tags, ItemStacks)> = OnceLock::new();

pub(crate) fn addon_id_valid(id: &str) -> bool {
    id.len() <= 80
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && namespace != "minecraft"
                && namespace != "smallships"
                && namespace.bytes().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
                })
                && !path.is_empty()
                && path.split('/').all(|section| {
                    !matches!(section, "" | "." | "..")
                        && section.bytes().all(|c| {
                            c.is_ascii_lowercase()
                                || c.is_ascii_digit()
                                || matches!(c, b'_' | b'-' | b'.')
                        })
                })
        })
}

fn parse_addon(path: &str, bytes: &[u8], known_item: impl Fn(&str) -> bool) -> Option<AddonHull> {
    let (namespace, path) = path.split_once(':')?;
    let path = path
        .strip_prefix("smallships_hulls/")?
        .strip_suffix(".json")?;
    let id = format!("{namespace}:{path}");
    if !addon_id_valid(&id) {
        return None;
    }
    let definition: AddonDefinition = serde_json::from_slice(bytes).ok()?;
    let base = definition
        .base_hull
        .strip_prefix("smallships:")
        .unwrap_or(&definition.base_hull);
    let kind = TYPES.iter().position(|name| *name == base)?;
    (definition.fallback_recipe.valid(known_item)
        && definition.geometry.as_ref().is_none_or(HullGeometry::valid)
        && !(definition.factory && definition.geometry.is_some()))
    .then_some(AddonHull {
        hull: HullChoice {
            kind,
            addon_id: Some(id),
        },
        recipe: definition.fallback_recipe,
        geometry: definition.geometry,
        factory: definition.factory,
    })
}

fn addons() -> Option<Vec<AddonHull>> {
    let Some((resources, _, stacks)) = API.get() else {
        return Some(Vec::new());
    };
    let generation = resources.generation();
    if generation == 0 {
        return Some(Vec::new());
    }
    let mut cache = ADDON_CACHE.lock().unwrap();
    if let Some((old, hulls)) = cache.as_ref()
        && *old == generation
    {
        return Some(hulls.clone());
    }
    let known_item = |id: &str| id != "minecraft:air" && stacks.registry_id(id).is_some();
    let mut hulls = Vec::new();
    for path in resources.list(ADDON_HULLS).unwrap_or_default() {
        if !path.ends_with(".json") {
            continue;
        }
        let Some(mut addon) = resources
            .read(&path)
            .and_then(|bytes| parse_addon(&path, &bytes, known_item))
        else {
            moddedmc_api::warn(&format!("Small Ships: invalid add-on hull {path}"));
            continue;
        };
        let (namespace, name) = addon.hull.name().split_once(':')?;
        let override_path = format!("{namespace}:dockyard_recipes/{name}.json");
        if let Some(bytes) = resources.read(&override_path) {
            if let Ok(next) = serde_json::from_slice::<Recipe>(&bytes)
                && next.valid(known_item)
            {
                let build_time = next.build_time.or(addon.recipe.build_time);
                addon.recipe = Recipe { build_time, ..next };
            } else {
                moddedmc_api::warn(&format!(
                    "Small Ships: invalid {override_path}; using add-on fallback recipe"
                ));
            }
        }
        hulls.push(addon);
    }
    if resources.generation() != generation {
        return None;
    }
    *cache = Some((generation, hulls.clone()));
    Some(hulls)
}

pub(crate) fn addon_choice(id: &str) -> Option<HullChoice> {
    addons()?
        .into_iter()
        .find(|addon| addon.hull.addon_id.as_deref() == Some(id))
        .map(|addon| addon.hull)
}

/// Resolve a factory before the dockyard takes any materials. Completion uses
/// the saved geometry so a reload cannot change the footprint of a paid job.
pub(crate) fn ship_for_build(wood: usize, hull: &HullChoice) -> Option<Ship> {
    let mut ship = Ship::new(wood, hull.kind, 0.)?;
    if let Some(id) = &hull.addon_id {
        let addon = addons()?.into_iter().find(|addon| addon.hull == *hull)?;
        let geometry = if addon.factory {
            let bytes = moddedmc_api::services::small_ships_factory::geometry(id, WOODS[wood])?;
            Some(serde_json::from_slice::<HullGeometry>(&bytes).ok()?)
        } else {
            addon.geometry
        };
        ship.addon_id = Some(id.clone());
        ship.geometry = geometry;
        ship.sail_health = Some(ship.max_sail_hp());
    }
    ship.valid().then_some(ship)
}

pub(crate) fn buildable(hull: &HullChoice) -> bool {
    let config = crate::config::get();
    if let Some(id) = hull.addon_id.as_ref() {
        config.dockyard_buildable_ships.is_empty() || config.dockyard_buildable_ships.contains(id)
    } else {
        config.buildable(hull.kind)
    }
}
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
    hull: &HullChoice,
    stock: &Stock,
    creative: bool,
) -> Option<(Vec<Cost>, u32)> {
    let generation = API.get().map(|(resources, _, _)| resources.generation());
    let recipe = if hull.addon_id.is_some() {
        Some(
            addons()?
                .into_iter()
                .find(|addon| addon.hull == *hull)?
                .recipe,
        )
    } else {
        overrides()?.get(hull.kind)?.clone()
    };
    let resolved = resolve(wood, hull.kind, stock, creative, recipe.as_ref())?;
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

fn build_value(kind: usize, recipe: Option<&Recipe>, tags: impl Fn(&str, &str) -> bool) -> u64 {
    recipe.map_or_else(
        || u64::from(RECIPES[kind][0] + RECIPES[kind][3] + 9 * RECIPES[kind][4]),
        |recipe| {
            recipe
                .ingredients
                .iter()
                .map(|row| ingredient_value(row, &tags))
                .sum()
        },
    )
}

fn ordered_hulls(
    recipes: Recipes,
    addon_hulls: Vec<AddonHull>,
    tags: impl Fn(&str, &str) -> bool,
) -> Vec<(HullChoice, Option<Recipe>)> {
    let mut hulls: Vec<_> = recipes
        .into_iter()
        .enumerate()
        .map(|(kind, recipe)| {
            (
                HullChoice {
                    kind,
                    addon_id: None,
                },
                recipe,
            )
        })
        .chain(
            addon_hulls
                .into_iter()
                .map(|addon| (addon.hull, Some(addon.recipe))),
        )
        .collect();
    hulls.sort_by_key(|(hull, recipe)| build_value(hull.kind, recipe.as_ref(), &tags));
    hulls
}

pub fn quote(wood: usize, creative: bool, stock: &Stock) -> Option<(String, Vec<HullChoice>)> {
    if !selectable(wood, creative, stock) {
        return None;
    }
    let available = materials(wood, stock)?;
    let generation = API.get().map(|(resources, _, _)| resources.generation());
    let name = WOODS[wood];
    let mut body = format!(
        "Construction quotes: {name}. Main inventory: {} planks, {} white wool, {} string, {} iron nuggets, {} iron ingots.",
        available[0], available[1], available[2], available[3], available[4]
    );
    // Release sorts all registered hulls by plank-equivalent wood plus nugget-equivalent iron.
    let hulls = ordered_hulls(overrides()?, addons()?, |tag, id| {
        API.get()
            .is_some_and(|(_, tags, _)| tags.contains("item", tag, id))
    });
    let mut choices = Vec::new();
    for (hull, recipe) in hulls {
        if !buildable(&hull) {
            continue;
        }
        let kind = hull.kind;
        let (ingredients, ticks, has_materials) = if let Some(recipe) = &recipe {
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
            (
                ingredients,
                ticks,
                resolve(wood, kind, stock, creative, Some(recipe)).is_some(),
            )
        } else {
            let recipe = &RECIPES[kind];
            let [planks, wool, string, nuggets, ingots, ticks] = *recipe;
            let iron = if nuggets > 0 {
                format!(", {nuggets} iron nuggets")
            } else if ingots > 0 {
                format!(", {ingots} iron ingots")
            } else {
                String::new()
            };
            (
                format!("{planks} {name} planks, {wool} white wool, {string} string{iron}"),
                ticks,
                affordable(recipe, available, creative),
            )
        };
        let eligibility = if creative {
            "creative: no materials, 0 ticks"
        } else if has_materials {
            "materials available"
        } else {
            "materials missing"
        };
        body.push_str(&format!(
            "\n{}: {ingredients}; {ticks} ticks ({eligibility}).",
            hull.name()
        ));
        choices.push(hull);
    }
    body.push_str(
        "\nChoose a hull to start construction; the yard checks the water site and inventory again.",
    );
    (generation == API.get().map(|(resources, _, _)| resources.generation()))
        .then_some((body, choices))
}

#[cfg(test)]
mod ingredient_tests {
    use super::*;

    fn known_item(id: &str) -> bool {
        matches!(id, "minecraft:white_wool" | "ship_fixture:sail_cloth")
    }

    #[test]
    fn bare_dockyard_item_uses_its_minecraft_registry_id() {
        let recipe: Recipe =
            serde_json::from_str(r#"{"ingredients":[{"item":"white_wool","count":2}]}"#).unwrap();
        assert!(recipe.valid(known_item));
        let stock = Stock::from([("minecraft:white_wool".into(), 3)]);
        assert_eq!(
            allocate(
                &recipe.ingredients,
                "minecraft:oak_planks",
                &stock,
                |_, _| false,
            ),
            Some(vec![("minecraft:white_wool".into(), 2)]),
        );
    }

    #[test]
    fn bare_dockyard_planks_tag_still_requires_the_selected_wood() {
        let recipe: Recipe =
            serde_json::from_str(r#"{"ingredients":[{"tag":"planks","count":3}]}"#).unwrap();
        assert!(recipe.valid(known_item));
        let stock = Stock::from([
            ("minecraft:oak_planks".into(), 3),
            ("minecraft:spruce_planks".into(), 12),
        ]);
        assert_eq!(
            allocate(
                &recipe.ingredients,
                "minecraft:oak_planks",
                &stock,
                |_, _| false,
            ),
            Some(vec![("minecraft:oak_planks".into(), 3)]),
        );
        assert_eq!(
            allocate(
                &recipe.ingredients,
                "minecraft:birch_planks",
                &stock,
                |_, _| true,
            ),
            None,
        );
    }

    #[test]
    fn qualified_dockyard_ids_keep_their_registry_namespaces() {
        let recipe: Recipe = serde_json::from_str(
            r#"{"ingredients":[{"item":"ship_fixture:sail_cloth"},{"tag":"ship_fixture:planks"}]}"#,
        )
        .unwrap();
        assert!(recipe.valid(known_item));
        let stock = Stock::from([
            ("minecraft:oak_planks".into(), 8),
            ("ship_fixture:reed_board".into(), 1),
            ("ship_fixture:sail_cloth".into(), 1),
        ]);
        assert_eq!(
            allocate(
                &recipe.ingredients,
                "minecraft:oak_planks",
                &stock,
                |tag, id| tag == "ship_fixture:planks" && id == "ship_fixture:reed_board",
            ),
            Some(vec![
                ("ship_fixture:reed_board".into(), 1),
                ("ship_fixture:sail_cloth".into(), 1),
            ]),
        );
    }

    #[test]
    fn dockyard_tag_marker_cannot_bypass_selected_wood() {
        let stock = Stock::from([("minecraft:spruce_planks".into(), 3)]);
        // The host's generic tag query strips a leading '#' before lookup.
        let tags = |tag: &str, id: &str| {
            tag.strip_prefix('#').unwrap_or(tag) == "minecraft:planks"
                && id == "minecraft:spruce_planks"
        };
        let costs = |tag: &str, wood: &str| {
            let body = format!(r#"{{"ingredients":[{{"tag":"{tag}","count":3}}]}}"#);
            serde_json::from_str::<Recipe>(&body)
                .ok()
                .filter(|recipe| recipe.valid(known_item))
                .and_then(|recipe| allocate(&recipe.ingredients, wood, &stock, tags))
        };
        for tag in ["planks", "minecraft:planks"] {
            assert_eq!(costs(tag, "minecraft:oak_planks"), None);
            assert_eq!(
                costs(tag, "minecraft:spruce_planks"),
                Some(vec![("minecraft:spruce_planks".into(), 3)])
            );
        }
        assert_eq!(costs("#minecraft:planks", "minecraft:oak_planks"), None);
    }

    #[test]
    fn dockyard_qualified_tag_keeps_legal_resource_location_characters() {
        let recipe: Recipe = serde_json::from_str(
            r#"{"ingredients":[{"tag":"ship-fixture.v2:materials/wood_board-1","count":2}]}"#,
        )
        .unwrap();
        assert!(recipe.valid(known_item));
        let stock = Stock::from([("ship_fixture:reed_board".into(), 3)]);
        assert_eq!(
            allocate(
                &recipe.ingredients,
                "minecraft:oak_planks",
                &stock,
                |tag, id| {
                    tag == "ship-fixture.v2:materials/wood_board-1"
                        && id == "ship_fixture:reed_board"
                },
            ),
            Some(vec![("ship_fixture:reed_board".into(), 2)])
        );
    }

    #[test]
    fn invalid_dockyard_ingredients_do_not_become_usable_aliases() {
        // A malformed direct item must fail decoding, not just registry lookup.
        assert!(
            serde_json::from_str::<Recipe>(
                r##"{"ingredients":[{"item":"#minecraft:white_wool"}]}"##,
            )
            .is_err()
        );
        for row in [
            r#"{"item":"unknown"}"#,
            r#"{"item":"air"}"#,
            r#"{"item":"minecraft:air"}"#,
            r#"{"item":"white_wool","tag":"minecraft:planks"}"#,
            r#"{"tag":"Planks"}"#,
            r#"{"tag":" planks"}"#,
            r#"{"tag":""}"#,
            r##"{"tag":"#minecraft:planks"}"##,
            r#"{"tag":"minecraft:#planks"}"#,
            r#"{"tag":"Minecraft:planks"}"#,
            r#"{"tag":"minecraft:PLANKS"}"#,
            r#"{"tag":"minecraft:planks:extra"}"#,
            r#"{"tag":"a/b:planks"}"#,
            r#"{"tag":"minecraft:planks "}"#,
            r#"{"tag":"..:planks"}"#,
            r#"{"tag":":planks"}"#,
            r#"{"tag":"minecraft:"}"#,
        ] {
            let body = format!(r#"{{"ingredients":[{row}]}}"#);
            assert!(
                !serde_json::from_str::<Recipe>(&body).is_ok_and(|recipe| recipe.valid(known_item)),
                "unexpectedly accepted {row}",
            );
        }
    }
}
