//! CaveTabletLootModifier runs after a matching table has generated all stacks.
use std::{collections::HashMap, fs::File, io::Read, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    container_loot::{self, LootResult, LootResultTransform},
};

use super::Config;
use crate::{
    release_settings::{self as release, StartupScalar},
    worldgen::licowitch_tower::{ORDINARY_LOOT, SECRET_LOOT},
};

struct Source {
    biome: &'static str,
    setting: StartupScalar<f64>,
    replace: bool,
    tables: &'static [&'static str],
}

const SOURCES: &[Source] = &[
    Source {
        biome: "abyssal_chasm",
        setting: release::ABYSSAL_TABLET_LOOT_CHANCE,
        replace: false,
        tables: &[
            "minecraft:chests/underwater_ruin_big",
            "minecraft:chests/underwater_ruin_small",
            "minecraft:chests/buried_treasure",
        ],
    },
    Source {
        biome: "candy_cavity",
        setting: release::CANDY_TABLET_LOOT_CHANCE,
        replace: false,
        tables: &[
            "alexscaves:chests/witch_hut",
            "betterwitchhuts:chests/hut_0",
            "nova_structures:chests/mangrove_witchhud",
        ],
    },
    Source {
        biome: "forlorn_hollows",
        setting: release::FORLORN_TABLET_LOOT_CHANCE,
        replace: false,
        tables: &["minecraft:chests/woodland_mansion"],
    },
    Source {
        biome: "magnetic_caves",
        setting: release::MAGNETIC_TABLET_LOOT_CHANCE,
        replace: false,
        tables: &[
            "minecraft:chests/bastion_treasure",
            "minecraft:chests/bastion_other",
            "minecraft:chests/bastion_bridge",
        ],
    },
    Source {
        biome: "primordial_caves",
        setting: release::PRIMORDIAL_TABLET_LOOT_CHANCE,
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
        setting: release::TOXIC_TABLET_LOOT_CHANCE,
        replace: false,
        tables: &["minecraft:chests/jungle_temple"],
    },
];

pub(crate) const CABIN_PREFIX: &str = "alexscaves:chests/underground_cabin_";
const RUIN_SOURCES: [(&str, &str); 2] = [
    ("alexscaves:chests/magnetic_ruins", "magnetic_caves"),
    ("alexscaves:chests/toxic_ruins", "toxic_caves"),
];

struct BoundTablet;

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
    fn probability(&self, config: &Config) -> f32 {
        if disabled(self.biome) {
            return 0.0;
        }
        self.setting.clamped(&config.root) as f32
    }
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    config: &Config,
) -> Result<(), RegistrationError> {
    let loot = container_loot::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if release::LOOT_CHEST_IN_WITCH_HUTS.or_default(&config.root) {
        moddedmc_api::worldgen_piece_chests::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(
                registry,
                "minecraft:swamp_hut",
                Pos { x: 2, y: 2, z: 6 },
                "alexscaves:chests/witch_hut",
            )?;
    }
    for table in [ORDINARY_LOOT, SECRET_LOOT] {
        loot.register_result_transform::<BoundTablet>(registry, table)?;
    }
    for (table, _) in RUIN_SOURCES {
        loot.register_result_transform::<BoundTablet>(registry, table)?;
    }
    let mut tablets = HashMap::new();
    for source in SOURCES {
        loot.register_result_transform::<BoundTablet>(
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

// These release tables tag each selected tablet, independently of the
// optional extra tablet rolled for vanilla treasure and archaeology.
impl LootResultTransform for BoundTablet {
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>> {
        let biome = match roll.table() {
            ORDINARY_LOOT | SECRET_LOOT => "candy_cavity",
            table => RUIN_SOURCES
                .into_iter()
                .find_map(|(id, biome)| (table == id).then_some(biome))
                .or_else(|| table.strip_prefix(CABIN_PREFIX))?,
        };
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
