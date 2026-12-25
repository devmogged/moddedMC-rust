//! Storage .137 barrel material recipe and item/block metadata handoff.
//! Crafting callbacks have no outline-world context. Use the 26.3 vanilla
//! registry's item-backed, unshifted default outline volumes, not collision
//! shape, opacity, tags or the handful of pre-baked fallback textures.
use std::sync::LazyLock;

use fastnbt::Value;
use moddedmc_api::{
    crafting::{Finished, NativeRecipe},
    interaction::BlockItemPlaced,
};

use crate::{
    API,
    blocks::{self, Family},
    cooking, decoration, filters,
    inventory::{Compound, decode_stack},
};

pub(crate) const SERIALIZER: &str = "sophisticated-storage:barrel_material";
pub(crate) const MATERIALS: &str = "sophisticatedstorage:barrel_materials";
pub(crate) const BAKED_MATERIALS: &[&str] = &[
    "minecraft:stone",
    "minecraft:cobblestone",
    "minecraft:stone_bricks",
    "minecraft:smooth_stone",
    "minecraft:bricks",
    "minecraft:deepslate_bricks",
    "minecraft:oak_planks",
];
static VANILLA_MATERIALS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    include_str!("../vanilla-26.3-full-outline-materials.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
});

pub(crate) fn material_index(id: &str) -> Option<usize> {
    VANILLA_MATERIALS.binary_search(&id).ok()
}

pub(crate) fn material_name(index: usize) -> Option<&'static str> {
    VANILLA_MATERIALS.get(index).copied()
}

const LEAVES: [&str; 7] = [
    "side",
    "side_trim",
    "bottom",
    "bottom_trim",
    "top",
    "top_trim",
    "top_inner_trim",
];
const GROUPS: [(&str, &[usize]); 6] = [
    ("all", &[0, 1, 2, 3, 4, 5, 6]),
    ("all_trim", &[1, 3, 5, 6]),
    ("all_but_trim", &[0, 2, 4]),
    ("top_all", &[4, 5, 6]),
    ("side_all", &[0, 1]),
    ("bottom_all", &[2, 3]),
];
const DEFAULTS: [&[usize]; 7] = [
    &[2, 4, 6],
    &[3, 5],
    &[0, 4, 6],
    &[1, 5],
    &[6, 0, 2],
    &[1, 3],
    &[5, 1, 3],
];
pub(crate) type Leaves<'a> = [Option<&'a str>; 7];

pub(crate) fn inflate(materials: &Compound) -> Option<Leaves<'_>> {
    if materials.is_empty() {
        return None;
    }
    let mut leaves = [None; LEAVES.len()];
    for (part, value) in materials {
        let Value::String(id) = value else {
            return None;
        };
        if !approved(id) {
            return None;
        }
        if let Some(index) = LEAVES.iter().position(|leaf| *leaf == part.as_str()) {
            if leaves[index].replace(id.as_str()).is_some() {
                return None;
            }
        } else {
            let (_, group) = GROUPS.iter().find(|(name, _)| *name == part.as_str())?;
            for &index in *group {
                if leaves[index].replace(id.as_str()).is_some() {
                    return None;
                }
            }
        }
    }
    Some(leaves)
}

pub(crate) fn compact(mut leaves: Leaves<'_>) -> Compound {
    let mut output = Compound::new();
    for (name, slots) in GROUPS {
        if let Some(id) = leaves[slots[0]]
            && slots.iter().all(|&index| leaves[index] == Some(id))
        {
            output.insert(name.into(), Value::String(id.into()));
            for &index in slots {
                leaves[index] = None;
            }
        }
    }
    for (part, id) in LEAVES.into_iter().zip(leaves) {
        if let Some(id) = id {
            output.insert(part.into(), Value::String(id.into()));
        }
    }
    output
}

fn targets(row: isize, column: isize) -> Option<&'static [usize]> {
    Some(match (row, column) {
        (-1, -1) => &[4],
        (-1, 0) => &[6, 4, 5],
        (-1, 1) => &[5],
        (0, -1) => &[0],
        (0, 1) => &[1],
        (1, -1) => &[2],
        (1, 0) => &[2, 3],
        (1, 1) => &[3],
        _ => return None,
    })
}

