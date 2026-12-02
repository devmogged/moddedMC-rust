//! Stack-preserving crafting transforms for the 10.18 heraldry recipe.
use crate::catalog;
use fastnbt::Value;
use moddedmc_api::crafting::{Finish, Finished};
use std::collections::HashMap;

// Finishers are scoped to the native module id, not the original item namespace.
pub const RECIPE: &str = "epic-knights:heraldry_recipes";
pub const DECORATION_RECIPE: &str = "epic-knights:armor_decoration_recipes";
pub const REMOVE_RECIPE: &str = "epic-knights:decoration_remove_recipes";
const CUSTOM_DATA: &str = "minecraft:custom_data";
const DECORATIONS: &str = "magistuarmory:armor_decoration";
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

fn wearable_decoration(path: &str) -> bool {
    matches!(
        path,
        "crown_decoration" | "flowercrown_decoration" | "minicrown_decoration"
    )
}

fn decoration_slot(path: &str) -> Option<&'static str> {
    if !catalog::DECORATIONS.contains(&path) && !wearable_decoration(path) {
        return None;
    }
    Some(
        if matches!(
            path,
            "hood_decoration" | "ecranche_decoration" | "rondel_decoration"
        ) {
            "chest"
        } else {
            "head"
        },
    )
}

fn armor_slot(item: &str) -> Option<&'static str> {
    if let Some(path) = item.strip_prefix("magistuarmory:") {
        return catalog::ARMOR
            .iter()
            .find(|armor| armor.id == path)
            .map(|armor| armor.slot);
    }
    let (material, piece) = item.strip_prefix("minecraft:")?.rsplit_once('_')?;
    if !matches!(
        material,
        "leather" | "chainmail" | "copper" | "iron" | "golden" | "diamond" | "netherite"
    ) {
        return None;
    }
    match piece {
        "helmet" => Some("head"),
        "chestplate" => Some("chest"),
        "leggings" => Some("legs"),
        "boots" => Some("feet"),
        _ => None,
    }
}

// Source defaults use map colors (not dye RGB values), and the stored
// decoration tint is opaque ARGB. A plain minicrown has its own sentinel.
pub(crate) fn decoration_default_color(path: &str) -> Option<i32> {
    decoration_slot(path)?;
    Some(match path {
        "gazelle_horns_decoration"
        | "duck_decoration"
        | "bullhorns_decoration"
        | "antlers_decoration"
        | "demon_horns_decoration"
        | "rondel_decoration"
        | "cat_ears_decoration"
        | "minicrown_decoration" => return None,
        "horse_decoration" => 10441252,
        "dragon_decoration" => 5000268,
        "bear_decoration" => 6704179,
        "lily_decoration" => 16445005,
        "lion_decoration" | "griffin_decoration" => 0xfbc237,
        "big_plume_decoration" => -10092544,
        "ecranche_decoration" => 0xdfdfdf,
        "crown_decoration" => 5013401,
        _ => 0xffffff,
    })
}

fn decoration_color(path: &str, stack: &Tag) -> Option<(bool, i32)> {
    let Some(default) = decoration_default_color(path) else {
        return Some((path == "minicrown_decoration", 1));
    };
    let color = match components(stack)?.and_then(|data| data.get("minecraft:dyed_color")) {
        Some(Value::Int(color)) => *color,
        None => default,
        _ => return None,
    };
    Some((true, color | 0xff000000u32 as i32))
}

