//! Jerboa's release attributes, natural spawn predicate and fall immunity.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects, mob_ai,
    entities::Entity,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const JERBOA: &str = "alexsmobs:jerboa";
const SOUNDS: [&str; 3] = ["alexsmobs:jerboa_idle", "alexsmobs:jerboa_hurt", "alexsmobs:jerboa_hurt"];
const LOOT: &str = "alexsmobs:entities/jerboa";
const BIOMES: &[&str] = &[
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    let world = content::require()?;
    world.require_extension(WorldExtension::Surface)?;
    world.require_extension(WorldExtension::SkyLight)?;
    effects::require()?.require_mob_sounds()?;
    mobs::require_loot()?.require_select_default()
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: the rabbit carrier provides hopping, but custom jump control,
    // exact baby geometry and suppression of native goals need host support.
    mobs.add_mob(
        reg,
        &Mob {
            id: JERBOA,
            carrier: "minecraft:rabbit",
            attributes: &[
                ("minecraft:max_health", 4.0),
                ("minecraft:movement_speed", 0.45_f32 as f64),
            ],
        },
    )?;
    for biome in BIOMES {
        mobs.add_spawn(
            reg,
            &Spawn {
                kind: JERBOA,
                biomes: biome,
                category: SpawnCategory::Ambient,
                weight: 12,
                min_count: 1,
                max_count: 3,
                location: SpawnLocation::OnGround,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
    }
    effects::require().map_err(missing)?.mob_sounds(reg, JERBOA, SOUNDS[0], SOUNDS[1], SOUNDS[2], "")?;
    mobs.on_death(reg, JERBOA, death)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, JERBOA, super::hurt_veto)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, LOOT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_sounds_and_empty_loot() {
        assert_eq!(SOUNDS, ["alexsmobs:jerboa_idle", "alexsmobs:jerboa_hurt", "alexsmobs:jerboa_hurt"]);
        let loot: serde_json::Value = serde_json::from_str(include_str!("../resources/data/alexsmobs/loot_table/entities/jerboa.json")).unwrap();
        assert_eq!(LOOT, "alexsmobs:entities/jerboa");
        assert!(loot["pools"].as_array().unwrap().is_empty());
    }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let above = Pos {
        y: check.position.y + 1,
        ..check.position
    };
    // EntityJerboa.canJerboaSpawn requires sky visibility and raw light <= 4;
    // AMConfig.jerboaSpawnRolls defaults to 2.
    world.can_see_sky(above)
        && world
            .sky_darken()
            .and_then(|dark| world.raw_brightness(check.position, dark))
            .is_some_and(|light| light <= 4)
        && super::random(2) == 0
}