fn apply_grid<'a>(mut existing: Leaves<'a>, parts: &[(isize, isize, &'a str)]) -> Option<Compound> {
    if parts.is_empty()
        || (parts.iter().any(|&(r, c, _)| (r, c) == (1, -1))
            && parts.iter().any(|&(r, c, _)| (r, c) == (1, 0)))
    {
        return None;
    }
    for &(row, col, id) in parts {
        for (index, &slot) in targets(row, col)?.iter().enumerate() {
            // First target overwrites; the remaining targets only fill holes.
            if index == 0 || existing[slot].is_none() {
                existing[slot] = Some(id);
            }
        }
    }
    for (index, defaults) in DEFAULTS.into_iter().enumerate() {
        if existing[index].is_none() {
            existing[index] = defaults.iter().find_map(|&source| existing[source]);
        }
    }
    Some(compact(existing))
}

pub(crate) fn custom(item: &Compound) -> Option<Option<&Compound>> {
    let Some(components) = item.get("components") else {
        return Some(None);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    match components.get(decoration::CUSTOM) {
        None => Some(None),
        Some(Value::Compound(data)) => Some(Some(data)),
        _ => None,
    }
}

pub(crate) fn write_item(item: &mut Compound, materials: Compound) -> Option<()> {
    let components = decoration::compound_at_mut(item, "components")?;
    let data = decoration::compound_at_mut(components, decoration::CUSTOM)?;
    data.insert(MATERIALS.into(), Value::Compound(materials));
    Some(())
}

fn item_tints(item: &mut Compound, materials: &Compound) -> Option<()> {
    let mut tints = decoration::item_colors(item)?;
    let before = tints;
    if materials.contains_key("all") || materials.contains_key("all_but_trim") {
        tints[0] = -1;
    }
    if materials.contains_key("all") || materials.contains_key("all_trim") {
        tints[1] = -1;
    }
    if tints != before {
        decoration::tint_item(item, tints)?;
    }
    Some(())
}

pub(crate) fn approved(id: &str) -> bool {
    material_index(id).is_some()
}

pub(crate) fn sample(raw: &[u8]) -> Option<&'static str> {
    let item = decode_stack(raw)?;
    let id = filters::item_id(&item)?;
    let material = material_name(material_index(id)?)?;
    API.get()?.stacks.info(raw)?.block.then_some(material)
}

pub(crate) fn craft(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    let (width, height) = (usize::from(recipe.width), usize::from(recipe.height));
    if !(1..=3).contains(&width)
        || !(1..=3).contains(&height)
        || recipe.grid.len() != width * height
    {
        return None;
    }
    let mut barrel = None;
    let mut materials = Vec::new();
    for (index, raw) in recipe.grid.iter().enumerate() {
        if raw.is_empty() {
            continue;
        }
        let item = decode_stack(raw)?;
        let id = filters::item_id(&item)?;
        if blocks::STORAGE
            .iter()
            .any(|storage| storage.id == id && storage.family == Family::Barrel)
        {
            if barrel.replace((index, item)).is_some() {
                return None;
            }
        } else {
            materials.push((index, sample(raw)?));
        }
    }
    let (index, mut item) = barrel?;
    let parts: Vec<_> = materials
        .into_iter()
        .map(|(slot, id)| {
            (
                (slot / width) as isize - (index / width) as isize,
                (slot % width) as isize - (index % width) as isize,
                id,
            )
        })
        .collect();
    let old = match custom(&item)?.and_then(|data| data.get(MATERIALS)) {
        None => [None; LEAVES.len()],
        Some(Value::Compound(data)) => inflate(data)?,
        _ => return None,
    };
    let materials = apply_grid(old, &parts)?;
    item_tints(&mut item, &materials)?;
    write_item(&mut item, materials)?;
    item.insert("count".into(), Value::Int(1));
    Some(Finished {
        result: cooking::bytes(&item)?,
        remainders: Vec::new(),
    })
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    let apply = || {
        let storage = blocks::storage(event.state)?;
        if storage.family != Family::Barrel {
            return None;
        }
        let item = decode_stack(event.original)?;
        let Value::Compound(materials) = custom(&item)?.and_then(|data| data.get(MATERIALS))?
        else {
            return None;
        };
        inflate(materials)?;
        let saved = event.world.entity_snapshot(event.position)?;
        if blocks::storage(saved.state)?.id != storage.id {
            return None;
        }
        let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
        data.insert(MATERIALS.into(), Value::Compound(materials.clone()));
        // An older packed payload may still contain tints overwritten by a
        // new material recipe. The source stack is authoritative.
        decoration::set_array(
            &mut data,
            decoration::TINTS,
            decoration::item_colors(&item)?,
        );
        event
            .world
            .compare_entity(event.position, &saved, &cooking::bytes(&data)?)
            .then_some(())
    };
    let _ = apply();
}

pub(crate) fn decorate_drop(item: &mut Compound, saved: &Compound) -> Option<()> {
    let Value::Compound(materials) = saved.get(MATERIALS)? else {
        return None;
    };
    inflate(materials)?;
    if !blocks::STORAGE.iter().any(|storage| {
        storage.family == Family::Barrel && Some(storage.id) == filters::item_id(item)
    }) {
        return None;
    }
    write_item(item, materials.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_core_removes_main_not_accent() {
        let data = apply_grid([None; 7], &[(0, -1, "minecraft:stone")]).unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(
            data.get("all_but_trim"),
            Some(&Value::String("minecraft:stone".into()))
        );
        let mut item = Compound::new();
        decoration::tint_item(&mut item, [0x123456, 0xabcdef]).unwrap();
        item_tints(&mut item, &data).unwrap();
        assert_eq!(decoration::item_colors(&item), Some([-1, 0xabcdef]));
    }

    #[test]
    fn grid_refuses_unsupported_geometry_and_preserves_primary_target() {
        assert!(apply_grid([None; 7], &[(0, 2, "minecraft:stone")]).is_none());
        assert!(
            apply_grid(
                [None; 7],
                &[(1, -1, "minecraft:stone"), (1, 0, "minecraft:bricks")]
            )
            .is_none()
        );
        let mixed = apply_grid(
            [None; 7],
            &[(-1, -1, "minecraft:stone"), (-1, 0, "minecraft:bricks")],
        )
        .unwrap();
        let leaves = inflate(&mixed).unwrap();
        assert_eq!(
            &leaves[4..],
            &[
                Some("minecraft:stone"),
                Some("minecraft:bricks"),
                Some("minecraft:bricks")
            ]
        );
    }
}
