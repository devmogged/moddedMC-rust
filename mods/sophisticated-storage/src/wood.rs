use fastnbt::Value;
use moddedmc_api::{
    crafting::{Finish, Finished},
    interaction::BlockItemPlaced,
};

use crate::{
    API,
    blocks::{Family, Storage, storage},
    inventory::Compound,
};

pub(crate) const TYPES: &[&str] = &[
    "acacia", "bamboo", "birch", "cherry", "crimson", "dark_oak", "jungle", "mangrove", "oak",
    "pale_oak", "spruce", "warped",
];
const WOOD: &str = "sophisticatedstorage:wood";
const FLAT_TOP: &str = "sophisticatedstorage:flat_top";
pub(crate) const FLAT_RECIPE_PREFIX: &str = "sophisticatedstorage:flat_top_barrel_toggle/";
const CUSTOM_DATA: &str = "minecraft:custom_data";
const ITEM_MODEL: &str = "minecraft:item_model";

pub(crate) fn family(family: Family) -> &'static str {
    match family {
        Family::Barrel => "barrel",
        Family::Chest => "chest",
        Family::Shulker => "shulker_box",
    }
}

pub(crate) fn recipes() -> impl Iterator<Item = String> {
    TYPES
        .iter()
        .flat_map(|wood| {
            ["chest", "barrel"].map(|family| format!("sophisticatedstorage:{wood}_{family}"))
        })
        .chain([
            "sophisticatedstorage:generic_barrel".into(),
            "sophisticatedstorage:generic_chest".into(),
            "sophisticatedstorage:oak_chest_from_vanilla_chest".into(),
            "sophisticatedstorage:spruce_barrel_from_vanilla_barrel".into(),
        ])
        .chain(TYPES.iter().copied().chain(["generic"]).flat_map(|wood| {
            [1, 2, 3, 4].map(|size| format!("sophisticatedstorage:{wood}_limited_barrel_{size}"))
        }))
}

pub(crate) fn recipe_wood(recipe: &Finish<'_>) -> Option<&'static str> {
    let recipe_name = recipe.recipe.strip_prefix("sophisticatedstorage:")?;
    if let Some((wood, size)) = recipe_name.split_once("_limited_barrel_")
        && matches!(size, "1" | "2" | "3" | "4")
    {
        return if wood == "generic" && is_generic(recipe) {
            Some("spruce")
        } else {
            TYPES.iter().copied().find(|known| *known == wood)
        };
    }
    match recipe_name {
        "spruce_barrel_from_vanilla_barrel" => Some("spruce"),
        "oak_chest_from_vanilla_chest" => Some("oak"),
        "generic_barrel" if is_generic(recipe) => Some("spruce"),
        "generic_chest" if is_generic(recipe) => Some("oak"),
        other => {
            let (wood, family) = other.rsplit_once('_')?;
            if !matches!(family, "barrel" | "chest") {
                return None;
            }
            TYPES.iter().copied().find(|known| *known == wood)
        }
    }
}

fn is_generic(recipe: &Finish<'_>) -> bool {
    let mut woods = recipe.grid.iter().filter_map(|bytes| {
        let stack: Compound = fastnbt::from_bytes(bytes).ok()?;
        let Value::String(id) = stack.get("id")? else {
            return None;
        };
        if id == "minecraft:lever" {
            return None;
        }
        let known = id.strip_prefix("minecraft:").and_then(|id| {
            id.strip_suffix("_planks")
                .or_else(|| id.strip_suffix("_slab"))
        });
        Some(TYPES.iter().copied().find(|wood| Some(*wood) == known))
    });
    if let Some(Some(first)) = woods.next() {
        return woods.any(|wood| wood != Some(first));
    }
    true
}

pub(crate) fn finish(recipe: &Finish<'_>, wood: &str) -> Option<Finished> {
    let item: Compound = fastnbt::from_bytes(recipe.result).ok()?;
    let Value::String(id) = item.get("id")? else {
        return None;
    };
    let storage = crate::blocks::STORAGE
        .iter()
        .find(|storage| storage.id == id)?;
    Some(Finished {
        result: decorate_item(item, Some(wood), storage.family, false)?,
        remainders: Vec::new(),
    })
}

pub(crate) fn placed(event: &mut BlockItemPlaced<'_>) {
    let select = || {
        let api = API.get()?;
        let storage = storage(event.state)?;
        if storage.family == Family::Shulker {
            return None;
        }
        let item: Compound = fastnbt::from_bytes(event.original).ok()?;
        let Value::Compound(components) = item.get("components")? else {
            return None;
        };
        let Value::Compound(data) = components.get(CUSTOM_DATA)? else {
            return None;
        };
        let wood = stored_wood(data);
        let flat = storage.family == Family::Barrel && is_flat(data);
        if wood.is_none() && !flat {
            return None;
        }
        let description = api.content.describe_state(event.state)?;
        let base = description.strip_suffix(']')?;
        let flat = if flat { ",flat_top=true" } else { "" };
        let wood = wood.map_or_else(String::new, |wood| format!(",wood={wood}"));
        api.content.state(&format!("{base}{flat}{wood}]"))
    };
    if let Some(next) = select() {
        event.world.compare_state(event.position, event.state, next);
    }
}

pub(crate) fn decorate_drop(state: u32, storage: &Storage, stack: &[u8]) -> Option<Vec<u8>> {
    if storage.family == Family::Shulker {
        return None;
    }
    let description = API.get()?.content.describe_state(state)?;
    let (_, properties) = description.strip_suffix(']')?.split_once('[')?;
    let wood = properties
        .split(',')
        .find_map(|entry| entry.strip_prefix("wood="));
    let flat = storage.family == Family::Barrel
        && properties
            .split(',')
            .any(|property| property == "flat_top=true");
    if wood.is_none() && !flat {
        return None;
    }
    decorate_item(fastnbt::from_bytes(stack).ok()?, wood, storage.family, flat)
}

fn nested<'a>(outer: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match outer
        .entry(key.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(inner) => Some(inner),
        _ => None,
    }
}

