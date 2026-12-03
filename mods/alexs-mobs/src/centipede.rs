//! Cave centipede from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects, entities,
    entities::Entity,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:centipede_head";

// DefaultBiomes.CAVES_MONSTER. Explicit cave biomes are independent alternatives.
const BIOMES: &str = "#minecraft:is_overworld&!#forge:no_default_monsters&!#minecraft:is_ocean&!#forge:is_mushroom&!minecraft:mushroom_fields&!minecraft:deep_dark|terralith:cave/andesite_caves|terralith:cave/desert_caves|terralith:cave/diorite_caves|terralith:cave/granite_caves|terralith:cave/ice_caves|terralith:cave/infested_caves|terralith:cave/thermal_caves|terralith:cave/crystal_caves";

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // The carrier supplies ordinary monster placement and darkness checks.
    check.position.y <= 0 && !world.can_see_sky(check.position)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/centipede_head");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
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
            carrier: "minecraft:spider",
            attributes: &[
                ("minecraft:max_health", 35.),
                ("minecraft:follow_range", 32.),
                ("minecraft:armor", 6.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:knockback_resistance", 0.5),
                ("minecraft:movement_speed", 0.22_f32 as f64),
                ("minecraft:step_height", 3.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.9, 0.9, 0.765], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 8,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: true,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:centipede_hurt",
        "alexsmobs:centipede_hurt",
        "alexsmobs:centipede_walk",
    )
}
