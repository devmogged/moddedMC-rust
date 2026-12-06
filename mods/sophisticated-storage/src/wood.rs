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
}

pub(crate) fn recipe_wood(recipe: &Finish<'_>) -> Option<&'static str> {
    let recipe_name = recipe.recipe.strip_prefix("sophisticatedstorage:")?;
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
        result: decorate_item(item, wood, storage.family)?,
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
        let Value::String(wood) = data.get(WOOD)? else {
            return None;
        };
        if !TYPES.contains(&wood.as_str()) {
            return None;
        }
        let description = api.content.describe_state(event.state)?;
        let properties = description.strip_suffix(']')?;
        api.content.state(&format!("{properties},wood={wood}]"))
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
        .find_map(|entry| entry.strip_prefix("wood="))?;
    decorate_item(fastnbt::from_bytes(stack).ok()?, wood, storage.family)
}

fn decorate_item(mut item: Compound, wood: &str, kind: Family) -> Option<Vec<u8>> {
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry(CUSTOM_DATA.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    data.insert(WOOD.into(), Value::String(wood.into()));
    components.insert(
        ITEM_MODEL.into(),
        Value::String(format!("sophisticatedstorage:{wood}_{}", family(kind))),
    );
    fastnbt::to_bytes(&item).ok()
}

pub(crate) fn remove_from_item(components: &mut Compound) {
    if let Some(Value::Compound(data)) = components.get_mut(CUSTOM_DATA)
        && data.remove(WOOD).is_some()
    {
        components.remove(ITEM_MODEL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_barrel_requires_mixed_or_nonstandard_wood() {
        let stack = |id: &str| {
            fastnbt::to_bytes(&Compound::from([("id".into(), Value::String(id.into()))]))
                .expect("encode crafting ingredient")
        };
        let planks = stack("minecraft:cherry_planks");
        let matching_slab = stack("minecraft:cherry_slab");
        let other_slab = stack("minecraft:oak_slab");
        let lever = stack("minecraft:lever");
        let mut recipe = Finish {
            recipe: "sophisticatedstorage:generic_barrel",
            grid: vec![&planks, &matching_slab, &lever],
            result: &[],
        };
        assert_eq!(recipe_wood(&recipe), None);
        recipe.grid[1] = &other_slab;
        assert_eq!(recipe_wood(&recipe), Some("spruce"));
    }
}
