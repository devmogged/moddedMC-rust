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
pub(crate) const COLORS: &[&str] = &[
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
    } else {
        return match registered_armor_slot(item)? {
            "chest" => Some(Target::Surcoat),
            "body" => Some(Target::Caparison),
            _ => None,
        };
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

// HeraldryRecipe and ArmorDecorationRecipe embed the input's hover component.
// Keep the translation live across locale changes and retain custom styling.
fn hover_name(data: &Tag, item: &str) -> Option<Value> {
    if let Some(name) = data.get("minecraft:custom_name") {
        return match name {
            Value::String(text) => Some(crate::map([("text", crate::text(text))])),
            Value::Compound(_) => Some(name.clone()),
            Value::List(_) => Some(crate::map([
                ("text", crate::text("")),
                ("extra", name.clone()),
            ])),
            _ => None,
        };
    }
    if let Some(path) = item.strip_prefix("magistuarmory:") {
        return Some(crate::map([
            (
                "translate",
                crate::text(format!("item.magistuarmory.{path}")),
            ),
            ("fallback", crate::text(crate::armor_name(path))),
        ]));
    }
    let key = item.replace(':', ".");
    let prefix = if item.ends_with("_carpet") || wearable_head_block(item) {
        "block"
    } else {
        "item"
    };
    Some(crate::map([(
        "translate",
        crate::text(format!("{prefix}.{key}")),
    )]))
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
        let argument = hover_name(data, &item)?;
        let variant = if kind == Target::Surcoat {
            "Surcoat"
        } else {
            "Caparison"
        };
        data.remove("!minecraft:custom_name");
        data.insert(
            "minecraft:custom_name".into(),
            crate::map([
                (
                    "translate",
                    crate::text(format!(
                        "magistuarmory.with{}.{color}",
                        variant.to_ascii_lowercase()
                    )),
                ),
                (
                    "fallback",
                    crate::text(format!("%1$s with {} {variant}", crate::label(&color))),
                ),
                ("with", Value::List(vec![argument])),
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

// ArmorComponents.slot(Item) reads the registered default. Use an unpatched
// stack so a per-stack slot override cannot change the recipe target.
fn registered_armor_slot(item: &str) -> Option<&'static str> {
    let stack = fastnbt::to_bytes(&new_stack(item, Tag::new())).ok()?;
    let bytes = moddedmc_api::stacks::require()
        .ok()?
        .component(&stack, EQUIPPABLE)?;
    let root: Tag = fastnbt::from_bytes(&bytes).ok()?;
    let Value::Compound(component) = root.get("value")? else {
        return None;
    };
    let Value::String(slot) = component.get("slot")? else {
        return None;
    };
    ["head", "chest", "legs", "feet", "body"]
        .into_iter()
        .find(|allowed| slot == allowed)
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
    let Some(path) = item.strip_prefix("minecraft:") else {
        return registered_armor_slot(item);
    };
    let (material, piece) = path.rsplit_once('_')?;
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
    if armor_slot(item).is_some() || target(item).is_some() || item == "minecraft:shield" {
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
// Also read by prepare-resources.py for an undyed icon. Stored attachment
// colors and the inventory preview must start with the same RGB value.
const DECORATION_COLORS: &[(&str, i32)] = &[
    ("horse_decoration", 10441252),
    ("dragon_decoration", 5000268),
    ("bear_decoration", 6704179),
    ("lily_decoration", 16445005),
    ("lion_decoration", 0xfbc237),
    ("griffin_decoration", 0xfbc237),
    ("big_plume_decoration", -10092544),
    ("ecranche_decoration", 0xdfdfdf),
    ("crown_decoration", 5013401),
];

fn decoration_default_color(path: &str) -> Option<i32> {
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
        _ => DECORATION_COLORS
            .iter()
            .find_map(|&(name, color)| (name == path).then_some(color))
            .unwrap_or(0xffffff),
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
        let original = hover_name(data, &armor_id)?;
        data.remove("!minecraft:custom_name");
        data.insert(
            "minecraft:custom_name".into(),
            crate::map([
                ("translate", crate::text("magistuarmory.decorated")),
                ("fallback", crate::text("Decorated %1$s")),
                ("with", Value::List(vec![original])),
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

    #[test]
    fn banner_names_use_release_translations_and_preserve_the_original_name() {
        for (item, kind) in [
            ("magistuarmory:knight_chestplate", "surcoat"),
            ("magistuarmory:barding", "caparison"),
        ] {
            let name = crate::map([("text", crate::text("Aurora"))]);
            let original = new_stack(
                item,
                Tag::from([
                    ("minecraft:custom_name".into(), name.clone()),
                    ("minecraft:damage".into(), Value::Int(7)),
                ]),
            );
            let equipment = fastnbt::to_bytes(&original).unwrap();
            for color in COLORS {
                let banner = new_stack(&format!("minecraft:{color}_banner"), Tag::new());
                let bytes = fastnbt::to_bytes(&banner).unwrap();
                let result = apply(&[&equipment, &bytes]).unwrap();
                let output: Tag = fastnbt::from_bytes(&result).unwrap();
                assert_eq!(id(&output), Some(item));
                let data = components(&output).unwrap().unwrap();
                assert_eq!(data[BASE], crate::text(*color));
                assert_eq!(data["minecraft:damage"], Value::Int(7));
                let Value::Compound(title) = &data["minecraft:custom_name"] else {
                    panic!("expected a translated name");
                };
                assert_eq!(
                    title.get("translate"),
                    Some(&crate::text(format!("magistuarmory.with{kind}.{color}")))
                );
                assert_eq!(title["with"], Value::List(vec![name.clone()]));
            }
        }
    }

    #[test]
    fn banner_names_resolve_armor_and_carpet_in_the_client_locale() {
        let banner = fastnbt::to_bytes(&new_stack("minecraft:blue_banner", Tag::new())).unwrap();
        for (item, key, fallback) in [
            (
                "magistuarmory:knight_chestplate",
                "item.magistuarmory.knight_chestplate",
                Some("Knight Armor"),
            ),
            (
                "magistuarmory:chainmail_horse_armor",
                "item.magistuarmory.chainmail_horse_armor",
                Some("Chainmail Horse Armor"),
            ),
            ("minecraft:red_carpet", "block.minecraft.red_carpet", None),
        ] {
            let input = fastnbt::to_bytes(&new_stack(item, Tag::new())).unwrap();
            let result = apply(&[&input, &banner]).unwrap();
            let output: Tag = fastnbt::from_bytes(&result).unwrap();
            let Value::Compound(title) =
                &components(&output).unwrap().unwrap()["minecraft:custom_name"]
            else {
                panic!("missing title for {item}");
            };
            let mut argument = Tag::from([("translate".into(), crate::text(key))]);
            if let Some(text) = fallback {
                argument.insert("fallback".into(), crate::text(text));
            }
            assert_eq!(title["with"], Value::List(vec![Value::Compound(argument)]));
        }
    }

    #[test]
    fn decorating_twice_keeps_one_translated_name_and_recovers_the_replacement_tint() {
        let armor = new_stack(
            "magistuarmory:armet",
            Tag::from([("minecraft:damage".into(), Value::Int(9))]),
        );
        let mut bytes = fastnbt::to_bytes(&armor).unwrap();
        for tint in [0x112233, 0x445566] {
            let plume = new_stack(
                "magistuarmory:big_plume_decoration",
                Tag::from([("minecraft:dyed_color".into(), Value::Int(tint))]),
            );
            bytes = apply_decoration(&[&bytes, &fastnbt::to_bytes(&plume).unwrap()]).unwrap();
            let decorated: Tag = fastnbt::from_bytes(&bytes).unwrap();
            let Value::Compound(name) =
                &components(&decorated).unwrap().unwrap()["minecraft:custom_name"]
            else {
                panic!("missing decoration name");
            };
            assert_eq!(
                name.get("translate"),
                Some(&crate::text("magistuarmory.decorated"))
            );
            assert_eq!(
                name["with"],
                Value::List(vec![crate::map([
                    ("translate", crate::text("item.magistuarmory.armet")),
                    ("fallback", crate::text("Armet")),
                ])])
            );
        }
        let bag: Tag = fastnbt::from_bytes(&remove_decorations(&[&bytes]).unwrap()).unwrap();
        let contents = bag_contents(&bag).unwrap();
        assert_eq!(contents.len(), 2);
        assert_eq!(id(&contents[0]), Some("magistuarmory:big_plume_decoration"));
        assert_eq!(
            components(&contents[0]).unwrap().unwrap()["minecraft:dyed_color"],
            Value::Int(0x445566)
        );
        assert_eq!(id(&contents[1]), Some("magistuarmory:armet"));
        assert_eq!(
            components(&contents[1]).unwrap().unwrap()["minecraft:damage"],
            Value::Int(9)
        );
    }
}
