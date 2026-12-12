//! Release defaults from BigStoneClustersModule, VanillaStoneClustersModule,
//! PermafrostModule and CorundumModule.
use std::{fs, sync::OnceLock};

use moddedmc_api::{worldgen_features::MAX_RADIUS, worldgen_sampling::Sampling};
use serde_json::Value;

use super::{Cluster, Kind, styles::Crystals};
use crate::world_generation;

pub(super) struct Biomes {
    pub allow: Vec<String>,
    pub additional: Option<Filter>,
}

pub(super) struct Filter {
    pub entries: Vec<String>,
    pub blacklist: bool,
}

impl Biomes {
    // CompoundBiomeConfig requires both tag and biome filters. The feature
    // registry can evaluate one allowlist directly at the source column.
    fn load(value: &Value, defaults: &[&str], deny: bool) -> Option<Self> {
        if value.is_array() {
            let allow = strings(value, &[]);
            return (!allow.is_empty()).then_some(Self {
                allow,
                additional: None,
            });
        }
        let tags = &value["tags"];
        let names = &value["biomes"];
        let tagged = defaults.first().is_some_and(|s| s.starts_with('#'));
        let mut tag_ids = strings(
            tags.get("biomeTagStrings").unwrap_or(&tags["biomeTags"]),
            if tagged { defaults } else { &[] },
        );
        for entry in &mut tag_ids {
            if !entry.starts_with('#') {
                entry.insert(0, '#');
            }
        }
        let ids = strings(
            names.get("biomeStrings").unwrap_or(&names["biomes"]),
            if tagged { &[] } else { defaults },
        );
        let tag_filter = Filter {
            entries: tag_ids,
            blacklist: tags["isBlacklist"].as_bool().unwrap_or(!tagged || deny),
        };
        let name_filter = Filter {
            entries: ids,
            blacklist: names["isBlacklist"].as_bool().unwrap_or(tagged || deny),
        };
        let mut filters = [tag_filter, name_filter];
        if filters.iter().any(|f| !f.blacklist && f.entries.is_empty()) {
            return None;
        }
        if filters[0].blacklist {
            filters.swap(0, 1);
        }
        let [first, second] = filters;
        if !first.blacklist {
            Some(Self {
                allow: first.entries,
                additional: (!second.entries.is_empty()).then_some(second),
            })
        } else {
            let entries: Vec<_> = first.entries.into_iter().chain(second.entries).collect();
            Some(Self {
                allow: Vec::new(),
                additional: (!entries.is_empty()).then_some(Filter {
                    entries,
                    blacklist: true,
                }),
            })
        }
    }
}

#[derive(Clone, Copy)]
struct Defaults {
    rarity: i32,
    height: [i32; 2],
    size: [i32; 2],
    variation: [i32; 2],
}

const STONE: Defaults = Defaults {
    rarity: 4,
    height: [20, 80],
    size: [14, 14],
    variation: [9, 9],
};
const MYALITE: Defaults = Defaults {
    rarity: 100,
    height: [58, 62],
    size: [20, 40],
    variation: [6, 10],
};
const PERMAFROST: Defaults = Defaults {
    rarity: 2,
    height: [105, 140],
    size: [72, 15],
    variation: [22, 4],
};
const CORUNDUM: Defaults = Defaults {
    rarity: 400,
    height: [0, 64],
    size: [36, 14],
    variation: [8, 6],
};

