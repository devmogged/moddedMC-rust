//! Saint's Dragons variant definitions and weighted spawn selection.
use moddedmc_api::{abi::Pos, content::World};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const DEFAULT: &str = "saintsdragons:default";
pub(crate) type Registry = BTreeMap<String, Vec<Variant>>;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Variant {
    #[serde(default)]
    pub(crate) id: String,
    name: String,
    weight: i32,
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
    #[serde(default)]
    dragon: Option<String>,
    variants: Vec<serde_json::Value>,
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
        let entries = file
            .variants
            .into_iter()
            .map(|entry| parse_variant("saintsdragons", entry).expect("bundled dragon variant"))
            .collect();
        (id.to_owned(), entries)
    })
    .collect()
});

// Resource locations without a namespace use the caller's default, just as in Java.
fn resource_id(namespace: &str, value: &str) -> Option<String> {
    let (namespace, path) = value.split_once(':').unwrap_or((namespace, value));
    if namespace.is_empty()
        || path.is_empty()
        || !namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || !path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

fn parse_variant(namespace: &str, value: serde_json::Value) -> Option<Variant> {
    let explicit = value.get("id").is_some();
    let mut variant: Variant = serde_json::from_value(value).ok()?;
    if variant.name.trim().is_empty() || variant.weight < 0 {
        return None;
    }
    variant.id = if explicit {
        resource_id("minecraft", &variant.id)?
    } else {
        resource_id(namespace, &variant.name)?
    };
    for restriction in [&mut variant.allowed_biomes, &mut variant.banned_biomes] {
        for id in restriction.biome.iter_mut().chain(&mut restriction.tag) {
            *id = resource_id("minecraft", id)?;
        }
    }
    Some(variant)
}

// Vanilla supplies only the highest priority file for each resource ID. Java then
// overlays its entries by variant ID on the code defaults, preserving their order.
fn overlay(registry: &mut Registry, id: &str, bytes: &[u8]) -> Option<()> {
    let (namespace, path) = id.split_once(':')?;
    let path = path
        .strip_prefix("dragon_variants/")?
        .strip_suffix(".json")?;
    let file: File = serde_json::from_slice(bytes).ok()?;
    let dragon = if let Some(dragon) = file.dragon {
        resource_id(namespace, &dragon)?
    } else {
        let own = resource_id(namespace, path)?;
        let legacy = resource_id("saintsdragons", path)?;
        if !DEFAULTS.contains_key(&own) && DEFAULTS.contains_key(&legacy) {
            legacy
        } else {
            own
        }
    };
    for value in file.variants {
        let variant = parse_variant(namespace, value)?;
        let entries = registry.entry(dragon.clone()).or_insert_with(|| {
            vec![Variant {
                id: DEFAULT.to_owned(),
                name: "default".to_owned(),
                weight: 100,
                allowed_biomes: Biomes::default(),
                banned_biomes: Biomes::default(),
                altitude: Altitude::default(),
            }]
        });
        if let Some(existing) = entries.iter_mut().find(|v| v.id == variant.id) {
            *existing = variant;
        } else {
            entries.push(variant);
        }
    }
    Some(())
}

static LOADED: Mutex<Option<(u64, Registry)>> = Mutex::new(None);

fn refresh(
    cache: &mut Option<(u64, Registry)>,
    generation: u64,
    read: impl FnOnce() -> Option<Registry>,
) {
    if generation != 0
        && cache.as_ref().is_none_or(|(old, _)| *old != generation)
        && let Some(registry) = read()
    {
        *cache = Some((generation, registry));
    }
}

fn with_registry<T>(use_registry: impl FnOnce(&Registry) -> T) -> T {
    let mut cache = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(resources) = crate::RESOURCES.get() {
        refresh(&mut cache, resources.generation(), || {
            let mut ids = resources.list("dragon_variants")?;
            ids.sort_unstable();
            let mut registry = DEFAULTS.clone();
            for id in ids.into_iter().filter(|id| id.ends_with(".json")) {
                if resources
                    .read(&id)
                    .and_then(|bytes| overlay(&mut registry, &id, &bytes))
                    .is_none()
                {
                    moddedmc_api::warn(&format!(
                        "Saint's Dragons: invalid dragon variant file {id}"
                    ));
                }
            }
            Some(registry)
        });
    }
    use_registry(cache.as_ref().map_or(&DEFAULTS, |(_, registry)| registry))
}

pub(crate) fn spawn(species: &str, world: World<'_>, pos: Pos) -> String {
    with_registry(|registry| {
        choose(
            registry,
            species,
            pos.y,
            |biome| world.in_biome(pos, biome) == Some(true),
            crate::ai::random,
        )
        .to_owned()
    })
}

pub(crate) fn next_variant(species: &str, current: &str) -> Option<String> {
    with_registry(|registry| next_variant_in(registry, species, current).map(str::to_owned))
}

pub(crate) fn command_variant(species: &str, name: &str) -> Option<String> {
    with_registry(|registry| command_variant_in(registry, species, name))
}

fn command_variant_in(registry: &Registry, species: &str, name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    registry
        .get(&format!("saintsdragons:{species}"))?
        .iter()
        .rev()
        .find(|variant| variant.name == name || variant.id == name)
        .map(|variant| variant.id.clone())
}

#[test]
fn command_variant_accepts_release_names_and_ids_only_for_the_species() {
    assert_eq!(
        command_variant_in(&DEFAULTS, "cindervane", "ALBINO").as_deref(),
        Some("saintsdragons:albino")
    );
    assert_eq!(
        command_variant_in(&DEFAULTS, "cindervane", "saintsdragons:albino").as_deref(),
        Some("saintsdragons:albino")
    );
    assert_eq!(command_variant_in(&DEFAULTS, "nulljaw", "albino"), None);
}

fn next_variant_in<'a>(registry: &'a Registry, species: &str, current: &str) -> Option<&'a str> {
    let entries = registry.get(&format!("saintsdragons:{species}"))?;
    let cycle: Vec<_> = entries
        .iter()
        .filter(|variant| variant.id == DEFAULT)
        .chain(entries.iter().filter(|variant| variant.id != DEFAULT))
        .collect();
    let next = cycle
        .iter()
        .position(|variant| variant.id == current)
        .map_or(0, |index| (index + 1) % cycle.len());
    cycle.get(next).map(|variant| variant.id.as_str())
}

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
    // Java accumulates into a signed int, including its overflow behavior.
    let total = allowed
        .iter()
        .fold(0_i32, |sum, v| sum.wrapping_add(v.weight));
    if total <= 0 {
        return DEFAULT;
    }
    let mut ticket = roll(total as u64);
    for variant in allowed {
        let weight = variant.weight as u64;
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
    fn creative_cycle_includes_zero_weight_datapack_variants() {
        let mut registry = DEFAULTS.clone();
        overlay(
            &mut registry,
            "custom:dragon_variants/extra.json",
            br#"{"dragon":"saintsdragons:cindervane","variants":[{"name":"glacier","weight":0}]}"#,
        )
        .unwrap();
        assert_eq!(
            next_variant_in(&registry, "cindervane", "saintsdragons:piebald"),
            Some("custom:glacier")
        );
        assert_eq!(
            next_variant_in(&registry, "cindervane", "custom:glacier"),
            Some(DEFAULT)
        );
        assert_eq!(
            next_variant_in(&registry, "cindervane", "missing:variant"),
            Some(DEFAULT)
        );
    }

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

    #[test]
    fn datapack_overrides_and_custom_ids_reload_with_biome_and_altitude_filters() {
        let mut cache = None;
        let pack = br#"{"dragon":"saintsdragons:cindervane","variants":[
            {"id":"saintsdragons:default","name":"default","weight":0},
            {"id":"saintsdragons:albino","name":"albino","weight":0},
            {"id":"saintsdragons:piebald","name":"piebald","weight":2},
            {"name":"glacier","weight":3,"allowed_biomes":{"tag":["minecraft:is_ocean"]},
             "banned_biomes":{"biome":["minecraft:warm_ocean"]},"altitude":{"min":50,"max":70}}
        ]}"#;
        refresh(&mut cache, 1, || {
            let mut registry = DEFAULTS.clone();
            overlay(&mut registry, "custom:dragon_variants/override.json", pack)?;
            Some(registry)
        });
        let roll = |registry: &Registry, y, warm, ticket| {
            choose(
                registry,
                "cindervane",
                y,
                |id| id == "#minecraft:is_ocean" || warm && id == "minecraft:warm_ocean",
                |_| ticket,
            )
            .to_owned()
        };
        let registry = &cache.as_ref().unwrap().1;
        assert_eq!(roll(registry, 50, false, 1), "saintsdragons:piebald");
        assert_eq!(roll(registry, 70, false, 2), "custom:glacier");
        assert_eq!(roll(registry, 71, false, 1), "saintsdragons:piebald");
        assert_eq!(roll(registry, 60, true, 1), "saintsdragons:piebald");
        refresh(&mut cache, 1, || panic!("unchanged generation reloaded"));
        refresh(&mut cache, 2, || Some(DEFAULTS.clone()));
        assert_eq!(roll(&cache.as_ref().unwrap().1, 60, false, 2), DEFAULT);
    }
}
