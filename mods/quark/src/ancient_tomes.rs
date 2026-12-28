//! Quark 4.1-490 AncientTomesModule, AncientTomeItem and EnchantTome.
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    anvil::{self, AnvilRecipe, AnvilRecipes},
    container_loot::{
        self, ContainerLoot, LootResult, LootResultTransform, WeightedLootEntry, WeightedLootKind,
    },
    crafting::AnvilResult,
    enchantments::{self, Enchantments, Entry, Snapshot},
    entities::Entity,
    mobs::{self, Mobs, MobsExtension},
    resources,
};
use serde::Deserialize;

const CONFIG: &str = "ancient-tomes.json";
const TOME: &str = "quark:ancient_tome";
const TOME_ENCHANTMENTS: &str = "quark:tome_enchantments";
const BOOK: &str = "minecraft:enchanted_book";
const STORED: &str = "minecraft:stored_enchantments";
const ENCHANTMENTS: &str = "minecraft:enchantments";
const OVERLEVEL: &str = "quark:overlevel";
type Compound = HashMap<String, Value>;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    loot_tables: Vec<String>,
    item_quality: i32,
    enchant_names: Vec<String>,
    sanity_check: bool,
    normal_upgrade_cost: i32,
    limit_break_upgrade_extra_cost: i32,
    max_limit_break_levels: i32,
    combine_with_books: bool,
    overleveled_books_glow_rainbow: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            loot_tables: [
                "minecraft:chests/stronghold_library,20",
                "minecraft:chests/simple_dungeon,20",
                "minecraft:chests/bastion_treasure,25",
                "minecraft:chests/woodland_mansion,15",
                "minecraft:chests/ancient_city,4",
                "quark:misc/monster_box,5",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            item_quality: 2,
            enchant_names: [
                "feather_falling",
                "thorns",
                "sharpness",
                "smite",
                "bane_of_arthropods",
                "knockback",
                "fire_aspect",
                "looting",
                "sweeping_edge",
                "efficiency",
                "unbreaking",
                "fortune",
                "power",
                "punch",
                "luck_of_the_sea",
                "lure",
                "loyalty",
                "riptide",
                "impaling",
                "piercing",
                "density",
                "breach",
                "wind_burst",
            ]
            .into_iter()
            .map(|id| format!("minecraft:{id}"))
            .collect(),
            sanity_check: true,
            normal_upgrade_cost: 10,
            limit_break_upgrade_extra_cost: 20,
            max_limit_break_levels: 1,
            combine_with_books: true,
            overleveled_books_glow_rainbow: true,
        }
    }
}

struct Host {
    rules: Config,
    recipes: AnvilRecipes,
    loot: ContainerLoot,
    enchantments: Enchantments,
    mobs: Mobs,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled(CONFIG) {
        resources::require()?;
        return Ok(());
    }
    let rules = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    let loot = container_loot::require()?;
    loot.require_weighted_entries()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    let _ = HOST.set(Host {
        rules,
        recipes: anvil::require_recipes()?,
        loot,
        enchantments: enchantments::require()?,
        mobs,
    });
    Ok(())
}

fn loot_table_weights(settings: &[String]) -> BTreeMap<String, i32> {
    let mut weights = BTreeMap::new();
    for setting in settings {
        if let Some((table, weight)) = setting.split_once(',')
            && let Ok(weight) = weight.parse::<i32>()
            && weight > 0
        {
            // ResourceLocation.parse gives bare identifiers the default namespace.
            // Keep explicit identifiers and let the host validate resource syntax.
            let table = if table.contains(':') {
                table.to_owned()
            } else {
                format!("minecraft:{table}")
            };
            weights.insert(table, weight);
        }
    }
    weights
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, "quark:advancement/content/overlevel_enchant.json");
    };
    host.recipes.register::<Tomes>(reg)?;
    host.mobs.register_criterion_trigger(reg, OVERLEVEL)?;
    for (table, weight) in loot_table_weights(&host.rules.loot_tables) {
        host.loot.register_weighted_entry(
            reg,
            &table,
            0,
            WeightedLootEntry {
                kind: WeightedLootKind::Item {
                    id: TOME,
                    min_count: 1,
                    max_count: 1,
                },
                weight,
                quality: host.rules.item_quality,
            },
        )?;
        host.loot.register_result_transform::<Tomes>(reg, &table)?;
    }
    Ok(())
}

