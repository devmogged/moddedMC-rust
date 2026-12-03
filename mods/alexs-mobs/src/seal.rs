//! Alex's Mobs 1.22.9 seal.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const KIND: &str = "alexsmobs:seal";
const BREED: &str = "alexsmobs:seal_breedables";
const OFFERINGS: &str = "alexsmobs:seal_offerings";

fn floor_allowed(biome: &str, block: &str, tagged: bool) -> bool {
    if matches!(
        biome,
        "minecraft:frozen_ocean" | "minecraft:deep_frozen_ocean"
    ) {
        block == "minecraft:ice"
    } else {
        tagged
    }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[floor], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return false;
    }
    let Some(state) = c.describe_state(raw[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    floor_allowed(
        check.biome,
        block,
        t.contains("block", "alexsmobs:seal_spawns", block),
    ) && world
        .raw_brightness(check.position, 0)
        .is_some_and(|light| light > 8)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/seal");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:frog",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.18_f32 as f64),
                ("minecraft:follow_range", 16.),
                ("minecraft:armor", 0.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.45, 0.9, 0.765], false, "")?;
    m.add_spawn(reg, &Spawn {
        kind: KIND,
        biomes: "#minecraft:is_beach|#minecraft:is_overworld&#minecraft:is_ocean&#forge:is_cold/overworld|minecraft:cold_ocean|minecraft:deep_cold_ocean|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|terralith:gravel_beach|biomesoplenty:dune_beach|minecraft:stony_shore",
        category: SpawnCategory::Creature,
        weight: 20,
        min_count: 3,
        max_count: 8,
        location: SpawnLocation::Unrestricted,
        carrier_rules: false,
    }, super::spawn_rule)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:seal_idle",
        "alexsmobs:seal_hurt",
        "alexsmobs:seal_hurt",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_ocean_requires_regular_ice_even_when_other_floor_is_tagged() {
        for biome in ["minecraft:frozen_ocean", "minecraft:deep_frozen_ocean"] {
            assert!(floor_allowed(biome, "minecraft:ice", false));
            assert!(!floor_allowed(biome, "minecraft:packed_ice", true));
        }
        assert!(floor_allowed("minecraft:beach", "minecraft:sand", true));
        assert!(!floor_allowed("minecraft:beach", "minecraft:ice", false));
    }
}
