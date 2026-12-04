//! Released dockyard recipe costs and inventory quotes.
use crate::ship::{TYPES, WOODS};
use moddedmc_api::entities::Entity;
use std::collections::HashMap;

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

// Only the chosen wood matches the recipe's planks tag, even when the
// player carries other plank types. The source uses main inventory only.
fn plank(wood: usize) -> Option<String> {
    Some(format!("minecraft:{}_planks", WOODS.get(wood)?))
}

pub(crate) fn recipe(wood: usize, kind: usize) -> Option<(Vec<(String, u32)>, u32)> {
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

pub fn quote(wood: usize, creative: bool, stock: &Stock) -> Option<String> {
    if !selectable(wood, creative, stock) {
        return None;
    }
    let available = materials(wood, stock)?;
    let name = WOODS[wood];
    let mut body = format!(
        "Default construction quotes: {name}. Main inventory: {} planks, {} white wool, {} string, {} iron nuggets, {} iron ingots.",
        available[0], available[1], available[2], available[3], available[4]
    );
    let mut kinds: [usize; TYPES.len()] = std::array::from_fn(|i| i);
    // Release sorts by plank-equivalent wood plus nugget-equivalent iron.
    kinds.sort_by_key(|&i| RECIPES[i][0] + RECIPES[i][3] + 9 * RECIPES[i][4]);
    for kind in kinds {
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
    Some(body)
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
        let body = quote(0, false, &stock).unwrap();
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
                .contains("creative: no materials, 0 ticks")
        );
        assert!(!selectable(WOODS.len(), true, &stock));
    }
}
