//! 1.21.1 used one special stew recipe for small flowers. The target's
//! enumerated vanilla recipes don't know about these six FlowerBlock subclasses.
use moddedmc_api::{
    RegistrationError, Registry,
    crafting::{self, Finished, NativeRecipe},
};

use super::HOST;

const RECIPE: &str = "farmersdelight:wild_crop_stew";
const BOWL: &str = "minecraft:bowl";
const RED: &str = "minecraft:red_mushroom";
const BROWN: &str = "minecraft:brown_mushroom";

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_native_serializers(registry, &[(RECIPE, Some(BOWL))], craft)
}

fn craft(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    let tags = HOST.get()?.tags;
    assemble(recipe, |id| {
        tags.contains("item", "minecraft:small_flowers", id)
    })
}

// ModBlocks -> WildCropBlock -> FlowerBlock. Durations are constructor
// arguments in seconds, not the ticks saved in suspicious_stew_effects.
fn flower(id: &str) -> Option<(&'static str, i32)> {
    Some(match id {
        "farmersdelight:wild_cabbages" => ("minecraft:strength", 6),
        "farmersdelight:wild_onions" => ("minecraft:fire_resistance", 6),
        "farmersdelight:wild_tomatoes" => ("minecraft:poison", 10),
        "farmersdelight:wild_carrots" => ("minecraft:mining_fatigue", 6),
        "farmersdelight:wild_potatoes" => ("minecraft:nausea", 8),
        "farmersdelight:wild_beetroots" => ("minecraft:water_breathing", 8),
        _ => return None,
    })
}

fn assemble(recipe: &NativeRecipe<'_>, small: impl Fn(&str) -> bool) -> Option<Finished> {
    if recipe.recipe != RECIPE
        || recipe.serializer != RECIPE
        || recipe.width < 2
        || recipe.height < 2
        || recipe.grid.len() != usize::from(recipe.width) * usize::from(recipe.height)
    {
        return None;
    }
    let (mut bowl, mut brown, mut red, mut effect) = (false, false, false, None);
    for bytes in recipe.grid.iter().filter(|bytes| !bytes.is_empty()) {
        let stack = crate::pot::Stack::read(bytes)?;
        match stack.id.as_str() {
            BOWL if !bowl => bowl = true,
            BROWN if !brown => brown = true,
            RED if !red => red = true,
            id if effect.is_none() => {
                effect = Some(flower(id)?);
                if !small(id) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if !(bowl && brown && red) {
        return None;
    }
    let (id, seconds) = effect?;
    let duration = seconds * 20;
    let result = fastnbt::nbt!({
        "id": "minecraft:suspicious_stew",
        "count": 1i32,
        "components": {
            "minecraft:suspicious_stew_effects": [{"id": id, "duration": duration}]
        }
    });
    Some(Finished {
        result: fastnbt::to_bytes(&result).ok()?,
        remainders: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str) -> Vec<u8> {
        crate::pot::Stack::plain(id).with_count(2).bytes().unwrap()
    }

    fn grid(cells: Vec<&[u8]>, size: u8) -> NativeRecipe<'_> {
        NativeRecipe {
            recipe: RECIPE,
            serializer: RECIPE,
            width: size,
            height: size,
            grid: cells,
        }
    }

    #[test]
    fn each_wild_flower_makes_one_stew_without_a_spare_bowl() {
        let (red, bowl, brown) = (stack(RED), stack(BOWL), stack(BROWN));
        for (plant, effect, ticks) in [
            ("wild_cabbages", "strength", 120),
            ("wild_onions", "fire_resistance", 120),
            ("wild_tomatoes", "poison", 200),
            ("wild_carrots", "mining_fatigue", 120),
            ("wild_potatoes", "nausea", 160),
            ("wild_beetroots", "water_breathing", 160),
        ] {
            let id = format!("farmersdelight:{plant}");
            let crop = stack(&id);
            let mut recipe = grid(vec![&red, &crop, &bowl, &brown], 2);
            let expected = format!("minecraft:{effect}");
            for _ in 0..4 {
                recipe.grid.rotate_left(1);
                let result = assemble(&recipe, |item| item == id).unwrap();
                assert!(result.remainders.is_empty());
                assert_eq!(
                    fastnbt::from_bytes::<fastnbt::Value>(&result.result).unwrap(),
                    fastnbt::nbt!({
                        "id": "minecraft:suspicious_stew", "count": 1i32, "components": {
                            "minecraft:suspicious_stew_effects": [{"id": expected.as_str(), "duration": ticks}]
                        }
                    })
                );
            }
        }
    }

    #[test]
    fn sparse_grid_still_needs_two_different_mushrooms_and_one_tagged_wild_flower() {
        let (red, bowl, brown) = (stack(RED), stack(BOWL), stack(BROWN));
        let crop = stack("farmersdelight:wild_carrots");
        let mut recipe = grid(vec![&bowl, &[], &crop, &[], &brown, &[], &[], &[], &red], 3);
        assert!(assemble(&recipe, |_| true).is_some());
        assert!(assemble(&recipe, |_| false).is_none());
        let stone = stack("minecraft:stone");
        for replacement in [&red[..], &brown, &bowl, &crop, &stone, &[0]] {
            recipe.grid[1] = replacement;
            assert!(assemble(&recipe, |_| true).is_none());
        }
        recipe.grid[1] = &[];
        for id in [
            "minecraft:poppy",
            super::super::RICE,
            super::super::SHRUB,
            "other:wild_carrots",
        ] {
            let other = stack(id);
            let competitor = grid(vec![&bowl, &brown, &red, &other], 2);
            assert!(assemble(&competitor, |_| true).is_none());
        }
        for replacement in [&red[..], &bowl, &crop, &[]] {
            recipe.grid[4] = replacement;
            assert!(assemble(&recipe, |_| true).is_none());
        }
    }
}
