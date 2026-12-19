//! Abyssal Drowned can spawn with independently drawn pieces of diving equipment.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    entities::Entity,
    equipment::{self, Slot, SpawnRandom, vanilla_spawn_reason},
    mobs,
};
use serde::Deserialize;

use crate::release_settings::{
    DROWNED_DIVING_GEAR_SPAWN_CHANCE as DEFAULT_CHANCE,
    DROWNED_DIVING_GEAR_SPAWN_CHANCE_MAX as MAX_CHANCE,
    DROWNED_DIVING_GEAR_SPAWN_CHANCE_MIN as MIN_CHANCE,
};

const DROWNED: &str = "minecraft:drowned";
const ABYSSAL_CHASM: &str = "alexscaves:abyssal_chasm";
const ORIGIN: &str = "alexscaves:abyssal_drowned_gear";
const GEAR: [(Slot, &str); 4] = [
    (Slot::Head, "alexscaves:diving_helmet"),
    (Slot::Chest, "alexscaves:diving_chestplate"),
    (Slot::Legs, "alexscaves:diving_leggings"),
    (Slot::Feet, "alexscaves:diving_boots"),
];
static CHANCE: OnceLock<f64> = OnceLock::new();

#[derive(Deserialize)]
struct Config {
    drowned_diving_gear_spawn_chance: f64,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Surface)?;
    let equipment = equipment::require()?;
    equipment.require_living_armor()?;
    equipment.require_living_actions()?;
    equipment.require_vanilla_spawn()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let _ = CHANCE.set(chance());
    equipment.on_vanilla_spawn(registry, DROWNED, spawn)?;
    for (_, item) in GEAR {
        equipment.on_equipment_drop(registry, item, drop_chance)?;
    }
    Ok(())
}

fn chance() -> f64 {
    let path = moddedmc_api::data_dir().join("abyssal-equipment.json");
    let Ok(bytes) = std::fs::read(path) else {
        return DEFAULT_CHANCE;
    };
    match serde_json::from_slice::<Config>(&bytes) {
        Ok(config)
            if (MIN_CHANCE..=MAX_CHANCE).contains(&config.drowned_diving_gear_spawn_chance) =>
        {
            config.drowned_diving_gear_spawn_chance
        }
        _ => {
            moddedmc_api::warn(&format!(
                "Invalid Alex's Caves drowned diving gear chance; using {DEFAULT_CHANCE}"
            ));
            DEFAULT_CHANCE
        }
    }
}

fn spawn(world: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if matches!(
        reason,
        vanilla_spawn_reason::LOAD | vanilla_spawn_reason::DIMENSION_TRAVEL
    ) {
        return;
    }
    let (Ok(equipment), Some(view)) = (equipment::require(), mob.view()) else {
        return;
    };
    if mobs::require().ok().and_then(|api| api.kind(mob)).is_some()
        || world.in_biome(Pos::from_coords(view.position), ABYSSAL_CHASM) != Some(true)
        || !equipment
            .living_armor(mob)
            .is_some_and(|armor| armor.iter().all(|id| id == "minecraft:air"))
    {
        return;
    }
    let chance = CHANCE.get().copied().unwrap_or(DEFAULT_CHANCE);
    for ((slot, item), give) in GEAR
        .into_iter()
        .zip(select_gear(chance, || random.next_f32()))
    {
        if give && let Ok(bytes) = nbt_for_gear(item) {
            equipment.set_living_equipment(mob, slot, Some(&bytes), false);
        }
    }
}

fn select_gear(chance: f64, mut draw: impl FnMut() -> f32) -> [bool; 4] {
    std::array::from_fn(|_| f64::from(draw()) < chance)
}

fn nbt_for_gear(item: &str) -> fastnbt::error::Result<Vec<u8>> {
    fastnbt::to_bytes(&nbt!({
        "id": item,
        "count": 1i32,
        "components": { "minecraft:custom_data": { "alexscaves:abyssal_drowned_gear": 1i8 } },
    }))
}

fn drop_chance(stack: &[u8], _: bool, _: u32) -> Option<f32> {
    let stack = fastnbt::from_bytes::<HashMap<String, Value>>(stack).ok()?;
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    matches!(data.get(ORIGIN), Some(Value::Byte(1))).then_some(0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_draw_in_slot_order_at_release_default() {
        let mut rolls = [0.0, 0.4, 0.19, 0.95].into_iter();
        assert_eq!(
            select_gear(DEFAULT_CHANCE, || rolls.next().unwrap()),
            [true, false, true, false]
        );
        assert_eq!(select_gear(0.0, || 0.0), [false; 4]);
        assert_eq!(select_gear(1.0, || 0.999), [true; 4]);
    }

    #[test]
    fn only_factory_stamped_equipment_changes_the_drop_default() {
        let (_, helmet) = GEAR[0];
        let marked = nbt_for_gear(helmet).unwrap();
        assert_eq!(drop_chance(&marked, true, 0), Some(0.5));
        let normal = fastnbt::to_bytes(&nbt!({"id":helmet,"count":1i32})).unwrap();
        assert_eq!(drop_chance(&normal, true, 0), None);
    }
}
