//! Saint's Dragons variant definitions and weighted spawn selection.
use moddedmc_api::{abi::Pos, content::World};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const DEFAULT: &str = "saintsdragons:default";
pub(crate) type Registry = BTreeMap<String, Vec<Variant>>;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Variant {
    #[serde(default)]
    pub(crate) id: String,
    name: String,
    weight: i32,
    #[serde(default = "default_breedable")]
    breedable: bool,
    #[serde(default)]
    breeding_chance: f64,
    #[serde(default)]
    structure_spawn: Option<StructureSpawn>,
    #[serde(default)]
    allowed_biomes: Biomes,
    #[serde(default)]
    banned_biomes: Biomes,
    #[serde(default)]
    altitude: Altitude,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StructureSpawn {
    structure: String,
    chance: f64,
}

fn default_breedable() -> bool {
    true
}

// Only a successful native structure roll can grant a fresh Ivory appearance.
pub(crate) fn protected(species: &str, id: &str) -> bool {
    species == "ignivorus" && id == "saintsdragons:ivory"
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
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

    // Three-valued OR: a confirmed match wins, but unknown is not a confirmed exclusion.
    fn matches(&self, matches: &impl Fn(&str) -> Option<bool>) -> Option<bool> {
        let mut result = Some(false);
        for answer in self
            .biome
            .iter()
            .map(|id| matches(id))
            .chain(self.tag.iter().map(|id| matches(&format!("#{id}"))))
        {
            match answer {
                Some(true) => return Some(true),
                None => result = None,
                Some(false) => {}
            }
        }
        result
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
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
        "hakuguma",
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
            .map(|entry| {
                parse_variant("saintsdragons", entry, &[]).expect("bundled dragon variant")
            })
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

fn parse_variant(
    namespace: &str,
    mut value: serde_json::Value,
    previous: &[Variant],
) -> Option<Variant> {
    let id = match value.get("id") {
        Some(id) => resource_id("minecraft", id.as_str()?)?,
        None => resource_id(namespace, value.get("name")?.as_str()?)?,
    };
    // DragonVariantReloadListener preserves omitted fields on an existing ID.
    if let Some(old) = previous.iter().find(|entry| entry.id == id) {
        let mut merged = serde_json::to_value(old).ok()?;
        merged.as_object_mut()?.append(value.as_object_mut()?);
        value = merged;
    }
    let mut variant: Variant = serde_json::from_value(value).ok()?;
    if variant.name.trim().is_empty()
        || variant.weight < 0
        || !(0.0..=1.0).contains(&variant.breeding_chance)
    {
        return None;
    }
    if let Some(spawn) = &mut variant.structure_spawn {
        spawn.structure = resource_id("minecraft", &spawn.structure)?;
        if !(0.0..=1.0).contains(&spawn.chance) {
            return None;
        }
    }
    variant.id = id;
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
        let previous = registry.get(&dragon).map_or(&[][..], Vec::as_slice);
        let variant = parse_variant(namespace, value, previous)?;
        let entries = registry.entry(dragon.clone()).or_insert_with(|| {
            vec![Variant {
                id: DEFAULT.to_owned(),
                name: "default".to_owned(),
                weight: 100,
                breedable: true,
                breeding_chance: 0.0,
                structure_spawn: None,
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
            |biome| world.in_seeded_biome_or_raw(pos, biome),
            crate::ai::random,
        )
        .to_owned()
    })
}

// SaintsDragonVariantRegistry.chooseSpawnVariant spends one cumulative roll
// on matching structure entries before falling back to ordinary biome weights.
fn structure_variant(
    entries: &[Variant],
    mut roll: f64,
    matches: impl Fn(&str) -> bool,
) -> Option<&str> {
    for entry in entries {
        if let Some(spawn) = &entry.structure_spawn
            && spawn.chance > 0.0
            && matches(&spawn.structure)
        {
            roll -= spawn.chance;
            if roll < 0.0 {
                return Some(&entry.id);
            }
        }
    }
    None
}

pub(crate) fn roost_variant(species: &str, world: World<'_>, pos: Pos) -> Option<String> {
    with_registry(|registry| {
        let entries = registry.get(&format!("saintsdragons:{species}"))?;
        let roll = crate::ai::random(1 << 53) as f64 / (1_u64 << 53) as f64;
        structure_variant(entries, roll, |name| {
            world.has_named_structure_piece_at(pos, name) == Some(true)
        })
        .map(str::to_owned)
    })
}

fn breedable_in(registry: &Registry, species: &str, id: &str) -> bool {
    registry
        .get(&format!("saintsdragons:{species}"))
        .and_then(|entries| entries.iter().find(|entry| entry.id == id))
        .is_none_or(|entry| entry.breedable)
}

pub(crate) fn breedable(species: &str, id: &str) -> bool {
    with_registry(|registry| breedable_in(registry, species, id))
}

fn choose_breeding<'a>(
    registry: &'a Registry,
    species: &str,
    roll: impl FnOnce() -> f64,
) -> Option<&'a str> {
    let entries = registry.get(&format!("saintsdragons:{species}"))?;
    let mut candidates = entries
        .iter()
        .filter(|v| v.breeding_chance > 0.0)
        .peekable();
    candidates.peek()?;
    let mut ticket = roll();
    for variant in candidates {
        ticket -= variant.breeding_chance;
        if ticket < 0.0 {
            return Some(if protected(species, &variant.id) {
                DEFAULT
            } else {
                &variant.id
            });
        }
    }
    None
}

pub(crate) fn breeding_variant(species: &str) -> Option<String> {
    with_registry(|registry| {
        choose_breeding(registry, species, || {
            const RANGE: u64 = 1 << 53;
            crate::ai::random(RANGE) as f64 / RANGE as f64
        })
        .map(str::to_owned)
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
        .filter(|variant| !protected(species, &variant.id))
        .map(|variant| variant.id.clone())
}

fn next_variant_in<'a>(registry: &'a Registry, species: &str, current: &str) -> Option<&'a str> {
    let entries = registry.get(&format!("saintsdragons:{species}"))?;
    let cycle: Vec<_> = entries
        .iter()
        .filter(|variant| variant.id == DEFAULT)
        .chain(entries.iter().filter(|variant| variant.id != DEFAULT))
        .filter(|variant| !protected(species, &variant.id))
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
    matches: impl Fn(&str) -> Option<bool>,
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
                && v.banned_biomes.matches(&matches) == Some(false)
                && (v.allowed_biomes.empty() || v.allowed_biomes.matches(&matches) == Some(true))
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
    fn roost_roll_only_spends_chance_on_matching_pieces() {
        let entries = &DEFAULTS["saintsdragons:ignivorus"];
        let roost = |name: &str| name == "saintsdragons:ignivorus_roost";
        assert_eq!(structure_variant(entries, 0.0, |_| false), None);
        assert_eq!(
            structure_variant(entries, 0.009, roost),
            Some("saintsdragons:zero")
        );
        assert_eq!(
            structure_variant(entries, 0.01, roost),
            Some("saintsdragons:ivory")
        );
        assert_eq!(structure_variant(entries, 0.016, roost), None);
    }

    #[test]
    fn ignivorus_breeding_boundary_and_parent_eligibility() {
        let registry = &*DEFAULTS;
        let species = "ignivorus";
        let zero = "saintsdragons:zero";
        let ivory = "saintsdragons:ivory";
        for roll in [0.0, 0.009999999999] {
            assert_eq!(choose_breeding(registry, species, || roll), Some(zero));
        }
        for roll in [0.01, 0.5, 0.999999999999] {
            assert_eq!(choose_breeding(registry, species, || roll), None);
        }
        assert!(breedable_in(registry, species, zero));
        assert!(!breedable_in(registry, species, ivory));
        assert_eq!(command_variant_in(registry, species, "ivory"), None);
        assert_eq!(command_variant_in(registry, species, ivory), None);
        assert_eq!(next_variant_in(registry, species, zero), Some(DEFAULT));
        assert_eq!(
            next_variant_in(registry, species, "saintsdragons:crimson"),
            Some(zero)
        );
        for ticket in 0..100 {
            let expected = if ticket < 95 {
                DEFAULT
            } else {
                "saintsdragons:crimson"
            };
            assert_eq!(
                choose(
                    registry,
                    species,
                    64,
                    |_| Some(false),
                    |total| {
                        assert_eq!(total, 100);
                        ticket
                    }
                ),
                expected
            );
        }
        assert_eq!(choose_breeding(registry, "stegonaut", || panic!()), None);
    }

    #[test]
    fn breeding_overlays_preserve_defaults_and_use_one_cumulative_roll() {
        let mut registry = DEFAULTS.clone();
        let file = "qa:dragon_variants/ignivorus.json";
        let input = br#"{"variants":[
          {"id":"saintsdragons:zero","weight":0},
          {"id":"saintsdragons:ivory","name":"renamed"},
          {"name":"extra","weight":0,"breeding_chance":0.25,"breedable":false}
        ]}"#;
        assert_eq!(overlay(&mut registry, file, input), Some(()));
        assert_eq!(
            choose_breeding(&registry, "ignivorus", || 0.0),
            Some("saintsdragons:zero")
        );
        assert_eq!(
            choose_breeding(&registry, "ignivorus", || 0.125),
            Some("qa:extra")
        );
        assert_eq!(choose_breeding(&registry, "ignivorus", || 0.5), None);
        assert!(!breedable_in(&registry, "ignivorus", "qa:extra"));
        assert!(!breedable_in(&registry, "ignivorus", "saintsdragons:ivory"));
        assert_eq!(command_variant_in(&registry, "ignivorus", "renamed"), None);
        let invalid = br#"{"variants":[{"id":"saintsdragons:zero","breeding_chance":1.1}]}"#;
        assert_eq!(overlay(&mut registry, file, invalid), None);
        let protected = br#"{"variants":[{"id":"saintsdragons:ivory","breeding_chance":1}]}"#;
        assert_eq!(overlay(&mut registry, file, protected), Some(()));
        assert_eq!(
            choose_breeding(&registry, "ignivorus", || 0.5),
            Some(DEFAULT)
        );
    }

    #[test]
    fn datapack_weights_respect_biome_tags_altitude_and_bans() {
        let mut registry = DEFAULTS.clone();
        // A file in another namespace can still extend the built-in species.
        let input = br#"{"variants":[
          {"id":"saintsdragons:default","name":"default","weight":0},
          {"id":"saintsdragons:albino","name":"albino","weight":5},
          {"name":"snow","weight":3,"altitude":{"min":100,"max":110},
            "allowed_biomes":{"biome":["snowy_plains"],"tag":["mapmaker:highlands"]},
            "banned_biomes":{"biome":["ice_spikes"]}}
        ]}"#;
        assert_eq!(
            overlay(
                &mut registry,
                "mapmaker:dragon_variants/cindervane.json",
                input
            ),
            Some(())
        );
        for (y, matched) in [
            (100, "minecraft:snowy_plains"),
            (110, "#mapmaker:highlands"),
        ] {
            let allowed = |name: &str| Some(name == matched);
            assert_eq!(
                choose(&registry, "cindervane", y, allowed, |total| {
                    assert_eq!(total, 8);
                    4
                }),
                "saintsdragons:albino"
            );
            assert_eq!(
                choose(&registry, "cindervane", y, allowed, |_| 5),
                "mapmaker:snow"
            );
        }
        for (y, biome, tag) in [
            (99, "minecraft:snowy_plains", false),
            (111, "minecraft:snowy_plains", false),
            (105, "minecraft:plains", false),
            (105, "minecraft:ice_spikes", true),
        ] {
            assert_eq!(
                choose(
                    &registry,
                    "cindervane",
                    y,
                    |key| Some(key == biome || (tag && key == "#mapmaker:highlands")),
                    |total| {
                        assert_eq!(total, 5);
                        4
                    },
                ),
                "saintsdragons:albino"
            );
        }
        assert_eq!(
            command_variant_in(&registry, "cindervane", "piebald").as_deref(),
            Some("saintsdragons:piebald")
        );
    }

    #[test]
    fn unavailable_sample_cannot_clear_a_biome_ban_or_satisfy_a_required_biome() {
        let input = br#"{"dragon":"saintsdragons:test","variants":[
          {"id":"saintsdragons:default","name":"default","weight":0},
          {"name":"banned","weight":1,"banned_biomes":{"biome":["lush_caves"],"tag":["probe:wet"]}},
          {"name":"allowed","weight":1,"allowed_biomes":{"biome":["lush_caves"],"tag":["probe:wet"]}},
          {"name":"unrestricted","weight":1}
        ]}"#;
        let mut registry = Registry::new();
        assert_eq!(
            overlay(&mut registry, "probe:dragon_variants/test.json", input),
            Some(())
        );
        for (biome, tag, first, total) in [
            (None, None, "probe:unrestricted", 1),
            (Some(false), None, "probe:unrestricted", 1),
            (None, Some(false), "probe:unrestricted", 1),
            (Some(true), None, "probe:allowed", 2),
            (None, Some(true), "probe:allowed", 2),
            (Some(false), Some(false), "probe:banned", 2),
        ] {
            let matches = |name: &str| if name == "#probe:wet" { tag } else { biome };
            assert_eq!(
                choose(&registry, "test", 80, matches, |n| {
                    assert_eq!(n, total);
                    0
                }),
                first
            );
            assert_eq!(
                choose(&registry, "test", 80, matches, |n| n - 1),
                "probe:unrestricted"
            );
        }
    }

    #[test]
    fn reload_retains_valid_prefix_then_replaces_removed_datapack_variants() {
        let mut cache = None;
        refresh(&mut cache, 7, || {
            let mut registry = DEFAULTS.clone();
            // Java's catch wraps the whole per-file loop, not each entry.
            let input = br#"{"dragon":"saintsdragons:raevyx","variants":[
              {"name":"cloud","weight":0},
              {"name":"broken","weight":-1},
              {"name":"unreached","weight":10}
            ]}"#;
            assert_eq!(
                overlay(&mut registry, "mapmaker:dragon_variants/test.json", input),
                None
            );
            Some(registry)
        });
        let command = |cache: &Option<(u64, Registry)>, name: &str| {
            command_variant_in(&cache.as_ref().unwrap().1, "raevyx", name)
        };
        assert_eq!(command(&cache, "cloud").as_deref(), Some("mapmaker:cloud"));
        assert_eq!(command(&cache, "unreached"), None);
        refresh(&mut cache, 7, || panic!("same generation must not reload"));
        refresh(&mut cache, 8, || None);
        assert_eq!(command(&cache, "cloud").as_deref(), Some("mapmaker:cloud"));
        refresh(&mut cache, 8, || Some(DEFAULTS.clone()));
        assert_eq!(command(&cache, "cloud"), None);
        assert_eq!(
            command(&cache, "night_gold").as_deref(),
            Some("saintsdragons:night_gold")
        );
    }
}

#[cfg(test)]
mod hakuguma_tests {
    use super::*;
    #[test]
    fn release_weights_and_custom_id() {
        let id = "saintsdragons:hakuguma_kintsugi";
        for i in 0..100 {
            let chosen = choose(
                &DEFAULTS,
                "hakuguma",
                64,
                |_| None,
                |total| {
                    assert_eq!(total, 100);
                    i
                },
            );
            assert_eq!(chosen, if i < 95 { DEFAULT } else { id });
        }
        assert_eq!(
            command_variant_in(&DEFAULTS, "hakuguma", "kintsugi").as_deref(),
            Some(id)
        );
        assert_eq!(next_variant_in(&DEFAULTS, "hakuguma", DEFAULT), Some(id));
        assert_eq!(next_variant_in(&DEFAULTS, "hakuguma", id), Some(DEFAULT));
    }
}