pub(crate) fn blank_tooltip() -> Value {
    nbt!([{"translate": "quark.misc.ancient_tome_tooltip_any", "color": "gray", "italic": 0_i8}])
}

fn tome(entry: &Entry, extra: i32) -> Option<Vec<u8>> {
    let (namespace, path) = entry.id.split_once(':')?;
    let max = entry.metadata.max_level;
    let enchantment = format!("enchantment.{namespace}.{}", path.replace('/', "."));
    let level = format!("enchantment.level.{}", max.checked_add(extra)?);
    let stored = Compound::from([(entry.id.clone(), Value::Int(max))]);
    let custom = Compound::from([(TOME_ENCHANTMENTS.to_owned(), Value::Compound(stored))]);
    fastnbt::to_bytes(&nbt!({
        "id": TOME, "count": 1,
        "components": {
            "minecraft:custom_data": custom,
            "minecraft:lore": [{
                "translate": "quark.misc.ancient_tome_tooltip",
                "with": [{"translate": enchantment}, {"translate": level}],
                "color": "gray", "italic": 0_i8
            }]
        }
    }))
    .ok()
}

struct Tomes;

impl LootResultTransform for Tomes {
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>> {
        let host = HOST.get()?;
        let indices = roll
            .stacks()
            .enumerate()
            .filter_map(|(index, stack)| {
                (crate::item_id(stack).as_deref() == Some(TOME)).then_some(index)
            })
            .collect::<Vec<_>>();
        if indices.is_empty() {
            return None;
        }
        let snapshot = host.enchantments.snapshot(None)?;
        let choices = host
            .rules
            .enchant_names
            .iter()
            .filter_map(|id| snapshot.get(id))
            .filter(|entry| !host.rules.sanity_check || entry.metadata.max_level != 1)
            .collect::<Vec<_>>();
        let mut stacks = roll.stacks().map(<[u8]>::to_vec).collect::<Vec<_>>();
        for index in indices {
            let choice = roll.next_bounded_i32(i32::try_from(choices.len()).ok()?)?;
            stacks[index] = tome(choices[choice as usize], host.rules.max_limit_break_levels)?;
        }
        Some(stacks)
    }
}

fn id(stack: &Compound) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn compound<'a>(root: &'a Compound, key: &str) -> Option<&'a Compound> {
    match root.get(key)? {
        Value::Compound(fields) => Some(fields),
        _ => None,
    }
}

fn enchantments(stack: &Compound) -> Option<&Compound> {
    let component = if id(stack)? == BOOK {
        STORED
    } else {
        ENCHANTMENTS
    };
    compound(compound(stack, "components")?, component)
}

fn tome_target(stack: &Compound) -> Option<&str> {
    let data = compound(compound(stack, "components")?, "minecraft:custom_data")?;
    let stored = compound(data, TOME_ENCHANTMENTS)?;
    (stored.len() == 1)
        .then(|| stored.keys().next().map(String::as_str))
        .flatten()
}

fn repair_cost(stack: &Compound) -> i32 {
    match compound(stack, "components")
        .and_then(|components| components.get("minecraft:repair_cost"))
    {
        Some(Value::Int(v)) => *v,
        _ => 0,
    }
}

fn level(value: &Value) -> Option<i32> {
    match value {
        Value::Int(n @ 1..=255) => Some(*n),
        _ => None,
    }
}

fn overlevel(enchants: &Compound, snapshot: &Snapshot) -> bool {
    enchants.iter().any(|(id, v)| {
        snapshot
            .get(id)
            .is_some_and(|entry| level(v).is_some_and(|n| n > entry.metadata.max_level))
    })
}

