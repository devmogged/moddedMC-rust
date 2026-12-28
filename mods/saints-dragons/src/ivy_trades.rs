//! `IvyTradeReloadListener`: all datapack trade sources in resource-id order.

use fastnbt::Value;
use serde_json::Value as Json;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, PoisonError},
};

use crate::{RESOURCES, ai::random};

static SOURCES: Mutex<(u64, u64, Vec<Json>)> = Mutex::new((0, 0, Vec::new()));

pub fn revision() -> Option<u64> {
    let mut sources = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
    refresh(&mut sources)?;
    Some(sources.1)
}

// Vanilla reload IDs omit the terminal .json extension before Ivy sorts them.
fn sort_trade_ids(ids: &mut [String]) {
    ids.sort_unstable_by(|a, b| {
        a.strip_suffix(".json")
            .unwrap_or(a)
            .cmp(b.strip_suffix(".json").unwrap_or(b))
    });
}

fn refresh(sources: &mut (u64, u64, Vec<Json>)) -> Option<()> {
    let resources = RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    if sources.0 != generation {
        let mut ids = resources.list("ivy_trades")?;
        sort_trade_ids(&mut ids);
        let mut fingerprint = DefaultHasher::new();
        generation.hash(&mut fingerprint);
        let roots = ids
            .into_iter()
            .filter(|id| id.ends_with(".json"))
            .filter_map(|id| {
                let bytes = resources.read(&id);
                id.hash(&mut fingerprint);
                bytes.hash(&mut fingerprint);
                let parsed = bytes
                    .and_then(|bytes| crate::dragon_loot::parse_datapack(&bytes))
                    .filter(|root| {
                        valid_source(root, crate::dragon_loot::known_item, known_enchantment)
                    });
                if parsed.is_none() {
                    moddedmc_api::warn(&format!("Saint's Dragons: invalid Ivy trade file {id}"));
                }
                parsed
            })
            .collect();
        *sources = (generation, fingerprint.finish(), roots);
    }
    Some(())
}

/// Roll a fresh set of offers after a reload or restock.
pub fn roll() -> Option<Vec<u8>> {
    let mut sources = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
    refresh(&mut sources)?;
    let recipes = sources
        .2
        .iter()
        .filter_map(|root| roll_from(root, &mut random))
        .flatten()
        .collect();
    fastnbt::to_bytes(&Value::Compound(
        [("Recipes".to_owned(), Value::List(recipes))].into(),
    ))
    .ok()
}

// Check the host registry through its existing enchantment component decoder.
fn known_enchantment(id: &str) -> bool {
    let Some(stacks) = crate::STACKS.get() else {
        return false;
    };
    let probe = Value::Compound(
        [
            ("id".to_owned(), Value::String("minecraft:book".to_owned())),
            ("count".to_owned(), Value::Int(1)),
            (
                "components".to_owned(),
                Value::Compound(
                    [(
                        "minecraft:enchantments".to_owned(),
                        Value::Compound([(id.to_owned(), Value::Int(1))].into()),
                    )]
                    .into(),
                ),
            ),
        ]
        .into(),
    );
    fastnbt::to_bytes(&probe)
        .ok()
        .is_some_and(|bytes| stacks.component(&bytes, "minecraft:enchantments").is_some())
}