fn stored_wood(data: &Compound) -> Option<&str> {
    match data.get(WOOD)? {
        Value::String(wood) if TYPES.contains(&wood.as_str()) => Some(wood),
        _ => None,
    }
}

fn is_flat(data: &Compound) -> bool {
    data.get(FLAT_TOP) == Some(&Value::Byte(1))
}

fn decorate_item(
    mut item: Compound,
    wood: Option<&str>,
    kind: Family,
    flat: bool,
) -> Option<Vec<u8>> {
    let components = nested(&mut item, "components")?;
    let data = nested(components, CUSTOM_DATA)?;
    if let Some(wood) = wood {
        data.insert(WOOD.into(), Value::String(wood.into()));
    }
    if flat {
        data.insert(FLAT_TOP.into(), Value::Byte(1));
    } else {
        data.remove(FLAT_TOP);
    }
    if data.is_empty() {
        components.remove(CUSTOM_DATA);
    }
    if !matches!(components.get(ITEM_MODEL), Some(Value::String(model)) if model == crate::packing::PACKED_MODEL)
    {
        let model = if flat {
            Some(format!(
                "sophisticatedstorage:{}_flat_barrel",
                wood.unwrap_or("spruce")
            ))
        } else {
            wood.map(|wood| format!("sophisticatedstorage:{wood}_{}", family(kind)))
        };
        if let Some(model) = model {
            components.insert(ITEM_MODEL.into(), Value::String(model));
        } else {
            components.remove(ITEM_MODEL);
        }
    }
    fastnbt::to_bytes(&item).ok()
}

/// Preserve the selected wood and flat top, or restore the original
/// cauldron fallback (Acacia) when the carried wood component is absent.
/// Only the actual owned wooden item-model alias is regenerated.
pub(crate) fn restore_washed_wood(item: &mut Compound, kind: Family) -> Option<()> {
    let id = crate::filters::item_id(item)?.to_owned();
    let components = nested(item, "components")?;
    components.remove("!minecraft:custom_data");
    let data = nested(components, CUSTOM_DATA)?;
    let wood = match data.get(WOOD) {
        None => "acacia".to_owned(),
        Some(Value::String(wood)) if TYPES.contains(&wood.as_str()) => wood.clone(),
        _ => return None,
    };
    let flat = if kind == Family::Barrel {
        match data.get(FLAT_TOP) {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        }
    } else {
        false
    };
    data.insert(WOOD.into(), Value::String(wood.clone()));
    let family = family(kind);
    let own = match components.get(ITEM_MODEL) {
        None => true,
        Some(Value::String(model)) => {
            model == &id
                || TYPES.iter().any(|wood| {
                    model == &format!("sophisticatedstorage:{wood}_{family}")
                        || (kind == Family::Barrel
                            && model == &format!("sophisticatedstorage:{wood}_flat_barrel"))
                })
        }
        _ => return None,
    };
    if own {
        let model = if flat {
            format!("sophisticatedstorage:{wood}_flat_barrel")
        } else {
            format!("sophisticatedstorage:{wood}_{family}")
        };
        components.remove("!minecraft:item_model");
        components.insert(ITEM_MODEL.into(), Value::String(model));
    }
    // A packed model or unrelated authored override is not paint.
    Some(())
}

pub(crate) fn toggle_flat_top(recipe: &Finish<'_>) -> Option<Finished> {
    let name = recipe.recipe.strip_prefix(FLAT_RECIPE_PREFIX)?;
    let id = format!("sophisticatedstorage:{name}");
    let mut item = recipe
        .grid
        .iter()
        .filter_map(|bytes| fastnbt::from_bytes::<Compound>(bytes).ok())
        .find(|stack| matches!(stack.get("id"), Some(Value::String(item)) if *item == id))?;
    let data = nested(nested(&mut item, "components")?, CUSTOM_DATA)?;
    let wood = stored_wood(data).map(str::to_owned);
    let flat = !is_flat(data);
    item.insert("count".into(), Value::Int(1));
    let result = decorate_item(item, wood.as_deref(), Family::Barrel, flat)?;
    (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(Finished {
        result,
        remainders: Vec::new(),
    })
}

pub(crate) fn remove_from_item(components: &mut Compound) {
    if let Some(Value::Compound(data)) = components.get_mut(CUSTOM_DATA) {
        let had_wood = data.remove(WOOD).is_some();
        let had_flat_top = data.remove(FLAT_TOP).is_some();
        if had_wood || had_flat_top {
            components.remove(ITEM_MODEL);
        }
    }
}