fn combine(
    mut base: Compound,
    addition: &Compound,
    name: Option<&str>,
    rules: &Config,
    snapshot: &Snapshot,
) -> Option<AnvilResult> {
    let book = id(&base)? == BOOK;
    let right = id(addition)?;
    let mut enchants = enchantments(&base).cloned().unwrap_or_default();
    let mut cost = if right == TOME {
        if book && !rules.combine_with_books {
            return None;
        }
        let target = snapshot.get(tome_target(addition)?)?;
        let current = enchants.get_mut(&target.id)?;
        let next = level(current)?.checked_add(1)?;
        let beyond = next - target.metadata.max_level;
        if beyond > rules.max_limit_break_levels || next > 255 {
            return None;
        }
        *current = Value::Int(next);
        rules.normal_upgrade_cost.checked_add(
            beyond
                .max(0)
                .checked_mul(rules.limit_break_upgrade_extra_cost)?,
        )?
    } else {
        let more = enchantments(addition);
        if !overlevel(&enchants, snapshot) && !more.is_some_and(|other| overlevel(other, snapshot))
        {
            return None;
        }
        let mut cost = repair_cost(&base).checked_add(repair_cost(addition))?;
        for value in enchants.values() {
            cost = cost.checked_add(level(value)?)?;
        }
        for (key, value) in more.into_iter().flatten() {
            let entry = snapshot.get(key)?;
            if enchants.keys().any(|held| {
                held != key
                    && snapshot
                        .get(held)
                        .is_some_and(|existing| existing.exclusive.contains(&entry.id))
            }) {
                return None;
            }
            let n = level(value)?;
            cost = cost.checked_add(n)?;
            let prior = enchants.get(key).and_then(level).unwrap_or(0);
            enchants.insert(key.clone(), Value::Int(n.max(prior)));
        }
        cost
    };
    let Value::Compound(components) = base
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    if let Some(name) = name.filter(|name| !name.is_empty())
        && !matches!(components.get("minecraft:custom_name"), Some(Value::String(current)) if current == name)
    {
        components.insert("minecraft:custom_name".into(), Value::String(name.into()));
        cost = cost.checked_add(1)?;
    }
    if book && rules.overleveled_books_glow_rainbow && overlevel(&enchants, snapshot) {
        components.insert("minecraft:rarity".into(), Value::String("epic".into()));
    }
    let key = if book { STORED } else { ENCHANTMENTS };
    components.remove(&format!("!{key}"));
    components.insert(key.into(), Value::Compound(enchants));
    Some(AnvilResult {
        result: fastnbt::to_bytes(&base).ok()?,
        levels: cost,
        base_count: 1,
        addition_count: 1,
    })
}

impl AnvilRecipe for Tomes {
    fn preview(base: &[u8], addition: &[u8], name: Option<&str>) -> Option<AnvilResult> {
        let host = HOST.get()?;
        let base: Compound = fastnbt::from_bytes(base).ok()?;
        let addition: Compound = fastnbt::from_bytes(addition).ok()?;
        if !matches!(id(&addition)?, TOME | BOOK)
            && (id(&base)? == BOOK || id(&base)? != id(&addition)?)
        {
            return None;
        }
        combine(
            base,
            &addition,
            name,
            &host.rules,
            &host.enchantments.snapshot(None)?,
        )
    }

    fn taken(player: Entity<'_>, _: &[u8], addition: &[u8], output: &[u8]) {
        // Quark's isOverlevel checks stored enchantments, so only books trigger it.
        if let Some(host) = HOST.get()
            && matches!(crate::item_id(addition).as_deref(), Some(TOME | BOOK))
            && let Ok(result) = fastnbt::from_bytes::<Compound>(output)
            && let Some(stored) = compound(&result, "components").and_then(|c| compound(c, STORED))
            && let Some(snapshot) = host.enchantments.snapshot(None)
            && overlevel(stored, &snapshot)
        {
            host.mobs.fire_criterion_trigger(player, OVERLEVEL, "{}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_loot_tables_use_minecraft_and_share_qualified_weights() {
        let entries = [
            "chests/simple_dungeon,20",
            "minecraft:chests/simple_dungeon,7",
            "chests/simple_dungeon,11",
            "chests/simple_dungeon,0",
            "minecraft:chests/simple_dungeon,-1",
            "modded:chests/simple_dungeon,3",
            "chests/stronghold_library,5",
        ]
        .map(str::to_owned);
        assert_eq!(
            loot_table_weights(&entries),
            BTreeMap::from([
                ("minecraft:chests/simple_dungeon".into(), 11),
                ("minecraft:chests/stronghold_library".into(), 5),
                ("modded:chests/simple_dungeon".into(), 3),
            ])
        );
    }

    #[test]
    fn bad_weights_are_ignored_and_invalid_keys_remain_invalid() {
        let entries = [
            "missing_weight",
            "chests/test,invalid",
            "chests/test,5,extra",
            "chests/test,2147483648",
            "invalid:Bad_Path,3",
            "Bad_Path,2",
        ]
        .map(str::to_owned);
        assert_eq!(
            loot_table_weights(&entries),
            BTreeMap::from([
                ("invalid:Bad_Path".into(), 3),
                ("minecraft:Bad_Path".into(), 2),
            ])
        );
    }
}