fn apply_decoration(grid: &[&[u8]]) -> Option<Vec<u8>> {
    let mut armor = None;
    let mut decoration = None;
    let mut wearable = None;
    for bytes in grid.iter().filter(|bytes| !bytes.is_empty()) {
        let stack: Tag = fastnbt::from_bytes(bytes).ok()?;
        let item = id(&stack)?;
        let path = item.strip_prefix("magistuarmory:").unwrap_or("");
        let target = if wearable_decoration(path) {
            &mut wearable
        } else if decoration_slot(path).is_some() {
            &mut decoration
        } else if armor_slot(item).is_some() {
            &mut armor
        } else {
            return None;
        };
        if target.replace(stack).is_some() {
            return None;
        }
    }
    if let Some(wearable) = wearable {
        match (&armor, &decoration) {
            (None, Some(_)) => armor = Some(wearable),
            (Some(_), None) => decoration = Some(wearable),
            _ => return None,
        }
    }
    let mut armor = armor?;
    let decoration = decoration?;
    let path = id(&decoration)?.strip_prefix("magistuarmory:")?;
    if armor_slot(id(&armor)?) != decoration_slot(path) {
        return None;
    }
    let name = format!("magistuarmory:{}", path.strip_suffix("_decoration")?);
    let (dyeable, color) = decoration_color(path, &decoration)?;
    let entry = crate::map([
        ("name", crate::text(&name)),
        ("dyeable", Value::Byte(i8::from(dyeable))),
        ("color", Value::Int(color)),
    ]);
    armor.insert("count".into(), Value::Int(1));
    let armor_id = id(&armor)?.to_owned();
    let data = components_mut(&mut armor)?;
    data.remove("!minecraft:custom_data");
    let Value::Compound(custom) = data
        .entry(CUSTOM_DATA.into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    let Value::Compound(decorations) = custom
        .entry(DECORATIONS.into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    let Value::List(items) = decorations
        .entry("Items".into())
        .or_insert_with(|| Value::List(Vec::new()))
    else {
        return None;
    };
    if items.len() >= 8 || items.iter().any(|item| !matches!(item, Value::Compound(fields) if matches!(fields.get("name"), Some(Value::String(_))))) {
        return None;
    }
    let first = items.is_empty();
    if let Some(previous) = items.iter_mut().find(|item| matches!(item, Value::Compound(fields) if fields.get("name") == Some(&crate::text(&name)))) {
        *previous = entry;
    } else {
        items.push(entry);
    }
    if first {
        // Use a literal prefix so the name also works on an unmodified client.
        // Preserve the existing text component rather than flattening its style.
        let original = data
            .get("minecraft:custom_name")
            .cloned()
            .unwrap_or_else(|| {
                if let Some(path) = armor_id.strip_prefix("magistuarmory:") {
                    crate::text(crate::label(path))
                } else {
                    let key = armor_id.replace(':', ".");
                    crate::map([("translate", crate::text(format!("item.{key}")))])
                }
            });
        let original = match original {
            Value::String(text) => crate::map([("text", crate::text(text))]),
            Value::Compound(_) => original,
            Value::List(parts) => {
                crate::map([("text", crate::text("")), ("extra", Value::List(parts))])
            }
            _ => return None,
        };
        data.remove("!minecraft:custom_name");
        data.insert(
            "minecraft:custom_name".into(),
            crate::map([
                ("text", crate::text("Decorated ")),
                ("extra", Value::List(vec![original])),
            ]),
        );
    }
    fastnbt::to_bytes(&armor).ok()
}

fn removable(item: &str) -> bool {
    if armor_slot(item).is_some() || target(item).is_some() || item == "minecraft:shield" {
        return true;
    }
    let Some(path) = item.strip_prefix("magistuarmory:") else {
        return false;
    };
    path == catalog::CORRUPTED.id
        || path.split_once('_').is_some_and(|(tier, kind)| {
            catalog::TIERS.iter().any(|t| t.id == tier)
                && catalog::SHIELDS.iter().any(|s| s.id == kind)
        })
}

fn new_stack(item: &str, data: Tag) -> Tag {
    Tag::from([
        ("id".into(), crate::text(item)),
        ("count".into(), Value::Int(1)),
        ("components".into(), Value::Compound(data)),
    ])
}

fn remove_decorations(grid: &[&[u8]]) -> Option<Vec<u8>> {
    let mut present = grid.iter().filter(|bytes| !bytes.is_empty());
    let mut armor: Tag = fastnbt::from_bytes(present.next()?).ok()?;
    if present.next().is_some() || !removable(id(&armor)?) {
        return None;
    }
    armor.insert("count".into(), Value::Int(1));
    let data = components_mut(&mut armor)?;
    let layers = patterns(Some(data))?;
    let base = match data.get(BASE) {
        Some(Value::String(color)) if COLORS.contains(&color.as_str()) => Some(color.clone()),
        None => None,
        _ => return None,
    };
    let mut decorations = Vec::new();
    if let Some(custom) = data.get_mut(CUSTOM_DATA) {
        let Value::Compound(custom) = custom else {
            return None;
        };
        if let Some(value) = custom.remove(DECORATIONS) {
            let Value::Compound(value) = value else {
                return None;
            };
            let Some(Value::List(items)) = value.get("Items") else {
                return None;
            };
            if items.len() > 8 {
                return None;
            }
            for entry in items.iter().rev() {
                let Value::Compound(entry) = entry else {
                    return None;
                };
                let Some(Value::String(name)) = entry.get("name") else {
                    return None;
                };
                let path = format!("{}_decoration", name.strip_prefix("magistuarmory:")?);
                decoration_slot(&path)?;
                let mut tint = Tag::new();
                if decoration_default_color(&path).is_some() {
                    let Some(Value::Int(color)) = entry.get("color") else {
                        return None;
                    };
                    tint.insert("minecraft:dyed_color".into(), Value::Int(color & 0xffffff));
                }
                decorations.push(new_stack(&format!("magistuarmory:{path}"), tint));
            }
        }
        if custom.is_empty() {
            data.remove(CUSTOM_DATA);
        }
    }
    // A painted blank banner still has a base color. Do not manufacture a
    // banner when malformed saved patterns have no corresponding base.
    if base.is_none() && layers.is_some() {
        return None;
    }
    if base.is_none() && decorations.is_empty() {
        return None;
    }
    let mut recovered = Vec::new();
    if let Some(base) = base {
        let mut banner_data = Tag::new();
        if let Some(layers) = layers {
            banner_data.insert(PATTERNS.into(), layers);
        }
        recovered.push(new_stack(&format!("minecraft:{base}_banner"), banner_data));
    }
    recovered.extend(decorations);
    for key in [PATTERNS, BASE, "minecraft:custom_name"] {
        data.remove(key);
        data.remove(&format!("!{key}"));
    }
    recovered.push(armor);
    let items = recovered
        .into_iter()
        .enumerate()
        .map(|(slot, item)| {
            crate::map([
                ("slot", Value::Int(slot as i32)),
                ("item", Value::Compound(item)),
            ])
        })
        .collect();
    fastnbt::to_bytes(&new_stack(
        crate::bag::ID,
        Tag::from([("minecraft:container".into(), Value::List(items))]),
    ))
    .ok()
}

pub fn finish(input: &Finish<'_>) -> Option<Finished> {
    Some(Finished {
        result: match input.recipe {
            RECIPE => apply(&input.grid)?,
            DECORATION_RECIPE => apply_decoration(&input.grid)?,
            REMOVE_RECIPE => remove_decorations(&input.grid)?,
            _ => return None,
        },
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

    #[test]
    fn decoration_replaces_tint_without_losing_armor_data() {
        let armor = stack(
            "magistuarmory:stechhelm",
            Tag::from([
                ("minecraft:damage".into(), Value::Int(17)),
                (CUSTOM_DATA.into(), crate::map([("other", Value::Int(42))])),
            ]),
        );
        let plume = stack("magistuarmory:big_plume_decoration", Tag::new());
        let attached = apply_decoration(&[&armor, &plume]).unwrap();
        let recolored = stack(
            "magistuarmory:big_plume_decoration",
            Tag::from([("minecraft:dyed_color".into(), Value::Int(0x123456))]),
        );
        let result: Tag =
            fastnbt::from_bytes(&apply_decoration(&[&recolored, &attached]).unwrap()).unwrap();
        let data = components(&result).unwrap().unwrap();
        assert_eq!(data["minecraft:damage"], Value::Int(17));
        let Value::Compound(custom) = &data[CUSTOM_DATA] else {
            panic!("custom data")
        };
        assert_eq!(custom["other"], Value::Int(42));
        assert_eq!(
            custom[DECORATIONS],
            crate::map([(
                "Items",
                Value::List(vec![crate::map([
                    ("name", crate::text("magistuarmory:big_plume")),
                    ("dyeable", Value::Byte(1)),
                    ("color", Value::Int(0xff123456u32 as i32)),
                ])])
            )])
        );
    }

    #[test]
    fn removal_returns_banner_reverse_decorations_and_stripped_armor() {
        let armor = stack(
            "magistuarmory:stechhelm",
            Tag::from([
                ("minecraft:damage".into(), Value::Int(17)),
                (CUSTOM_DATA.into(), crate::map([("other", Value::Int(42))])),
            ]),
        );
        let plume = stack(
            "magistuarmory:big_plume_decoration",
            Tag::from([("minecraft:dyed_color".into(), Value::Int(0x123456))]),
        );
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let decorated = apply_decoration(&[&armor, &plume]).unwrap();
        let decorated = apply_decoration(&[&decorated, &duck]).unwrap();
        let mut tag: Tag = fastnbt::from_bytes(&decorated).unwrap();
        let data = components_mut(&mut tag).unwrap();
        data.insert(BASE.into(), crate::text("blue"));
        let layers = Value::List(vec![crate::map([
            ("pattern", crate::text("minecraft:cross")),
            ("color", crate::text("white")),
        ])]);
        data.insert(PATTERNS.into(), layers.clone());
        let decorated = fastnbt::to_bytes(&tag).unwrap();
        let bag = remove_decorations(&[&decorated]).unwrap();
        let outputs = crate::bag::contents(&bag).unwrap();
        let outputs: Vec<Tag> = outputs
            .iter()
            .map(|bytes| fastnbt::from_bytes(bytes).unwrap())
            .collect();
        assert_eq!(
            outputs
                .iter()
                .map(|tag| id(tag).unwrap())
                .collect::<Vec<_>>(),
            [
                "minecraft:blue_banner",
                "magistuarmory:duck_decoration",
                "magistuarmory:big_plume_decoration",
                "magistuarmory:stechhelm"
            ]
        );
        assert_eq!(components(&outputs[0]).unwrap().unwrap()[PATTERNS], layers);
        assert_eq!(
            components(&outputs[2]).unwrap().unwrap()["minecraft:dyed_color"],
            Value::Int(0x123456)
        );
        assert_eq!(
            components(&outputs[3]).unwrap().unwrap()["minecraft:damage"],
            Value::Int(17)
        );
        assert_eq!(
            components(&outputs[3]).unwrap().unwrap()[CUSTOM_DATA],
            crate::map([("other", Value::Int(42))])
        );
        assert!(
            !components(&outputs[3])
                .unwrap()
                .unwrap()
                .contains_key("minecraft:custom_name")
        );
        assert!(remove_decorations(&[&armor]).is_none());
        assert!(remove_decorations(&[&decorated, &duck]).is_none());
    }

    #[test]
    fn decoration_names_and_default_tints_survive_additional_decorations() {
        assert_eq!(decoration_default_color("horse_decoration"), Some(10441252));
        assert_eq!(decoration_default_color("duck_decoration"), None);
        assert_eq!(decoration_default_color("minicrown_decoration"), None);
        assert_eq!(decoration_default_color("unknown_decoration"), None);
        let original = crate::map([("text", crate::text("Sentinel")), ("bold", Value::Byte(1))]);
        let armor = stack(
            "minecraft:iron_helmet",
            Tag::from([("minecraft:custom_name".into(), original.clone())]),
        );
        let plume = stack("magistuarmory:big_plume_decoration", Tag::new());
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let attached = apply_decoration(&[&armor, &plume]).unwrap();
        let twice = apply_decoration(&[&attached, &duck]).unwrap();
        let result: Tag = fastnbt::from_bytes(&twice).unwrap();
        assert_eq!(
            components(&result).unwrap().unwrap()["minecraft:custom_name"],
            crate::map([
                ("text", crate::text("Decorated ")),
                ("extra", Value::List(vec![original])),
            ])
        );
    }

    #[test]
    fn decoration_slot_wearable_and_capacity_rules() {
        let helmet = stack("minecraft:iron_helmet", Tag::new());
        let chest = stack("minecraft:iron_chestplate", Tag::new());
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        let crown = stack("magistuarmory:crown_decoration", Tag::new());
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        assert!(apply_decoration(&[&helmet, &hood]).is_none());
        assert!(apply_decoration(&[&chest, &hood]).is_some());
        assert!(apply_decoration(&[&helmet, &crown]).is_some());
        assert!(apply_decoration(&[&crown, &duck]).is_some());
        assert!(apply_decoration(&[&crown, &crown]).is_none());
        assert!(apply_decoration(&[&helmet, &crown, &duck]).is_none());
        let mut result = helmet;
        for path in catalog::DECORATIONS
            .iter()
            .filter(|path| decoration_slot(path) == Some("head"))
            .take(8)
        {
            result = apply_decoration(&[
                &result,
                &stack(&format!("magistuarmory:{path}"), Tag::new()),
            ])
            .unwrap();
        }
        assert!(apply_decoration(&[&result, &duck]).is_none());
    }
}
