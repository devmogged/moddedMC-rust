use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{self, Crafting, Finish, Finished},
};
use serde::{Deserialize, Serialize};

use super::drinks::MILK_BOTTLE;

const PIE_CRUST: &str = "farmersdelight:pie_crust";
const CAKE_FROM_MILK_BOTTLE: &str = "farmersdelight:cake_from_milk_bottle";
static CRAFTING: OnceLock<Crafting> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = CRAFTING.set(crafting::require()?);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    CRAFTING
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .finish_recipes(registry, &[PIE_CRUST, CAKE_FROM_MILK_BOTTLE], finish)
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