fn valid_source(
    root: &Json,
    item_exists: impl Fn(&str) -> bool,
    enchantment_exists: impl Fn(&str) -> bool,
) -> bool {
    let valid_stack = |spec: &Json| {
        crate::dragon_loot::id(spec.get("item").unwrap_or(&Json::Null))
            .is_some_and(|id| item_exists(&id))
            && spec.get("enchantments").is_none_or(|entries| {
                entries.as_array().is_some_and(|entries| {
                    entries.iter().all(|entry| {
                        crate::dragon_loot::id(entry.get("id").unwrap_or(&Json::Null))
                            .is_some_and(|id| enchantment_exists(&id))
                            && entry
                                .get("level")
                                .is_none_or(|v| crate::dragon_loot::integer(v).is_some())
                            && entry.get("chance").is_none_or(|v| v.as_f64().is_some())
                    })
                })
            })
            && stack(spec, &mut |_| 0).is_some()
    };
    let valid_trade = |trade: &Json| {
        trade.get("cost_a").is_some_and(&valid_stack)
            && trade.get("cost_b").is_none_or(&valid_stack)
            && trade
                .get("max_uses")
                .is_none_or(|v| crate::dragon_loot::integer(v).is_some())
            && trade
                .get("xp")
                .is_none_or(|v| crate::dragon_loot::integer(v).is_some())
            && trade
                .get("price_multiplier")
                .is_none_or(|v| v.as_f64().is_some())
            && if let Some(results) = trade.get("results") {
                results.as_array().is_some_and(|entries| {
                    !entries.is_empty()
                        && entries
                            .iter()
                            .all(|entry| valid_weight(entry) && valid_stack(entry))
                })
            } else {
                trade.get("result").is_some_and(&valid_stack)
            }
    };
    let trades = root.get("trades").map(Json::as_array);
    let pools = root.get("pools").map(Json::as_array);
    if trades == Some(None) || pools == Some(None) {
        return false;
    }
    let trades = trades.flatten().map_or(&[][..], Vec::as_slice);
    let pools = pools.flatten().map_or(&[][..], Vec::as_slice);
    (!trades.is_empty() || !pools.is_empty())
        && trades.iter().all(valid_trade)
        && pools.iter().all(|pool| {
            pool.get("entries")
                .and_then(Json::as_array)
                .is_some_and(|entries| {
                    let rolls = pool
                        .get("rolls")
                        .map_or(Some(1), crate::dragon_loot::integer);
                    rolls.is_some_and(|rolls| rolls > 0 && rolls as usize <= entries.len())
                        && entries.iter().all(|entry| {
                            valid_weight(entry) && valid_trade(entry.get("trade").unwrap_or(entry))
                        })
                })
        })
}

fn valid_weight(entry: &Json) -> bool {
    weight(entry).is_some()
}

fn weight(entry: &Json) -> Option<u64> {
    let value = entry
        .get("weight")
        .map_or(Some(1), crate::dragon_loot::integer)?;
    (value > 0).then_some(value as u64)
}

fn roll_from(root: &Json, rng: &mut dyn FnMut(u64) -> u64) -> Option<Vec<Value>> {
    let mut recipes = Vec::new();
    for trade in root
        .get("trades")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        recipes.push(offer(trade, rng)?);
    }
    for pool in root
        .get("pools")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let rolls = pool
            .get("rolls")
            .map_or(Some(1), crate::dragon_loot::integer)?;
        let mut entries: Vec<&Json> = pool.get("entries")?.as_array()?.iter().collect();
        for _ in 0..rolls {
            let total: u64 = entries.iter().map(|entry| weight(entry).unwrap_or(0)).sum();
            if total == 0 {
                break;
            }
            let mut left = rng(total);
            let index = entries
                .iter()
                .position(|entry| {
                    let w = weight(entry).unwrap_or(0);
                    let hit = left < w;
                    left = left.saturating_sub(w);
                    hit
                })
                .unwrap_or(entries.len() - 1);
            let entry = entries.remove(index);
            recipes.push(offer(entry.get("trade").unwrap_or(entry), rng)?);
        }
    }
    // IvyTradeRegistry.java:105-117,225-232 adds even an empty rolled result in 1.20.1.
    // Java 26.3 ItemStack.STREAM_CODEC cannot encode it; omit that offer, without rerolling.
    // ItemCost.STREAM_CODEC can send zero or air, but ItemCost.CODEC (the saved
    // Offers ABI) requires a positive count and Item.CODEC excludes air. The
    // native 26.3 merchant also clamps the required primary payment to at least
    // one. Do not turn the 1.20.1 empty payment into a different, paid trade.
    recipes.retain(|recipe| {
        matches!(recipe, Value::Compound(fields)
            if !empty_stack(&fields["sell"]) && !empty_stack(&fields["buy"]))
    });
    Some(recipes)
}

fn empty_stack(stack: &Value) -> bool {
    matches!(stack, Value::Compound(fields) if fields.get("count") == Some(&Value::Int(0))
        || matches!(fields.get("id"), Some(Value::String(id)) if id == "minecraft:air"))
}

