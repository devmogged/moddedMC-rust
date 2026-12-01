//! Pack 6a: release 1.22.9 base attributes, spawning and items.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    entities::Entity,
    items::{self, Item},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const ORCA: &str = "alexsmobs:orca";
pub const SUNBIRD: &str = "alexsmobs:sunbird";
pub const ENDERGRADE: &str = "alexsmobs:endergrade";
pub const SHARK: &str = "alexsmobs:hammerhead_shark";
pub const LOBSTER: &str = "alexsmobs:lobster";

pub fn is_species(kind: &str) -> bool {
    matches!(kind, ORCA | SUNBIRD | ENDERGRADE | SHARK | LOBSTER)
}

struct Species {
    kind: &'static str,
    carrier: &'static str,
    attributes: &'static [(&'static str, f64)],
    biomes: &'static [&'static str],
    category: SpawnCategory,
    location: SpawnLocation,
    weight: i32,
    group: (i32, i32),
}

// AMEntityRegistry, AMWorldRegistry, AMConfig, each entity's bakeAttributes
// and DefaultBiomes. The existing ABI takes a single biome selector.
// shortcut: use vanilla members of the Forge temperature intersections until
// host-spawn-config supports arbitrary tag intersections and reload.
const SPECIES: &[Species] = &[
    Species {
        kind: ORCA,
        carrier: "minecraft:dolphin",
        attributes: &[
            ("minecraft:max_health", 60.0),
            ("minecraft:follow_range", 64.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 10.0),
            ("minecraft:knockback_resistance", 0.7_f32 as f64),
            ("minecraft:movement_speed", 1.35_f32 as f64),
        ],
        biomes: &[
            "minecraft:cold_ocean",
            "minecraft:deep_cold_ocean",
            "minecraft:frozen_ocean",
            "minecraft:deep_frozen_ocean",
        ],
        category: SpawnCategory::WaterCreature,
        location: SpawnLocation::InWater,
        weight: 2,
        group: (3, 4),
    },
    Species {
        kind: SUNBIRD,
        carrier: "minecraft:parrot",
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:follow_range", 64.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 1.0),
        ],
        biomes: &[
            "minecraft:snowy_slopes",
            "minecraft:frozen_peaks",
            "minecraft:jagged_peaks",
            "minecraft:stony_peaks",
            "minecraft:meadow",
            "minecraft:grove",
            "terralith:blooming_valley",
            "terralith:emerald_peaks",
            "terralith:painted_mountains",
            "terralith:rocky_mountains",
            "terralith:scarlet_mountains",
            "terralith:stony_spires",
            "terralith:volcanic_crater",
            "terralith:volcanic_peaks",
            "terralith:skylands_autumn",
            "terralith:skylands_spring",
            "terralith:skylands_summer",
            "terralith:skylands_winter",
            "terralith:savanna_badlands",
            "terralith:savanna_slopes",
            "terralith:yellowstone",
            "terralith:yosemite_cliffs",
            "terralith:bryce_canyon",
            "terralith:jungle_mountains",
            "terralith:haze_mountain",
            "terralith:windswept_spires",
            "terralith:desert_spires",
            "terralith:desert_canyon",
            "terralith:basalt_cliffs",
            "terralith:granite_cliffs",
            "terralith:white_cliffs",
        ],
        category: SpawnCategory::Creature,
        location: SpawnLocation::Unrestricted,
        weight: 5,
        group: (1, 1),
    },
    Species {
        kind: ENDERGRADE,
        carrier: "minecraft:pig",
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: &[
            "minecraft:end_highlands",
            "minecraft:end_midlands",
            "minecraft:end_barrens",
            "minecraft:small_end_islands",
        ],
        category: SpawnCategory::Creature,
        location: SpawnLocation::Unrestricted,
        weight: 10,
        group: (2, 6),
    },
    Species {
        kind: SHARK,
        carrier: "minecraft:cod",
        attributes: &[
            ("minecraft:max_health", 30.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 5.0),
            ("minecraft:movement_speed", 0.5_f32 as f64),
        ],
        biomes: &[
            "minecraft:warm_ocean",
            "minecraft:lukewarm_ocean",
            "minecraft:deep_lukewarm_ocean",
        ],
        category: SpawnCategory::WaterCreature,
        location: SpawnLocation::InWater,
        weight: 8,
        group: (2, 3),
    },
    Species {
        kind: LOBSTER,
        carrier: "minecraft:cod",
        attributes: &[
            ("minecraft:max_health", 5.0),
            ("minecraft:armor", 2.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: &[
            "#minecraft:is_beach",
            "terralith:gravel_beach",
            "minecraft:stony_shore",
        ],
        category: SpawnCategory::WaterAmbient,
        location: SpawnLocation::InWater,
        weight: 7,
        group: (3, 5),
    },
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    mobs::require_fish_buckets()?;
    items::require_arrow_ammo()?;
    items::require_defaults()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: carrier movement, models and goals are placeholders pending the
    // native lifecycle, navigation and client asset capabilities.
    for species in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id: species.kind,
                carrier: species.carrier,
                attributes: species.attributes,
            },
        )?;
        for &biomes in species.biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: species.kind,
                    biomes,
                    category: species.category,
                    weight: species.weight,
                    min_count: species.group.0,
                    max_count: species.group.1,
                    location: species.location,
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, SUNBIRD, super::desert::damage_allowed)?;
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:halo",
            "Halo",
            "minecraft:paper",
            "minecraft:item/gold_nugget",
        ),
        (
            "alexsmobs:shark_tooth_arrow",
            "Shark Tooth Arrow",
            "minecraft:arrow",
            "minecraft:item/arrow",
        ),
        (
            "alexsmobs:lobster_bucket",
            "Bucket of Lobster",
            "minecraft:cod_bucket",
            "minecraft:item/cod_bucket",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier,
                model,
            },
        )?;
    }
    // The released item is an ordinary, nondamageable stack of size one.
    let defaults = fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id", fastnbt::Value::String("minecraft:paper".into())),
        (
            "components",
            fastnbt::Value::Compound(std::collections::HashMap::from([(
                "minecraft:max_stack_size".into(),
                fastnbt::Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: "alexsmobs:chorus_on_a_stick",
            display_name: "Chorus Fruit on a Stick",
            carrier: "minecraft:paper",
            model: "minecraft:item/carrot_on_a_stick",
        },
        &defaults,
    )?;
    mobs::require_fish_buckets().map_err(missing)?.bind(
        reg,
        "alexsmobs:lobster_bucket",
        LOBSTER,
    )?;
    // The source Arrow.isInWater always returns false, retaining ordinary
    // air drag in water. The native binding retains pickup item identity.
    items::require_arrow_ammo().map_err(missing)?.bind(
        reg,
        "alexsmobs:shark_tooth_arrow",
        1.0,
        0.99_f32 as f64,
        arrow_hurt,
    )?;
    Ok(())
}

// shortcut: source-aware bonus damage and shield damage need an arrow
// callback with the actual projectile, shooter and native blocking context.
fn arrow_hurt(_: &str, _: Entity<'_>) {}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let water = || {
        world
            .fluid_id(check.position)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
    };
    match check.kind {
        // shortcut: sea level is the vanilla overworld default until
        // host-mob-world-queries exposes the generator's actual sea level.
        ORCA | SHARK => {
            check.position.y > 45
                && check.position.y < 63
                && water()
                && (check.kind != ORCA || super::random(6) == 0)
        }
        SUNBIRD => super::random(6) == 0,
        ENDERGRADE => {
            let below = moddedmc_api::Pos {
                y: check.position.y - 1,
                ..check.position
            };
            let mut states = [0];
            world.read(&[below], &mut states)
                && content::require()
                    .ok()
                    .and_then(|content| content.describe_state(states[0]))
                    .is_some_and(|state| {
                        !matches!(
                            state.split('[').next(),
                            Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
                        )
                    })
        }
        // InWater placement already requires water. The additional Java floor
        // tag OR water predicate cannot permit a nonwater natural candidate.
        LOBSTER => water(),
        _ => false,
    }
}
