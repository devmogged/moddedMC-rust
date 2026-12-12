//! CaveTabletLootModifier runs after a matching table has generated all stacks.
use std::{collections::HashMap, fs::File, io::Read, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    container_loot::{self, LootResult, LootResultTransform},
};

struct Source {
    biome: &'static str,
    key: &'static str,
    chance: f64,
    replace: bool,
    tables: &'static [&'static str],
}

const SOURCES: &[Source] = &[
    Source {
        biome: "abyssal_chasm",
        key: "abyssal_tablet_loot_chance",
        chance: 0.4,
        replace: false,
        tables: &[
            "minecraft:chests/underwater_ruin_big",
            "minecraft:chests/underwater_ruin_small",
            "minecraft:chests/buried_treasure",
        ],
    },
    Source {
        biome: "candy_cavity",
        key: "candy_cavity_loot_chance",
        chance: 0.9,
        replace: false,
        tables: &[
            "alexscaves:chests/witch_hut",
            "betterwitchhuts:chests/hut_0",
            "nova_structures:chests/mangrove_witchhud",
        ],
    },
    Source {
        biome: "forlorn_hollows",
        key: "forlorn_tablet_loot_chance",
        chance: 0.75,
        replace: false,
        tables: &["minecraft:chests/woodland_mansion"],
    },
    Source {
        biome: "magnetic_caves",
        key: "magnetic_tablet_loot_chance",
        chance: 0.45,
        replace: false,
        tables: &[
            "minecraft:chests/bastion_treasure",
            "minecraft:chests/bastion_other",
            "minecraft:chests/bastion_bridge",
        ],
    },
    Source {
        biome: "primordial_caves",
        key: "primordial_tablet_loot_chance",
        chance: 0.15,
        replace: true,
        tables: &[
            "minecraft:archaeology/desert_well",
            "minecraft:archaeology/desert_pyramid",
            "minecraft:archaeology/trail_ruins_rare",
            "minecraft:archaeology/ocean_ruin_warm",
            "minecraft:archaeology/ocean_ruin_cold",
        ],
    },
    Source {
        biome: "toxic_caves",
        key: "toxic_tablet_loot_chance",
        chance: 0.5,
        replace: false,
        tables: &["minecraft:chests/jungle_temple"],
    },
];

pub(crate) const CABIN_PREFIX: &str = "alexscaves:chests/underground_cabin_";

struct Cabin;

struct Tablet {
    chance: f32,
    replace: bool,
    stack: Vec<u8>,
}

static TABLETS: OnceLock<HashMap<&'static str, Tablet>> = OnceLock::new();

pub(crate) fn disabled(biome: &str) -> bool {
    let path = format!("config/alexscaves_biome_generation/{biome}.json");
    let Ok(file) = File::open(path) else {
        return false;
    };
    serde_json::from_reader::<_, serde_json::Value>(file.take(64 * 1024))
        .is_ok_and(|config| config["disabled_completely"] == true)
}

impl Source {
    fn probability(&self, config: &toml::Table) -> f32 {
        if disabled(self.biome) {
            return 0.0;
        }
        config
            .get(self.key)
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| v.is_finite())
            .unwrap_or(self.chance)
            .clamp(0.0, 1.0) as f32
    }
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    config: &toml::Table,
) -> Result<(), RegistrationError> {
    let loot = container_loot::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if config
        .get("loot_chest_in_witch_huts")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true)
    {
        moddedmc_api::worldgen_piece_chests::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(
                registry,
                "minecraft:swamp_hut",
                Pos { x: 2, y: 2, z: 6 },
                "alexscaves:chests/witch_hut",
            )?;
    }
    let mut tablets = HashMap::new();
    for source in SOURCES {
        loot.register_result_transform::<Cabin>(
            registry,
            &format!("{CABIN_PREFIX}{}", source.biome),
        )?;
        let chance = source.probability(config);
        let biome = format!("alexscaves:{}", source.biome);
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "alexscaves:cave_tablet",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"CaveBiome": biome}}
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        for &table in source.tables {
            loot.register_result_transform::<Tablet>(registry, table)?;
            tablets.insert(
                table,
                Tablet {
                    chance,
                    replace: source.replace,
                    stack: stack.clone(),
                },
            );
        }
    }
    TABLETS
        .set(tablets)
        .map_err(|_| RegistrationError::DuplicateId)
}

impl LootResultTransform for Tablet {
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>> {
        let tablet = TABLETS.get()?.get(roll.table())?;
        // A disabled biome still advances the table's random stream.
        if roll.next_f32() >= tablet.chance {
            return None;
        }
        let mut items = if tablet.replace {
            Vec::new()
        } else {
            roll.stacks().map(<[u8]>::to_vec).collect()
        };
        items.push(tablet.stack.clone());
        Some(items)
    }
}

// The cabin tables use set_nbt on each selected tablet. This is independent
// of the optional extra tablet rolled for vanilla treasure and archaeology.
impl LootResultTransform for Cabin {
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>> {
        let biome = roll.table().strip_prefix(CABIN_PREFIX)?;
        let mut output = Vec::with_capacity(roll.stacks().len());
        let mut changed = false;
        for bytes in roll.stacks() {
            let mut item: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(bytes).ok()?;
            if !matches!(item.get("id"), Some(fastnbt::Value::String(id)) if id == "alexscaves:cave_tablet")
            {
                output.push(bytes.to_vec());
                continue;
            }
            let components = item
                .entry("components".into())
                .or_insert_with(|| fastnbt::Value::Compound(HashMap::new()));
            let fastnbt::Value::Compound(components) = components else {
                return None;
            };
            let custom = components
                .entry("minecraft:custom_data".into())
                .or_insert_with(|| fastnbt::Value::Compound(HashMap::new()));
            let fastnbt::Value::Compound(custom) = custom else {
                return None;
            };
            custom.insert(
                "CaveBiome".into(),
                fastnbt::Value::String(format!("alexscaves:{biome}")),
            );
            output.push(fastnbt::to_bytes(&item).ok()?);
            changed = true;
        }
        changed.then_some(output)
    }
}
