//! Zeta WorldGenHandler and the single feature callback pair shared by Quark.
use std::fs;

use moddedmc_api::{
    Pos,
    tags::Tags,
    worldgen_features::{Placement, Region, Source, Step},
};
use serde_json::Value;

pub(crate) struct Biomes {
    pub allow: Vec<String>,
    additional: Option<Filter>,
}

struct Filter {
    entries: Vec<String>,
    blacklist: bool,
}

impl Biomes {
    // CompoundBiomeConfig requires both tag and biome filters. The feature
    // registry can evaluate one allowlist directly at the source column.
    pub(crate) fn load(value: &Value, defaults: &[&str], deny: bool) -> Option<Self> {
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

    /// The spawn registry accepts unions of intersections. Distribute two
    /// allowlists so the pool also has the right weight in excluded biomes.
    pub(crate) fn spawn_expression(&self, exclusion: Option<&str>) -> String {
        let mut groups = self.allow.clone();
        let mut denied = Vec::new();
        if let Some(tag) = exclusion {
            denied.push(format!("!#{tag}"));
        }
        if let Some(filter) = &self.additional {
            if filter.blacklist {
                denied.extend(filter.entries.iter().map(|id| format!("!{id}")));
            } else {
                groups = groups
                    .iter()
                    .flat_map(|group| filter.entries.iter().map(move |id| format!("{group}&{id}")))
                    .collect();
            }
        }
        if groups.is_empty() {
            // The registry accepts only nonempty unions of intersections.
            if denied.is_empty() {
                return "minecraft:plains|!minecraft:plains".into();
            }
            return denied.join("&");
        }
        if !denied.is_empty() {
            let suffix = format!("&{}", denied.join("&"));
            for group in &mut groups {
                group.push_str(&suffix);
            }
        }
        groups.join("|")
    }

    pub(crate) fn needs_filter(&self) -> bool {
        self.additional.is_some()
    }

    pub(crate) fn matches(&self, tags: Tags, biome: &str) -> bool {
        let matches = |id: &String| {
            id == biome
                || id
                    .strip_prefix('#')
                    .is_some_and(|tag| tags.contains("worldgen/biome", tag, biome))
        };
        (self.allow.is_empty() || self.allow.iter().any(matches))
            && self
                .additional
                .as_ref()
                .is_none_or(|filter| filter.entries.iter().any(matches) != filter.blacklist)
    }
}

pub(crate) fn read(file: &str) -> Value {
    fs::read_to_string(moddedmc_api::data_dir().join(file))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub(crate) fn strings(value: &Value, default: &[&str]) -> Vec<String> {
    value.as_array().map_or_else(
        || default.iter().map(|s| String::from(*s)).collect(),
        |list| {
            list.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        },
    )
}

pub(crate) fn feature_id(base: &str, dimension_index: usize) -> String {
    if dimension_index == 0 {
        base.to_owned()
    } else {
        format!("{base}/{dimension_index}")
    }
}

pub(crate) fn dimensions(value: &Value, default: &str) -> Vec<String> {
    let list = value.get("dimensions").unwrap_or(value).as_array();
    let mut ids = list.map_or_else(
        || vec![default.to_owned()],
        |entries| {
            entries
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        },
    );
    if value["isBlacklist"] == true {
        // Zeta inverts the list for a denylist. Registration runs before worlds load.
        return [
            "minecraft:overworld",
            "minecraft:the_nether",
            "minecraft:the_end",
        ]
        .into_iter()
        .filter(|id| !ids.iter().any(|dim| dim == id))
        .map(String::from)
        .collect();
    }
    ids.sort();
    ids.dedup();
    ids
}

pub(crate) fn decoration_random(src: Source, step: Step, preceding: i64) -> JavaRandom {
    let seed = src.world_seed as i64;
    let mut rng = JavaRandom::new(seed);
    let x = i64::from(src.chunk_x) * 16;
    let z = i64::from(src.chunk_z) * 16;
    let decoration = x
        .wrapping_mul(rng.next_long() | 1)
        .wrapping_add(z.wrapping_mul(rng.next_long() | 1))
        ^ seed;
    // Zeta starts the feature index at step * 10,000. WorldgenRandom adds
    // the same stage offset again in setFeatureSeed.
    JavaRandom::new(decoration.wrapping_add(20_000 * step as i64 + preceding))
}

pub(crate) fn chunk_seeds(world_seed: i64, salt: i64) -> impl Fn(i32, i32) -> i64 {
    let mut world_random = JavaRandom::new(world_seed);
    let x_seed = world_random.next_long();
    let z_seed = world_random.next_long();
    move |x, z| {
        x_seed
            .wrapping_mul(i64::from(x))
            .wrapping_add(z_seed.wrapping_mul(i64::from(z)))
            ^ world_seed
            ^ salt
    }
}

pub(crate) fn sources(source: Source) -> Vec<Pos> {
    if crate::woodland::handles(source.tag) {
        return crate::woodland::source(source).into_iter().collect();
    }
    if crate::trees::handles(source.tag) {
        return crate::trees::source(source).into_iter().collect();
    }
    if let Some(cluster) = crate::stone_clusters::lookup(source.tag) {
        return cluster.source(source).into_iter().collect();
    }
    if (source.tag == crate::spiral_spires::TAG && !crate::spiral_spires::candidate(source))
        || (crate::nether_spikes::handles(source.tag) && !crate::nether_spikes::candidate(source))
    {
        return Vec::new();
    }
    vec![Pos {
        x: source.chunk_x * 16 + 8,
        y: source.bottom_y,
        z: source.chunk_z * 16 + 8,
    }]
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    if crate::woodland::handles(placement.source.tag) {
        return crate::woodland::generate(region, placement);
    }
    if crate::trees::handles(placement.source.tag) {
        return crate::trees::generate(region, placement);
    }
    if let Some(cluster) = crate::stone_clusters::lookup(placement.source.tag) {
        return cluster.generate(region, placement);
    }
    if crate::nether_spikes::handles(placement.source.tag) {
        return crate::nether_spikes::generate(region, placement);
    }
    if crate::monster_box::handles(placement.source.tag) {
        return crate::monster_box::generate(region, placement);
    }
    if placement.source.tag == crate::spiral_spires::TAG {
        return crate::spiral_spires::generate(region, placement);
    }
    crate::chorus_generation::generate(region, placement);
}

#[derive(Clone)]
pub(crate) struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5deece66d;
    const MASK: u64 = (1 << 48) - 1;

    pub(crate) fn new(seed: i64) -> Self {
        Self((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    // LegacyRandomSource applies this xor at construction. Undo it to let
    // the host continue the same draw sequence inside a vegetation provider.
    pub(crate) fn resume_seed(&self) -> u64 {
        self.0 ^ Self::MULTIPLIER
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31) as i32;
            let value = bits % bound;
            if (bits - value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }

    pub(crate) fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32) as i32) << 32;
        high.wrapping_add(i64::from(self.next(32) as i32))
    }

    pub(crate) fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1u32 << 24) as f32
    }

    pub(crate) fn next_f64(&mut self) -> f64 {
        let high = i64::from(self.next(26));
        let low = i64::from(self.next(27));
        ((high << 27).wrapping_add(low)) as f64 * (1.0 / (1_u64 << 53) as f64)
    }

    pub(crate) fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub(crate) fn next_double(&mut self) -> f64 {
        let bits = (u64::from(self.next(26)) << 27) | u64::from(self.next(27));
        bits as f64 / (1u64 << 53) as f64
    }
}