fn offer(trade: &Json, rng: &mut dyn FnMut(u64) -> u64) -> Option<Value> {
    let mut recipe = Vec::new();
    // Java creates the optional second stack first and omits it when empty.
    if let Some(cost_b) = trade.get("cost_b") {
        let stack = stack(cost_b, rng)?;
        if !empty_stack(&stack) {
            recipe.push(("buyB".to_owned(), stack));
        }
    }
    recipe.push(("buy".to_owned(), stack(trade.get("cost_a")?, rng)?));
    let sell = match trade.get("results").and_then(Json::as_array) {
        Some(results) => {
            let mut left = rng(results
                .iter()
                .map(|entry| weight(entry).unwrap_or(0))
                .sum::<u64>()
                .max(1));
            let pick = results
                .iter()
                .find(|entry| {
                    let w = weight(entry).unwrap_or(0);
                    let hit = left < w;
                    left = left.saturating_sub(w);
                    hit
                })
                .or(results.last())?;
            stack(pick, rng)?
        }
        None => stack(trade.get("result")?, rng)?,
    };
    let int = |key: &str, default: i32| {
        trade
            .get(key)
            .and_then(crate::dragon_loot::integer)
            .unwrap_or(default)
    };
    recipe.extend([
        ("sell".to_owned(), sell),
        ("maxUses".to_owned(), Value::Int(int("max_uses", 5))),
        ("uses".to_owned(), Value::Int(0)),
        // Ivy has no trade levels and `rewardTradeXp` does nothing.
        ("xp".to_owned(), Value::Int(0)),
        ("rewardExp".to_owned(), Value::Byte(0)),
        (
            "priceMultiplier".to_owned(),
            Value::Float(
                trade
                    .get("price_multiplier")
                    .and_then(Json::as_f64)
                    .unwrap_or(0.05) as f32,
            ),
        ),
        ("specialPrice".to_owned(), Value::Int(0)),
        ("demand".to_owned(), Value::Int(0)),
    ]);
    Some(Value::Compound(recipe.into_iter().collect()))
}

/// A saved item stack: the id, a count from a number or `{min, max}`, and enchantments that
/// each apply with their `chance`.
fn stack(spec: &Json, rng: &mut dyn FnMut(u64) -> u64) -> Option<Value> {
    let id = crate::dragon_loot::id(spec.get("item")?)?;
    let count = match spec.get("count") {
        None => 1,
        Some(Json::Object(range)) => {
            let min = range
                .get("min")
                .map_or(Some(1), crate::dragon_loot::integer)?;
            let max = range
                .get("max")
                .map_or(Some(min), crate::dragon_loot::integer)?;
            if min < 0 || max < min {
                return None;
            }
            if min == max {
                min
            } else {
                min + rng((i64::from(max) - i64::from(min) + 1) as u64) as i32
            }
        }
        Some(count) => crate::dragon_loot::integer(count).filter(|count| *count >= 0)?,
    };
    let mut item = vec![
        ("id".to_owned(), Value::String(id)),
        ("count".to_owned(), Value::Int(count)),
    ];
    let levels: Vec<(String, Value)> = spec
        .get("enchantments")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter(|enchantment| {
            let chance = enchantment
                .get("chance")
                .and_then(Json::as_f64)
                .unwrap_or(1.0);
            // RandomSource.nextFloat uses 24 bits, and Java includes equality.
            (rng(1 << 24) as f32) / ((1 << 24) as f32) <= chance as f32
        })
        .filter_map(|enchantment| {
            Some((
                crate::dragon_loot::id(enchantment.get("id")?)?,
                Value::Int(
                    enchantment
                        .get("level")
                        .and_then(crate::dragon_loot::integer)
                        .unwrap_or(1),
                ),
            ))
        })
        .collect();
    if !levels.is_empty() {
        item.push((
            "components".to_owned(),
            Value::Compound(
                [(
                    "minecraft:enchantments".to_owned(),
                    Value::Compound(levels.into_iter().collect()),
                )]
                .into(),
            ),
        ));
    }
    Some(Value::Compound(item.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::sort_trade_ids;

    #[test]
    fn ivy_trades_sort_by_reload_id_without_terminal_json_suffix() {
        let mut ids = [
            "qa:ivy_trades/a/child.json",
            "qa:ivy_trades/a-.json",
            "zz:ivy_trades/a.json",
            "qa:ivy_trades/a.json.json",
            "qa:ivy_trades/a.json",
            "other:ivy_trades/z.json",
        ]
        .map(str::to_owned);
        sort_trade_ids(&mut ids);
        assert_eq!(
            ids,
            [
                "other:ivy_trades/z.json",
                "qa:ivy_trades/a.json",
                "qa:ivy_trades/a-.json",
                "qa:ivy_trades/a.json.json",
                "qa:ivy_trades/a/child.json",
                "zz:ivy_trades/a.json",
            ]
            .map(str::to_owned)
        );
    }
}
