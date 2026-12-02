//! Stack-preserving crafting transforms for the 10.18 heraldry recipe.
use crate::catalog;
use fastnbt::Value;
use moddedmc_api::crafting::{Finish, Finished};
use std::collections::HashMap;

// Finishers are scoped to the native module id, not the original item namespace.
pub const RECIPE: &str = "epic-knights:heraldry_recipes";
const PATTERNS: &str = "minecraft:banner_patterns";
const BASE: &str = "minecraft:base_color";
const COLORS: &[&str] = &[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const PAINTABLE: &[&str] = &[
    "heatershield",
    "tartsche",
    "ellipticalshield",
    "roundshield",
    "pavese",
    "kiteshield",
];
type Tag = HashMap<String, Value>;

fn id(stack: &Tag) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn components(stack: &Tag) -> Option<Option<&Tag>> {
    match stack.get("components") {
        None => Some(None),
        Some(Value::Compound(tag)) => Some(Some(tag)),
        _ => None,
    }
}

fn components_mut(stack: &mut Tag) -> Option<&mut Tag> {
    match stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    {
        Value::Compound(tag) => Some(tag),
        _ => None,
    }
}

fn banner_color(item: &str) -> Option<&str> {
    let color = item.strip_prefix("minecraft:")?.strip_suffix("_banner")?;
    COLORS.contains(&color).then_some(color)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Shield,
    Surcoat,
    Caparison,
}

fn target(item: &str) -> Option<Target> {
    if let Some(path) = item.strip_prefix("magistuarmory:") {
        if let Some((tier, shield)) = path.split_once('_')
            && PAINTABLE.contains(&shield)
            && catalog::TIERS.iter().any(|t| t.id == tier)
        {
            return Some(Target::Shield);
        }
        if matches!(path, "barding" | "chainmail_horse_armor") {
            return Some(Target::Caparison);
        }
        if catalog::ARMOR
            .iter()
            .any(|a| a.id == path && a.slot == "chest")
        {
            return Some(Target::Surcoat);
        }
    } else if let Some(path) = item.strip_prefix("minecraft:") {
        if matches!(
            path,
            "leather_horse_armor"
                | "iron_horse_armor"
                | "golden_horse_armor"
                | "diamond_horse_armor"
        ) {
            return Some(Target::Caparison);
        }
        if matches!(
            path,
            "leather_chestplate"
                | "chainmail_chestplate"
                | "copper_chestplate"
                | "iron_chestplate"
                | "golden_chestplate"
                | "diamond_chestplate"
                | "netherite_chestplate"
        ) {
            return Some(Target::Surcoat);
        }
    }
    None
}

fn patterns(tag: Option<&Tag>) -> Option<Option<Value>> {
    match tag.and_then(|t| t.get(PATTERNS)) {
        None => Some(None),
        Some(Value::List(layers)) if layers.len() <= 64 && layers.iter().all(|layer| {
            matches!(layer, Value::Compound(c) if matches!(c.get("pattern"), Some(Value::String(p)) if !p.is_empty()) && matches!(c.get("color"), Some(Value::String(color)) if COLORS.contains(&color.as_str())))
        }) => Some(Some(Value::List(layers.clone()))),
        _ => None,
    }
}

fn apply(grid: &[&[u8]]) -> Option<Vec<u8>> {
    let mut banner = None;
    let mut equipment = None;
    for bytes in grid.iter().filter(|bytes| !bytes.is_empty()) {
        let stack: Tag = fastnbt::from_bytes(bytes).ok()?;
        let item = id(&stack)?;
        if let Some(color) = banner_color(item) {
            if banner.is_some() {
                return None;
            }
            banner = Some((color.to_owned(), patterns(components(&stack)?)?));
        } else {
            let kind = target(item)?;
            if equipment.is_some() {
                return None;
            }
            if matches!(patterns(components(&stack)?)?, Some(Value::List(layers)) if !layers.is_empty())
            {
                return None;
            }
            equipment = Some((stack, kind));
        }
    }
    let (color, layers) = banner?;
    let (mut result, kind) = equipment?;
    result.insert("count".into(), Value::Int(1));
    let item = id(&result)?.to_owned();
    let data = components_mut(&mut result)?;
    data.remove(&format!("!{BASE}"));
    data.insert(BASE.into(), Value::String(color.clone()));
    if let Some(layers) = layers {
        data.remove(&format!("!{PATTERNS}"));
        data.insert(PATTERNS.into(), layers);
    }
    if kind != Target::Shield {
        // Preserve an explicit name as the translated suffix argument. For
        // unnamed items use the native item translation key.
        let old_name = data
            .get("minecraft:custom_name")
            .cloned()
            .unwrap_or_else(|| {
                let (namespace, path) = item.split_once(':').unwrap_or(("minecraft", &item));
                crate::map([("translate", crate::text(format!("item.{namespace}.{path}")))])
            });
        let variant = if kind == Target::Surcoat {
            "withsurcoat"
        } else {
            "withcaparison"
        };
        data.remove("!minecraft:custom_name");
        data.insert(
            "minecraft:custom_name".into(),
            crate::map([
                (
                    "translate",
                    crate::text(format!("magistuarmory.{variant}.{color}")),
                ),
                ("with", Value::List(vec![old_name])),
            ]),
        );
    }
    fastnbt::to_bytes(&result).ok()
}

pub fn finish(input: &Finish<'_>) -> Option<Finished> {
    if input.recipe != RECIPE {
        return None;
    }
    Some(Finished {
        result: apply(&input.grid)?,
        remainders: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(item: &str, components: Tag) -> Vec<u8> {
        fastnbt::to_bytes(&Tag::from([
            ("id".into(), crate::text(item)),
            ("count".into(), Value::Int(1)),
            ("components".into(), Value::Compound(components)),
        ]))
        .unwrap()
    }

    #[test]
    fn banner_transfer_preserves_exact_shield_components() {
        let layers = Value::List(vec![crate::map([
            ("pattern", crate::text("minecraft:cross")),
            ("color", crate::text("white")),
        ])]);
        let banner = stack(
            "minecraft:red_banner",
            Tag::from([(PATTERNS.into(), layers.clone())]),
        );
        let shield = stack(
            "magistuarmory:steel_kiteshield",
            Tag::from([
                ("minecraft:damage".into(), Value::Int(17)),
                ("minecraft:custom_name".into(), crate::text("Sentinel")),
            ]),
        );
        let bytes = apply(&[&banner, &[], &shield]).unwrap();
        let result: Tag = fastnbt::from_bytes(&bytes).unwrap();
        let data = components(&result).unwrap().unwrap();
        assert_eq!(id(&result), Some("magistuarmory:steel_kiteshield"));
        assert_eq!(data[BASE], crate::text("red"));
        assert_eq!(data[PATTERNS], layers);
        assert_eq!(data["minecraft:damage"], Value::Int(17));
        assert_eq!(data["minecraft:custom_name"], crate::text("Sentinel"));
        assert!(apply(&[&banner, &bytes]).is_none());
    }

    #[test]
    fn nonpaintable_or_extra_ingredients_rejected() {
        let banner = stack("minecraft:blue_banner", Tag::new());
        for item in [
            "magistuarmory:steel_buckler",
            "magistuarmory:corruptedroundshield",
            "magistuarmory:fake_heatershield",
            "minecraft:iron_helmet",
        ] {
            assert!(apply(&[&banner, &stack(item, Tag::new())]).is_none());
        }
        let armor = stack("magistuarmory:jousting_chestplate", Tag::new());
        assert!(apply(&[&banner, &armor, &banner]).is_none());
        let bytes = apply(&[&armor, &banner]).unwrap();
        let tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            components(&tag).unwrap().unwrap()[BASE],
            crate::text("blue")
        );
    }
}
