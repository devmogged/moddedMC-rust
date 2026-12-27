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
    Some(Finished {
        result: matched.result.to_vec(),
        remainders: dough_remainders(&matched.grid, |id| {
            tags.contains("item", "c:buckets/water", id)
        })?,
    })
}

type DoughRemainders = Vec<(usize, Vec<u8>)>;

fn dough_remainders(
    grid: &[&[u8]],
    is_water_bucket: impl Fn(&str) -> bool,
) -> Option<DoughRemainders> {
    let mut wheat = false;
    let mut remainders = Vec::new();
    for (slot, bytes) in grid.iter().copied().enumerate() {
        let Some(ingredient) = crate::pot::Stack::read(bytes) else {
            continue;
        };
        if ingredient.id == "minecraft:wheat" {
            // The Java matcher checks exact wheat before consulting the water-bucket tag.
            if wheat {
                return None;
            }
            wheat = true;
        } else if is_water_bucket(&ingredient.id) {
            remainders.push((slot, ingredient.with_count(1).bytes()?));
        } else {
            return None;
        }
    }
    (wheat && !remainders.is_empty()).then_some(remainders)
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

#[cfg(test)]
mod dough_tests {
    use super::dough_remainders;
    use crate::pot::Stack;

    fn saved(id: &str) -> Vec<u8> {
        Stack::plain(id).bytes().expect("serializable ingredient")
    }

    fn widened_water_tag(id: &str) -> bool {
        matches!(id, "minecraft:wheat" | "minecraft:water_bucket")
    }

    #[test]
    fn duplicate_wheat_is_not_a_water_catalyst_even_in_widened_tag() {
        let wheat = saved("minecraft:wheat");
        let water = saved("minecraft:water_bucket");
        assert!(dough_remainders(&[&wheat, &wheat], widened_water_tag).is_none());
        assert!(dough_remainders(&[&wheat, &water, &wheat], widened_water_tag).is_none());
    }

    #[test]
    fn only_water_returns_to_its_original_slot() {
        let wheat = saved("minecraft:wheat");
        let water = saved("minecraft:water_bucket");
        use fastnbt::Value;
        use std::collections::HashMap;
        let marker = HashMap::from([
            ("id", Value::String("minecraft:water_bucket".into())),
            ("count", Value::Int(1)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("fixture_marker".into(), Value::Int(47))])),
                )])),
            ),
        ]);
        let marked = fastnbt::to_bytes(&marker).expect("serializable marker");
        let returned = dough_remainders(&[&[], &marked, &wheat, &water], widened_water_tag)
            .expect("single wheat and valid tagged water");
        assert_eq!(
            returned.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
            [1, 3]
        );
        let retained = Stack::read(&returned[0].1).expect("decodable water");
        assert_eq!(retained.id, "minecraft:water_bucket");
        assert_eq!(retained.count, 1);
        assert_eq!(
            retained.custom_field("fixture_marker"),
            Some(&fastnbt::Value::Int(47))
        );
        assert!(dough_remainders(&[&wheat], widened_water_tag).is_none());
        assert!(dough_remainders(&[&water], widened_water_tag).is_none());
    }
}
