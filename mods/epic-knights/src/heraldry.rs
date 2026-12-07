//! Stack-preserving crafting transforms for the 10.18 heraldry recipe.
use crate::catalog;
use fastnbt::Value;
use moddedmc_api::crafting::{Finish, Finished};
use std::collections::HashMap;

// Finishers are scoped to the native module id, not the original item namespace.
pub const RECIPE: &str = "epic-knights:heraldry_recipes";
pub const DECORATION_RECIPE: &str = "epic-knights:armor_decoration_recipes";
pub const REMOVE_RECIPE: &str = "epic-knights:decoration_remove_recipes";
pub const BAG: &str = "magistuarmory:medieval_bag";
const CONTAINER: &str = "minecraft:container";
pub const PATTERN_ITEMS: &[&str] = &[
    "apostolic_cross_pattern",
    "bowl_pattern",
    "bull_pattern",
    "chess_pattern",
    "crusader_cross_pattern",
    "dragon_pattern",
    "eagle_pattern",
    "horse_pattern",
    "lily_pattern",
    "lion1_pattern",
    "lion2_pattern",
    "orthodox_cross_pattern",
    "snake_pattern",
    "sun_pattern",
    "swords_pattern",
    "tower_pattern",
    "tree_pattern",
    "two_headed_eagle_pattern",
];
const CUSTOM_DATA: &str = "minecraft:custom_data";
const DECORATIONS: &str = "magistuarmory:armor_decoration";
const EQUIPPABLE: &str = "minecraft:equippable";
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
                | "copper_horse_armor"
                | "iron_horse_armor"
                | "golden_horse_armor"
                | "diamond_horse_armor"
                | "netherite_horse_armor"
                | "copper_nautilus_armor"
                | "iron_nautilus_armor"
                | "golden_nautilus_armor"
                | "diamond_nautilus_armor"
                | "netherite_nautilus_armor"
                | "wolf_armor"
        ) || path
            .strip_suffix("_carpet")
            .or_else(|| path.strip_suffix("_harness"))
            .is_some_and(|color| COLORS.contains(&color))
        {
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
                | "elytra"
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
            let data = components(&stack)?;
            // Vanilla banners have an empty pattern component by default.
            let layers = patterns(data)?.or_else(|| {
                (!data.is_some_and(|tag| tag.contains_key("!minecraft:banner_patterns")))
                    .then(|| Value::List(Vec::new()))
            });
            banner = Some((color.to_owned(), layers));
        } else {
            let kind = target(item)?;
            if kind == Target::Surcoat
                && !crate::config::general().all_surcoats
                && !item.starts_with("magistuarmory:")
            {
                return None;
            }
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
        // Use native name components and an English suffix so stock clients
        // without the original translation assets can read the result.
        let old_name = data
            .get("minecraft:custom_name")
            .cloned()
            .unwrap_or_else(|| {
                if let Some(path) = item.strip_prefix("magistuarmory:") {
                    crate::text(crate::armor_name(path))
                } else {
                    let key = item.replace(':', ".");
                    // HeraldryRecipe.java:97-98 uses the original hover name.
                    // Vanilla carpet items inherit their block translation key.
                    let prefix = if item.ends_with("_carpet") {
                        "block"
                    } else {
                        "item"
                    };
                    crate::map([("translate", crate::text(format!("{prefix}.{key}")))])
                }
            });
        let variant = if kind == Target::Surcoat {
            "Surcoat"
        } else {
            "Caparison"
        };
        data.remove("!minecraft:custom_name");
        data.insert(
            "minecraft:custom_name".into(),
            crate::map([
                ("text", crate::text("")),
                (
                    "extra",
                    Value::List(vec![
                        match old_name {
                            Value::String(name) => crate::map([("text", crate::text(name))]),
                            Value::List(parts) => crate::map([
                                ("text", crate::text("")),
                                ("extra", Value::List(parts)),
                            ]),
                            Value::Compound(_) => old_name,
                            _ => return None,
                        },
                        crate::map([(
                            "text",
                            crate::text(format!(" with {} {variant}", crate::label(&color))),
                        )]),
                    ]),
                ),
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

pub(crate) fn decoration_slot(path: &str) -> Option<&'static str> {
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

fn wearable_head_block(item: &str) -> bool {
    matches!(
        item,
        "minecraft:carved_pumpkin"
            | "minecraft:skeleton_skull"
            | "minecraft:wither_skeleton_skull"
            | "minecraft:player_head"
            | "minecraft:zombie_head"
            | "minecraft:creeper_head"
            | "minecraft:dragon_head"
            | "minecraft:piglin_head"
    )
}

fn armor_slot(item: &str) -> Option<&'static str> {
    // ArmorComponents.java:11-22 and ArmorDecorationItem.java:86-90
    // (10.18) accept armor by its equipment slot, including elytra.
    if item == "minecraft:elytra" {
        return Some("chest");
    }
    if item == "minecraft:turtle_helmet" || wearable_head_block(item) {
        return Some("head");
    }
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
        _ => None,
    }
}

fn can_remove(item: &str) -> bool {
    if target(item).is_some() || armor_slot(item).is_some() || item == "minecraft:shield" {
        return true;
    }
    if let Some(path) = item.strip_prefix("magistuarmory:") {
        return path == "corruptedroundshield"
            || path.split_once('_').is_some_and(|(tier, kind)| {
                catalog::TIERS.iter().any(|entry| entry.id == tier)
                    && catalog::SHIELDS.iter().any(|entry| entry.id == kind)
            });
    }
    item.strip_prefix("minecraft:").is_some_and(|path| {
        path == "turtle_helmet"
            || path.rsplit_once('_').is_some_and(|(material, piece)| {
                matches!(
                    material,
                    "leather"
                        | "chainmail"
                        | "copper"
                        | "iron"
                        | "golden"
                        | "diamond"
                        | "netherite"
                ) && matches!(piece, "leggings" | "boots")
            })
    })
}

fn new_stack(item: &str, components: Tag) -> Tag {
    Tag::from([
        ("id".into(), crate::text(item)),
        ("count".into(), Value::Int(1)),
        ("components".into(), Value::Compound(components)),
    ])
}

fn remove_decorations(grid: &[&[u8]]) -> Option<Vec<u8>> {
    let mut inputs = grid.iter().filter(|bytes| !bytes.is_empty());
    let mut equipment: Tag = fastnbt::from_bytes(inputs.next()?).ok()?;
    if inputs.next().is_some() || !can_remove(id(&equipment)?) {
        return None;
    }
    let vanilla_shield = id(&equipment)? == "minecraft:shield";
    equipment.insert("count".into(), Value::Int(1));
    let data = components_mut(&mut equipment)?;
    let layers = patterns(Some(data))?;
    // The vanilla shield supplies an empty default pattern component; an
    // explicit removal suppresses it.
    let has_patterns =
        layers.is_some() || (vanilla_shield && !data.contains_key("!minecraft:banner_patterns"));
    let mut contents = Vec::new();
    if let Some(Value::String(color)) = data.get(BASE) {
        if !COLORS.contains(&color.as_str()) {
            return None;
        }
        let mut banner = Tag::new();
        if let Some(Value::List(layers)) = &layers
            && !layers.is_empty()
        {
            banner.insert(PATTERNS.into(), Value::List(layers.clone()));
        }
        contents.push(new_stack(&format!("minecraft:{color}_banner"), banner));
    }
    let mut has_decoration = false;
    if let Some(Value::Compound(custom)) = data.get_mut(CUSTOM_DATA)
        && let Some(decorations) = custom.remove(DECORATIONS)
    {
        let Value::Compound(decorations) = decorations else {
            return None;
        };
        let Value::List(entries) = decorations.get("Items")? else {
            return None;
        };
        has_decoration = !entries.is_empty();
        for entry in entries.iter().rev() {
            let Value::Compound(entry) = entry else {
                return None;
            };
            let Value::String(name) = entry.get("name")? else {
                return None;
            };
            let path = format!("{}_decoration", name.strip_prefix("magistuarmory:")?);
            decoration_slot(&path)?;
            let mut components = Tag::new();
            if let Some(default) = decoration_default_color(&path) {
                let Value::Int(color) = entry.get("color")? else {
                    return None;
                };
                // DecorationRemoveRecipe.java:163-164 only sets a nondefault tint.
                if color & 0xffffff != default & 0xffffff {
                    components.insert("minecraft:dyed_color".into(), Value::Int(color & 0xffffff));
                }
            }
            contents.push(new_stack(&format!("magistuarmory:{path}"), components));
        }
        if custom.is_empty() {
            data.remove(CUSTOM_DATA);
        }
    }
    if !has_decoration && !has_patterns {
        return None;
    }
    for component in [BASE, PATTERNS, "minecraft:custom_name"] {
        data.remove(component);
        // A component removal must also mask any carrier default.
        data.insert(format!("!{component}"), Value::Compound(Tag::new()));
    }
    contents.push(equipment);
    bag_stack(&contents)
}

fn bag_stack(contents: &[Tag]) -> Option<Vec<u8>> {
    let container = contents
        .iter()
        .enumerate()
        .map(|(slot, stack)| {
            crate::map([
                ("slot", Value::Int(slot as i32)),
                ("item", Value::Compound(stack.clone())),
            ])
        })
        .collect();
    fastnbt::to_bytes(&new_stack(
        BAG,
        Tag::from([(CONTAINER.into(), Value::List(container))]),
    ))
    .ok()
}

fn bag_contents(stack: &Tag) -> Option<Vec<Tag>> {
    let Some(data) = components(stack)? else {
        return Some(Vec::new());
    };
    let Some(container) = data.get(CONTAINER) else {
        return Some(Vec::new());
    };
    let Value::List(entries) = container else {
        return None;
    };
    let mut contents = Vec::new();
    for entry in entries {
        let Value::Compound(entry) = entry else {
            return None;
        };
        let Value::Int(slot) = entry.get("slot")? else {
            return None;
        };
        let Value::Compound(item) = entry.get("item")? else {
            return None;
        };
        // MedievalBagItem.java:35-38 (10.18) opens only nonempty stacks.
        if matches!(id(item)?, "minecraft:air" | "air")
            || matches!(item.get("count"), Some(Value::Int(count)) if *count <= 0)
        {
            continue;
        }
        contents.push((*slot, item.clone()));
    }
    // The release iterates ItemContainerContents in slot order, regardless of
    // the order of entries in the saved container component.
    contents.sort_by_key(|(slot, _)| *slot);
    Some(contents.into_iter().map(|(_, item)| item).collect())
}

pub fn open_bag(
    ctx: &mut moddedmc_api::interaction::UseItem<'_>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::interaction::{self, UseResult};
    let (Some(player), Ok(interaction), Ok(stacks), Some(bytes)) = (
        ctx.player,
        interaction::require(),
        moddedmc_api::stacks::require(),
        ctx.stack.read(),
    ) else {
        return UseResult::Pass;
    };
    let Some(contents) = fastnbt::from_bytes::<Tag>(&bytes)
        .ok()
        .and_then(|stack| bag_contents(&stack))
    else {
        return UseResult::Pass;
    };
    // Decode every output before consuming the bag. The native give operation
    // then offers them in slot order, with the used hand already empty.
    let Some(saved) = contents
        .iter()
        .map(|item| {
            let bytes = fastnbt::to_bytes(item).ok()?;
            let info = stacks.info(&bytes)?;
            (info.count > 0).then_some(bytes)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return UseResult::Fail;
    };
    if !ctx.stack.write(&[]) {
        return UseResult::Fail;
    }
    for (index, item) in saved.iter().enumerate() {
        if !interaction.give(player, item) {
            if index == 0 {
                let _ = ctx.stack.write(&bytes);
                return UseResult::Fail;
            }
            // Unexpected host refusal after an earlier successful insertion:
            // keep the unoffered contents together rather than overwriting a
            // returned item in the used hand.
            if let (Some(remaining), Some(player)) =
                (bag_stack(&contents[index..]), player.as_player())
            {
                let pos = player.position();
                let _ = stacks.spawn(ctx.world, [pos.x, pos.y, pos.z], [0.0; 3], &remaining);
            }
            break;
        }
    }
    UseResult::Success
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

fn stack_is_armor(stack: &Tag, item: &str) -> Option<bool> {
    let data = components(stack)?;
    Some(match data.and_then(|tag| tag.get(EQUIPPABLE)) {
        Some(Value::Compound(equipment)) => matches!(
            equipment.get("slot"),
            Some(Value::String(slot))
                if matches!(slot.as_str(), "head" | "chest" | "legs" | "feet" | "body")
        ),
        Some(_) => false,
        None => {
            armor_slot(item).is_some()
                && !data.is_some_and(|tag| tag.contains_key("!minecraft:equippable"))
        }
    })
}

fn apply_decoration(grid: &[&[u8]]) -> Option<Vec<u8>> {
    let mut armor = None;
    let mut decoration = None;
    let mut wearable = None;
    for bytes in grid.iter().filter(|bytes| !bytes.is_empty()) {
        let stack: Tag = fastnbt::from_bytes(bytes).ok()?;
        let item = id(&stack)?;
        let path = item.strip_prefix("magistuarmory:").unwrap_or("");
        // ArmorDecorationRecipe checks the effective stack component. The
        // decoration's slot compatibility still uses the item's default slot.
        let is_armor = stack_is_armor(&stack, item)?;
        let is_decoration = decoration_slot(path).is_some();
        let target = if is_decoration && is_armor {
            &mut wearable
        } else if is_decoration {
            &mut decoration
        } else if is_armor {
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
    let armor_id = id(&armor)?;
    if armor_id == id(&decoration)? || armor_slot(armor_id) != decoration_slot(path) {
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
                    crate::text(crate::armor_name(path))
                } else {
                    let key = armor_id.replace(':', ".");
                    let prefix = if wearable_head_block(&armor_id) {
                        "block"
                    } else {
                        "item"
                    };
                    crate::map([("translate", crate::text(format!("{prefix}.{key}")))])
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
    fn crafting_keeps_registered_armor_names() {
        let banner = stack("minecraft:red_banner", Tag::new());
        let armor = stack("magistuarmory:jousting_chestplate", Tag::new());
        let result: Tag = fastnbt::from_bytes(&apply(&[&armor, &banner]).unwrap()).unwrap();
        assert_eq!(
            components(&result).unwrap().unwrap()["minecraft:custom_name"],
            crate::map([
                ("text", crate::text("")),
                (
                    "extra",
                    Value::List(vec![
                        crate::map([("text", crate::text("Jousting Armor"))]),
                        crate::map([("text", crate::text(" with Red Surcoat"))]),
                    ]),
                ),
            ])
        );

        let helmet = stack("magistuarmory:stechhelm", Tag::new());
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let result: Tag =
            fastnbt::from_bytes(&apply_decoration(&[&helmet, &duck]).unwrap()).unwrap();
        assert_eq!(
            components(&result).unwrap().unwrap()["minecraft:custom_name"],
            crate::map([
                ("text", crate::text("Decorated ")),
                (
                    "extra",
                    Value::List(vec![crate::map([("text", crate::text("Frog-Mouth Helm"))])]),
                ),
            ])
        );
    }

    #[test]
    fn carpet_heraldry_uses_block_translation_key() {
        let carpet = stack("minecraft:light_blue_carpet", Tag::new());
        let banner = stack("minecraft:red_banner", Tag::new());
        let result: Tag = fastnbt::from_bytes(&apply(&[&carpet, &banner]).unwrap()).unwrap();
        assert_eq!(
            components(&result).unwrap().unwrap()["minecraft:custom_name"],
            crate::map([
                ("text", crate::text("")),
                (
                    "extra",
                    Value::List(vec![
                        crate::map([(
                            "translate",
                            crate::text("block.minecraft.light_blue_carpet")
                        )]),
                        crate::map([("text", crate::text(" with Red Caparison"))]),
                    ]),
                ),
            ])
        );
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
    fn plain_banner_can_be_recolored_and_extra_equipment_is_eligible() {
        let red = stack("minecraft:red_banner", Tag::new());
        let blue = stack("minecraft:blue_banner", Tag::new());
        for item in [
            "minecraft:elytra",
            "minecraft:netherite_horse_armor",
            "minecraft:wolf_armor",
            "minecraft:cyan_harness",
            "minecraft:light_blue_carpet",
            "minecraft:diamond_nautilus_armor",
        ] {
            let first = apply(&[&stack(item, Tag::new()), &red]).unwrap();
            let result: Tag = fastnbt::from_bytes(&apply(&[&first, &blue]).unwrap()).unwrap();
            let data = components(&result).unwrap().unwrap();
            assert_eq!(data[BASE], crate::text("blue"));
            assert_eq!(data[PATTERNS], Value::List(Vec::new()));
        }
    }

    #[test]
    fn removal_recovers_banner_and_decorations_without_losing_other_data() {
        let layers = Value::List(vec![
            crate::map([
                ("pattern", crate::text("magistuarmory:lion1")),
                ("color", crate::text("white")),
            ]),
            crate::map([
                ("pattern", crate::text("minecraft:cross")),
                ("color", crate::text("black")),
            ]),
        ]);
        let banner = stack(
            "minecraft:red_banner",
            Tag::from([(PATTERNS.into(), layers.clone())]),
        );
        let armor = stack(
            "minecraft:iron_chestplate",
            Tag::from([
                ("minecraft:damage".into(), Value::Int(17)),
                (CUSTOM_DATA.into(), crate::map([("other", Value::Int(42))])),
            ]),
        );
        let heraldic = apply(&[&banner, &armor]).unwrap();
        let hood = stack(
            "magistuarmory:hood_decoration",
            Tag::from([("minecraft:dyed_color".into(), Value::Int(0x123456))]),
        );
        let attached = apply_decoration(&[&heraldic, &hood]).unwrap();
        let bag: Tag = fastnbt::from_bytes(&remove_decorations(&[&attached]).unwrap()).unwrap();
        assert_eq!(id(&bag), Some(BAG));
        let contents = bag_contents(&bag).unwrap();
        assert_eq!(contents.len(), 3);
        assert_eq!(id(&contents[0]), Some("minecraft:red_banner"));
        assert_eq!(components(&contents[0]).unwrap().unwrap()[PATTERNS], layers);
        assert_eq!(id(&contents[1]), Some("magistuarmory:hood_decoration"));
        assert_eq!(
            components(&contents[1]).unwrap().unwrap()["minecraft:dyed_color"],
            Value::Int(0x123456)
        );
        assert_eq!(id(&contents[2]), Some("minecraft:iron_chestplate"));
        let clean = components(&contents[2]).unwrap().unwrap();
        assert_eq!(clean["minecraft:damage"], Value::Int(17));
        assert_eq!(clean[CUSTOM_DATA], crate::map([("other", Value::Int(42))]));
        assert!(!clean.contains_key(PATTERNS) && !clean.contains_key(BASE));
        assert!(!clean.contains_key("minecraft:custom_name"));
        assert!(remove_decorations(&[&armor]).is_none());
        assert!(remove_decorations(&[&attached, &banner]).is_none());
        assert!(remove_decorations(&[&fastnbt::to_bytes(&contents[2]).unwrap()]).is_none());
    }

    #[test]
    fn recovered_decoration_only_overrides_nondefault_tint() {
        let armor = stack("minecraft:iron_helmet", Tag::new());
        for tint in [None, Some(0x123456)] {
            let mut data = Tag::new();
            if let Some(color) = tint {
                data.insert("minecraft:dyed_color".into(), Value::Int(color));
            }
            let plume = stack("magistuarmory:big_plume_decoration", data);
            let attached = apply_decoration(&[&armor, &plume]).unwrap();
            let bag: Tag = fastnbt::from_bytes(&remove_decorations(&[&attached]).unwrap()).unwrap();
            let contents = bag_contents(&bag).unwrap();
            assert_eq!(id(&contents[0]), Some("magistuarmory:big_plume_decoration"));
            assert_eq!(
                components(&contents[0])
                    .unwrap()
                    .unwrap()
                    .get("minecraft:dyed_color"),
                tint.map(Value::Int).as_ref()
            );
        }
    }

    #[test]
    fn bag_opening_ignores_empty_container_stacks() {
        let air = new_stack("minecraft:air", Tag::new());
        let mut empty = new_stack("minecraft:stick", Tag::new());
        empty.insert("count".into(), Value::Int(0));
        let equipment = new_stack(
            "minecraft:iron_chestplate",
            Tag::from([("minecraft:damage".into(), Value::Int(17))]),
        );
        let bag: Tag =
            fastnbt::from_bytes(&bag_stack(&[air, equipment.clone(), empty]).unwrap()).unwrap();
        assert_eq!(bag_contents(&bag), Some(vec![equipment]));
    }

    #[test]
    fn bag_opening_follows_saved_container_slot_order() {
        let first = new_stack("minecraft:iron_chestplate", Tag::new());
        let last = new_stack("minecraft:stick", Tag::new());
        let bag = new_stack(
            BAG,
            Tag::from([(
                CONTAINER.into(),
                Value::List(vec![
                    crate::map([
                        ("slot", Value::Int(7)),
                        ("item", Value::Compound(last.clone())),
                    ]),
                    crate::map([
                        ("slot", Value::Int(2)),
                        ("item", Value::Compound(first.clone())),
                    ]),
                ]),
            )]),
        );
        assert_eq!(bag_contents(&bag), Some(vec![first, last]));
    }

    #[test]
    fn default_vanilla_shield_patterns_allow_one_removal() {
        let shield = stack("minecraft:shield", Tag::new());
        let bag: Tag = fastnbt::from_bytes(&remove_decorations(&[&shield]).unwrap()).unwrap();
        let contents = bag_contents(&bag).unwrap();
        assert_eq!(contents.len(), 1);
        assert_eq!(id(&contents[0]), Some("minecraft:shield"));
        assert!(remove_decorations(&[&fastnbt::to_bytes(&contents[0]).unwrap()]).is_none());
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
    fn decoration_matching_honors_stack_equippable_overrides() {
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        let unequippable =
            Tag::from([("!minecraft:equippable".into(), Value::Compound(Tag::new()))]);
        let crown = stack("magistuarmory:crown_decoration", unequippable.clone());
        let helmet = stack("minecraft:iron_helmet", Tag::new());
        let wearable_crown = stack("magistuarmory:crown_decoration", Tag::new());
        let stripped_helmet = stack("minecraft:iron_helmet", unequippable);
        assert!(apply_decoration(&[&stripped_helmet, &duck]).is_none());
        assert!(apply_decoration(&[&helmet, &crown]).is_some());
        assert!(apply_decoration(&[&wearable_crown, &crown]).is_none());
        for (slot, applicable) in [("mainhand", false), ("chest", true)] {
            let helmet = stack(
                "minecraft:iron_helmet",
                Tag::from([(EQUIPPABLE.into(), crate::map([("slot", crate::text(slot))]))]),
            );
            assert_eq!(apply_decoration(&[&helmet, &duck]).is_some(), applicable);
            assert!(apply_decoration(&[&helmet, &hood]).is_none());
        }
    }

    #[test]
    fn turtle_helmet_accepts_head_decorations_and_preserves_damage() {
        let helmet = stack(
            "minecraft:turtle_helmet",
            Tag::from([("minecraft:damage".into(), Value::Int(17))]),
        );
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        let crown = stack("magistuarmory:crown_decoration", Tag::new());
        assert!(apply_decoration(&[&helmet, &hood]).is_none());
        assert!(apply_decoration(&[&helmet, &crown]).is_some());
        let attached = apply_decoration(&[&helmet, &duck]).unwrap();
        let result: Tag = fastnbt::from_bytes(&attached).unwrap();
        assert_eq!(id(&result), Some("minecraft:turtle_helmet"));
        let data = components(&result).unwrap().unwrap();
        assert_eq!(data["minecraft:damage"], Value::Int(17));
        let Value::Compound(custom) = &data[CUSTOM_DATA] else {
            panic!("custom data")
        };
        assert_eq!(
            custom[DECORATIONS],
            crate::map([(
                "Items",
                Value::List(vec![crate::map([
                    ("name", crate::text("magistuarmory:duck")),
                    ("dyeable", Value::Byte(0)),
                    ("color", Value::Int(1)),
                ])])
            )])
        );
        assert!(remove_decorations(&[&attached]).is_some());
    }

    #[test]
    fn elytra_accepts_chest_decorations_and_preserves_damage() {
        let elytra = stack(
            "minecraft:elytra",
            Tag::from([("minecraft:damage".into(), Value::Int(17))]),
        );
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        assert!(apply_decoration(&[&elytra, &duck]).is_none());
        let attached = apply_decoration(&[&elytra, &hood]).unwrap();
        let result: Tag = fastnbt::from_bytes(&attached).unwrap();
        assert_eq!(id(&result), Some("minecraft:elytra"));
        let data = components(&result).unwrap().unwrap();
        assert_eq!(data["minecraft:damage"], Value::Int(17));
        assert!(remove_decorations(&[&attached]).is_some());
    }

    #[test]
    fn carved_pumpkin_accepts_and_recovers_head_decorations() {
        let pumpkin = stack("minecraft:carved_pumpkin", Tag::new());
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        assert!(apply_decoration(&[&pumpkin, &hood]).is_none());
        let attached = apply_decoration(&[&pumpkin, &duck]).unwrap();
        let result: Tag = fastnbt::from_bytes(&attached).unwrap();
        assert_eq!(id(&result), Some("minecraft:carved_pumpkin"));
        let removed: Tag = fastnbt::from_bytes(&remove_decorations(&[&attached]).unwrap()).unwrap();
        let contents = bag_contents(&removed).unwrap();
        assert_eq!(id(&contents[0]), Some("magistuarmory:duck_decoration"));
        assert_eq!(id(&contents[1]), Some("minecraft:carved_pumpkin"));
    }

    #[test]
    fn wearable_heads_accept_and_recover_head_decorations() {
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        let hood = stack("magistuarmory:hood_decoration", Tag::new());
        for head in [
            "minecraft:skeleton_skull",
            "minecraft:wither_skeleton_skull",
            "minecraft:player_head",
            "minecraft:zombie_head",
            "minecraft:creeper_head",
            "minecraft:dragon_head",
            "minecraft:piglin_head",
        ] {
            let input = stack(head, Tag::new());
            assert!(apply_decoration(&[&input, &hood]).is_none());
            let attached = apply_decoration(&[&input, &duck]).unwrap();
            let result: Tag = fastnbt::from_bytes(&attached).unwrap();
            assert_eq!(id(&result), Some(head));
            let removed: Tag =
                fastnbt::from_bytes(&remove_decorations(&[&attached]).unwrap()).unwrap();
            let contents = bag_contents(&removed).unwrap();
            assert_eq!(id(&contents[0]), Some("magistuarmory:duck_decoration"));
            assert_eq!(id(&contents[1]), Some(head));
        }
    }

    #[test]
    fn decorated_wearable_block_names_use_block_translation_keys() {
        let duck = stack("magistuarmory:duck_decoration", Tag::new());
        for (path, prefix) in [
            ("carved_pumpkin", "block"),
            ("skeleton_skull", "block"),
            ("wither_skeleton_skull", "block"),
            ("player_head", "block"),
            ("zombie_head", "block"),
            ("creeper_head", "block"),
            ("dragon_head", "block"),
            ("piglin_head", "block"),
            ("turtle_helmet", "item"),
        ] {
            let head = stack(&format!("minecraft:{path}"), Tag::new());
            let attached = apply_decoration(&[&head, &duck]).unwrap();
            let result: Tag = fastnbt::from_bytes(&attached).unwrap();
            assert_eq!(
                components(&result).unwrap().unwrap()["minecraft:custom_name"],
                crate::map([
                    ("text", crate::text("Decorated ")),
                    (
                        "extra",
                        Value::List(vec![crate::map([(
                            "translate",
                            crate::text(format!("{prefix}.minecraft.{path}")),
                        )])]),
                    ),
                ])
            );
        }
    }

    #[test]
    fn a_decoration_with_an_armored_stack_override_counts_as_wearable() {
        let armor = stack("minecraft:iron_helmet", Tag::new());
        let crown = stack("magistuarmory:crown_decoration", Tag::new());
        let duck = stack(
            "magistuarmory:duck_decoration",
            Tag::from([(
                EQUIPPABLE.into(),
                crate::map([("slot", crate::text("head"))]),
            )]),
        );
        assert!(apply_decoration(&[&armor, &duck]).is_some());
        assert!(apply_decoration(&[&crown, &duck]).is_none());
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
