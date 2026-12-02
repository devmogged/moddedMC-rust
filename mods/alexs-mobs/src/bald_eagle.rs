//! Bald eagle from Alex's Mobs 1.22.9 (EntityBaldEagle).
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:bald_eagle";
const BIOMES: &str = "minecraft:grove|minecraft:windswept_forest|terralith:blooming_plateau|terralith:blooming_valley|terralith:bryce_canyon|terralith:skylands_autumn|terralith:skylands_spring|terralith:skylands_winter|terralith:lavender_forest|terralith:lavender_valley|terralith:moonlight_valley|terralith:moonlight_grove|terralith:sakura_grove|terralith:sakura_valley|terralith:haze_mountain|terralith:temperate_highlands|terralith:alpine_grove|biomesoplenty:jade_cliffs";

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|light| light > 8)
}

pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/bald_eagle");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::RawBrightness)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 16.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 5.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.5, 0.95, 0.95 * 0.85],
        false,
        "",
    )?;
    // shortcut: explicit named biomes; custom Forge/Citadel hill + coniferous tag intersection is not represented in the spawn pool.
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 15,
            min_count: 2,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    moddedmc_api::mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, KIND, super::hurt_veto)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:bald_eagle_idle",
        "alexsmobs:bald_eagle_hurt",
        "alexsmobs:bald_eagle_hurt",
        "",
    )?;
    Ok(())
}