fn read(file: &str) -> Value {
    fs::read_to_string(moddedmc_api::data_dir().join(file))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn strings(value: &Value, default: &[&str]) -> Vec<String> {
    value.as_array().map_or_else(
        || default.iter().map(|s| String::from(*s)).collect(),
        |list| {
            list.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        },
    )
}

pub(super) fn hash(name: &str) -> i64 {
    i64::from(
        name.encode_utf16()
            .fold(0_i32, |v, c| v.wrapping_mul(31).wrapping_add(i32::from(c))),
    )
}

fn settings(
    sampling: Sampling,
    kind: Kind,
    config: &Value,
    defaults: Defaults,
    biomes: &[&str],
    dimension: String,
) -> Option<Cluster> {
    let salt_key = match &kind {
        Kind::Stone { block, .. } => *block,
        Kind::Corundum => "corundum",
        Kind::Permafrost => "permafrost",
    };
    let number = |key: &str, fallback| {
        config[key]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(fallback)
    };
    let rarity = number("rarity", defaults.rarity);
    let min_y = number("minYLevel", defaults.height[0]);
    let range = number("maxYLevel", defaults.height[1]).checked_sub(min_y)?;
    let range = if matches!(kind, Kind::Stone { .. }) {
        range.checked_abs()?
    } else {
        range
    };
    min_y.checked_add(range)?;
    let size = [
        number("horizontalSize", defaults.size[0]),
        number("verticalSize", defaults.size[1]),
    ];
    let variation = [
        number("horizontalVariation", defaults.variation[0]).max(1),
        number("verticalVariation", defaults.variation[1]).max(1),
    ];
    if config["enabled"] == false
        || rarity <= 0
        || range <= 0
        || size.iter().any(|&n| n <= 0)
        || size[0].saturating_add(variation[0]) > i32::from(MAX_RADIUS)
        || size[1].saturating_add(variation[1]) > 4096
    {
        return None;
    }
    let biomes = Biomes::load(&config["biomes"], biomes, matches!(kind, Kind::Corundum))?;
    let salt = hash(salt_key);
    let id = format!("quark:cluster_{}", salt_key.rsplit(':').next()?);
    Some(Cluster {
        id,
        dimension,
        biomes,
        kind,
        rarity,
        min_y,
        range,
        size,
        variation,
        salt,
        noise: sampling.simplex(salt, -4..=4)?,
        blocks: OnceLock::new(),
    })
}

pub(super) fn load(sampling: Sampling) -> (Vec<Cluster>, Crystals) {
    let stones = read("big-stone-clusters.json");
    let vanilla = read("vanilla-stone-clusters.json");
    let enabled = crate::stone_palette::new_stone_options();
    let replace = strings(
        &stones["blocksToReplace"],
        &[
            "minecraft:stone",
            "minecraft:andesite",
            "minecraft:diorite",
            "minecraft:granite",
            "minecraft:netherrack|minecraft:the_nether",
            "minecraft:end_stone|minecraft:the_end",
            "quark:limestone",
            "quark:jasper",
            "quark:slate",
        ],
    );
    let mut entries = Vec::new();
    for (block, name, filters) in [
        (
            "minecraft:calcite",
            "Calcite",
            &["#minecraft:is_mountain"][..],
        ),
        (
            "quark:limestone",
            "Limestone",
            &["#c:is_swamp", "#minecraft:is_ocean"],
        ),
        (
            "quark:jasper",
            "Jasper",
            &["#minecraft:is_badlands", "#c:is_sandy"],
        ),
        (
            "quark:shale",
            "Shale",
            &["#c:is_snowy", "#c:is_cold/overworld"],
        ),
        ("quark:myalite", "Myalite", &["minecraft:end_highlands"]),
        ("minecraft:granite", "Granite", &["#minecraft:is_mountain"]),
        (
            "minecraft:diorite",
            "Diorite",
            &["#c:is_savanna", "#c:is_jungle", "#c:is_mushroom"],
        ),
        ("minecraft:andesite", "Andesite", &["#minecraft:is_forest"]),
    ] {
        let experimental = matches!(name, "Granite" | "Diorite" | "Andesite");
        let config = if experimental {
            if vanilla["enabled"] != true {
                continue;
            }
            &vanilla
        } else {
            if stones["enabled"] == false || !enabled.allows(name) {
                continue;
            }
            &stones
        };
        let overrides = &config[name.to_ascii_lowercase()];
        let myalite = name == "Myalite";
        let default = if myalite {
            "minecraft:the_end"
        } else {
            "minecraft:overworld"
        };
        let defaults = if myalite { MYALITE } else { STONE };
        for (index, dimension) in world_generation::dimensions(&overrides["dimensions"], default)
            .into_iter()
            .enumerate()
        {
            let mode = Kind::Stone {
                block,
                in_air: myalite && overrides["generateInAir"] != false,
                replace: replace
                    .iter()
                    .filter_map(|item| match item.split_once('|') {
                        Some((id, dim)) => (dimension == dim).then(|| id.to_owned()),
                        None => Some(item.clone()),
                    })
                    .collect(),
            };
            if let Some(mut cluster) =
                settings(sampling, mode, overrides, defaults, filters, dimension)
            {
                cluster.id = world_generation::feature_id(&cluster.id, index);
                entries.push(cluster);
            }
        }
    }
    let frost = read("permafrost.json");
    let crystal = read("corundum.json");
    for (module, defaults, biomes, frozen) in [
        (&frost, PERMAFROST, &["minecraft:frozen_peaks"][..], true),
        (&crystal, CORUNDUM, &["#minecraft:is_ocean"][..], false),
    ] {
        if module["enabled"] == false {
            continue;
        }
        let config = &module["generationSettings"];
        for (index, dimension) in
            world_generation::dimensions(&config["dimensions"], "minecraft:overworld")
                .into_iter()
                .enumerate()
        {
            let kind = if frozen {
                Kind::Permafrost
            } else {
                Kind::Corundum
            };
            if let Some(mut cluster) = settings(sampling, kind, config, defaults, biomes, dimension)
            {
                cluster.id = world_generation::feature_id(&cluster.id, index);
                entries.push(cluster);
            }
        }
    }
    (entries, Crystals::new(&crystal))
}
