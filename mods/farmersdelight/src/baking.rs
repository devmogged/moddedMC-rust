use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{self, Crafting, Finish, Finished},
    tags::{self, Tags},
};
use serde::{Deserialize, Serialize};

use super::drinks::MILK_BOTTLE;

const PIE_CRUST: &str = "farmersdelight:pie_crust";
const CAKE_FROM_MILK_BOTTLE: &str = "farmersdelight:cake_from_milk_bottle";
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = CRAFTING.set(crafting::require()?);
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let recipes: Vec<_> = [
        PIE_CRUST,
        CAKE_FROM_MILK_BOTTLE,
        FOOD_SERVING,
        "farmersdelight:sweet_berry_cheesecake",
        "farmersdelight:chocolate_pie",
    ]
    .into_iter()
    .chain(DOUGH)
    .collect();
    CRAFTING
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .finish_recipes(registry, &recipes, finish)
}

#[derive(Deserialize)]
struct Ingredient<'a> {
    id: &'a str,
}

#[derive(Serialize)]
struct Remainder<'a> {
    id: &'a str,
    count: i32,
}

fn finish(matched: &Finish<'_>) -> Option<Finished> {
    if matched.recipe == FOOD_SERVING {
        return finish_serving(matched);
    }
    if DOUGH.contains(&matched.recipe) {
        return finish_dough(matched);
    }
    let crafting = CRAFTING.get()?;
    let mut remainders = Vec::new();
    for (slot, stack) in matched.grid.iter().copied().enumerate() {
        if stack.is_empty() {
            continue;
        }
        let ingredient = fastnbt::from_bytes::<Ingredient<'_>>(stack).ok()?;
        // The released custom Milk Bottle returns a bottle when used as an ingredient.
        let remainder = if ingredient.id == MILK_BOTTLE {
            Some(
                fastnbt::to_bytes(&Remainder {
                    id: "minecraft:glass_bottle",
                    count: 1,
                })
                .ok()?,
            )
        } else {
            crafting.remainder(stack)
        };
        if let Some(remainder) = remainder {
            remainders.push((slot, remainder));
        }
    }
    Some(Finished {
        result: matched.result.to_vec(),
        remainders,
    })
}
const FOOD_SERVING: &str = "farmersdelight:food_serving";
const DOUGH: [&str; 8] = [
    "farmersdelight:wheat_dough_from_water",
    "farmersdelight:wheat_dough_from_water_2",
    "farmersdelight:wheat_dough_from_water_3",
    "farmersdelight:wheat_dough_from_water_4",
    "farmersdelight:wheat_dough_from_water_5",
    "farmersdelight:wheat_dough_from_water_6",
    "farmersdelight:wheat_dough_from_water_7",
    "farmersdelight:wheat_dough_from_water_8",
];

fn finish_dough(matched: &Finish<'_>) -> Option<Finished> {
    let tags = *TAGS.get()?;
    let mut wheat = false;
    let mut remainders = Vec::new();
    for (slot, bytes) in matched.grid.iter().copied().enumerate() {
        let Some(ingredient) = crate::pot::Stack::read(bytes) else {
            continue;
        };
        if ingredient.id == "minecraft:wheat" {
            // The Java matcher checks exact wheat before consulting the water-bucket tag.
            if wheat {
                return None;
            }
            wheat = true;
        } else if tags.contains("item", "c:buckets/water", &ingredient.id) {
            remainders.push((slot, ingredient.with_count(1).bytes()?));
        } else {
            return None;
        }
    }
    (wheat && !remainders.is_empty()).then(|| Finished {
        result: matched.result.to_vec(),
        remainders,
    })
}

fn finish_serving(matched: &Finish<'_>) -> Option<Finished> {
    let mut inputs = matched
        .grid
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(slot, bytes)| Some((slot, crate::pot::Stack::read(bytes)?)));
    let (first, second) = (inputs.next()?, inputs.next()?);
    if inputs.next().is_some() {
        return None;
    }
    let ((pot_slot, pot), (container_slot, container)) = if first.1.id == crate::pot::ID {
        (first, second)
    } else {
        (second, first)
    };
    let (result, pot) = crate::pot::serve_portable(pot, &container.id)?;
    let mut remainders = vec![(pot_slot, pot)];
    if container_slot < pot_slot
        && let Some(container) = CRAFTING.get()?.remainder(&container.bytes()?)
    {
        remainders.push((container_slot, container));
    }
    Some(Finished { result, remainders })
}
