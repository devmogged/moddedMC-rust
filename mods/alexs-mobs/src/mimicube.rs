//! Mimicube from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:mimicube";

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // AMWorldRegistry.java:28-29; AMConfig.java:204.
    world.has_named_structure_piece_at(check.position, "minecraft:end_city") == Some(true)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/mimicube");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::NamedStructurePieces)?;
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
            carrier: "minecraft:slime",
            attributes: &[
                ("minecraft:max_health", 30.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.45),
                ("minecraft:follow_range", 32.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg, KIND, [0.9, 0.9, 0.765], false, "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_end",
            category: SpawnCategory::Monster,
            weight: 40,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    mob_ai::require().map_err(missing)?.replace_goals(reg, KIND)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:mimicube_hurt",
        "alexsmobs:mimicube_hurt",
        "",
    )
}
