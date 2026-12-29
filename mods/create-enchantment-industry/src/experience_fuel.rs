//! Fabric 2.5.4 ExperienceFuel.get and ExperienceHelper.getExperienceFromFluid.
use crate::data_maps;
use moddedmc_api::{
    InterfaceUnavailable, fluid_world,
    services::create_item_emptying::{self, Emptying},
    stacks::{self, ItemStacks, StacksExtension},
};
use serde_json::Value;
use std::{collections::HashMap, sync::OnceLock};

static ITEMS: OnceLock<ItemStacks> = OnceLock::new();
static DRAIN: OnceLock<Emptying> = OnceLock::new();
static MAPS: data_maps::Cache<Maps> = data_maps::Cache::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let items = stacks::require()?;
    items.require_extension(StacksExtension::RegistryId)?;
    items.require_extension(StacksExtension::Match)?;
    items.require_extension(StacksExtension::CraftingRemainder)?;
    let _ = ITEMS.set(items);
    fluid_world::require_registry()?;
    Ok(())
}

pub fn register() -> Result<(), InterfaceUnavailable> {
    let _ = DRAIN.set(create_item_emptying::require()?);
    Ok(())
}

#[derive(Clone)]
pub struct Fuel {
    pub tank: usize,
    pub amount: u32,
    pub remainder: Option<Vec<u8>>,
}

#[derive(Default)]
struct Maps {
    items: HashMap<String, Fuel>,
    units: HashMap<String, u32>,
}

fn positive(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .filter(|n| (1..=i32::MAX as u64).contains(n))
        .map(|n| n as u32)
}

fn decode(value: &Value) -> Option<Fuel> {
    if let Some(amount) = positive(value) {
        return Some(Fuel {
            amount,
            tank: 0,
            remainder: None,
        });
    }
    let amount = positive(value.get("experience")?)?;
    let tank = match value.get("special") {
        None => 0,
        Some(v) => usize::from(v.as_bool()?),
    };
    let remainder = match value.get("using_convert_to") {
        None => None,
        Some(stack) => {
            let id = stack.get("id")?.as_str()?;
            if stack.as_object()?.len() != 2 || stack.get("Count")?.as_i64()? != 1 {
                return None;
            }
            ITEMS.get()?.registry_id(id)?;
            Some(fastnbt::to_bytes(&fastnbt::nbt!({"id":id,"count":1})).ok()?)
        }
    };
    Some(Fuel {
        tank,
        amount,
        remainder,
    })
}

fn load(generation: u64) -> Option<Maps> {
    let items = ITEMS.get()?;
    let fluids = fluid_world::require_registry().ok()?;
    Some(Maps {
        items: data_maps::load(
            generation,
            "item",
            "experience_fuel",
            |id| items.registry_id(id).is_some(),
            decode,
        )?,
        units: data_maps::load(
            generation,
            "fluid",
            "unit/experience",
            |id| fluids.registry_id(id).is_some(),
            positive,
        )?,
    })
}

/// Resolve the fluid represented by one ghost sample without consuming it.
/// The unsided Hatch service accepts plain fluid variants only.
pub(crate) fn sample_fluid(stack: &[u8]) -> Option<(String, u32)> {
    let drained = DRAIN.get()?.simulate(stack)?;
    if !drained.fluid.components.is_empty() {
        return None;
    }
    let id = drained.fluid.id;
    let unit = if id == crate::blaze_fuel::XP {
        1
    } else {
        let maps = MAPS.current(
            load,
            "Cannot load experience fuel maps, keeping the previous values",
        );
        *maps.units.get(&id)?
    };
    Some((id, unit))
}

pub fn get(id: &str, stack: &[u8]) -> Option<Fuel> {
    let maps = MAPS.current(
        load,
        "Cannot load experience fuel maps, keeping the previous values",
    );
    if let Some(mut fuel) = maps.items.get(id).cloned() {
        if fuel.remainder.is_none() {
            fuel.remainder = ITEMS.get()?.crafting_remainder(stack);
        }
        return Some(fuel);
    }
    let drained = DRAIN.get()?.simulate(stack)?;
    let amount = if drained.fluid.id == crate::blaze_fuel::XP {
        drained.amount
    } else {
        drained.amount / maps.units.get(&drained.fluid.id)?
    };
    (amount > 0).then_some(Fuel {
        tank: 0,
        amount,
        remainder: Some(drained.remainder),
    })
}
