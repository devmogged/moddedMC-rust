//! Saint's Dragons variant definitions and weighted spawn selection.
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

const DEFAULT: &str = "saintsdragons:default";
pub(crate) type Registry = BTreeMap<String, Vec<Variant>>;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Variant {
    pub(crate) id: String,
    name: String,
    weight: u32,
    #[serde(default)]
    allowed_biomes: Biomes,
    #[serde(default)]
    banned_biomes: Biomes,
    #[serde(default)]
    altitude: Altitude,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Biomes {
    #[serde(default)]
    biome: Vec<String>,
    #[serde(default)]
    tag: Vec<String>,
}

impl Biomes {
    fn empty(&self) -> bool {
        self.biome.is_empty() && self.tag.is_empty()
    }

    fn matches(&self, matches: &impl Fn(&str) -> bool) -> bool {
        self.biome.iter().any(|id| matches(id))
            || self.tag.iter().any(|id| matches(&format!("#{id}")))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
struct Altitude {
    min: i32,
    max: i32,
}

impl Default for Altitude {
    fn default() -> Self {
        Self {
            min: i32::MIN,
            max: i32::MAX,
        }
    }
}

#[derive(Deserialize)]
struct File {
    variants: Vec<Variant>,
}

macro_rules! bundled {
    ($($species:literal),+ $(,)?) => {
        [$((concat!("saintsdragons:", $species), include_str!(concat!("../resources/data/saintsdragons/dragon_variants/", $species, ".json")))),+]
    };
}

pub(crate) static DEFAULTS: LazyLock<Registry> = LazyLock::new(|| {
    bundled!(
        "atroxiia",
        "cindervane",
        "ignivorus",
        "nulljaw",
        "raevyx",
        "stegonaut",
        "varasuchus",
        "volitans"
    )
    .into_iter()
    .map(|(id, source)| {
        let file: File = serde_json::from_str(source).expect("bundled dragon variants");
        assert!(file.variants.iter().all(|v| !v.name.trim().is_empty()));
        (id.to_owned(), file.variants)
    })
    .collect()
});

pub(crate) fn choose<'a>(
    registry: &'a Registry,
    species: &str,
    y: i32,
    matches: impl Fn(&str) -> bool,
    roll: impl FnOnce(u64) -> u64,
) -> &'a str {
    let Some(entries) = registry.get(&format!("saintsdragons:{species}")) else {
        return DEFAULT;
    };
    let allowed: Vec<_> = entries
        .iter()
        .filter(|v| {
            v.weight > 0
                && (v.altitude.min..=v.altitude.max).contains(&y)
                && !v.banned_biomes.matches(&matches)
                && (v.allowed_biomes.empty() || v.allowed_biomes.matches(&matches))
        })
        .collect();
    let total: u64 = allowed.iter().map(|v| u64::from(v.weight)).sum();
    if total == 0 {
        return DEFAULT;
    }
    let mut ticket = roll(total);
    for variant in allowed {
        let weight = u64::from(variant.weight);
        if ticket < weight {
            return &variant.id;
        }
        ticket -= weight;
    }
    DEFAULT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_spawn_matches_java_intervals_and_zero_weights() {
        for (species, threshold, rare) in [
            ("cindervane", 85, "albino"),
            ("ignivorus", 95, "crimson"),
            ("raevyx", 90, "night_gold"),
            ("volitans", 85, "bloodshot"),
        ] {
            for ticket in 0..100 {
                let expected = if ticket < threshold {
                    DEFAULT.to_owned()
                } else {
                    format!("saintsdragons:{rare}")
                };
                assert_eq!(
                    choose(
                        &DEFAULTS,
                        species,
                        64,
                        |_| false,
                        |bound| {
                            assert_eq!(bound, 100);
                            ticket
                        }
                    ),
                    expected
                );
            }
        }
        assert_eq!(
            choose(&DEFAULTS, "varasuchus", 64, |_| false, |n| n - 1),
            DEFAULT
        );
    }
}
