//! Alex's Mobs 1.22.9 cachalot whale.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:cachalot_whale";
const BIOMES: &str = "minecraft:cold_ocean|minecraft:deep_cold_ocean|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|minecraft:lukewarm_ocean|minecraft:deep_ocean|minecraft:deep_lukewarm_ocean|alexscaves:abyssal_chasm";

fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut up = check.position;
    if !water(world, up) {
        return false;
    }
    // shortcut: sea level is not exposed; vanilla ocean sea level is 63.
    while up.y < 78 && water(world, up) {
        up.y += 1;
    }
    up.y < 78 && world.can_see_sky(up)
}

fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/cachalot_whale");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:dolphin",
            attributes: &[
                ("minecraft:max_health", 160.),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 1.2_f32 as f64),
                ("minecraft:attack_damage", 30.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [9., 4., 3.4], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 2,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:cachalot_whale_idle",
        "alexsmobs:cachalot_whale_hurt",
        "alexsmobs:cachalot_whale_hurt",
        "",
    )?;
    Ok(())
}
