//! DragonAttributeConfigLoader: datapack values followed by server-local JSON overrides.
use moddedmc_api::entities::Entity;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

const SPECIES: &[&str] = &[
    "cindervane",
    "raevyx",
    "varasuchus",
    "ignivorus",
    "stegonaut",
    "volitans",
    "nulljaw",
    "atroxiia",
    "draconian_swarm",
];
pub(super) type Profiles = BTreeMap<&'static str, Value>;

struct ProfileCache {
    overrides: Profiles,
    resolved: Option<(u64, Profiles)>,
}

static PROFILES: Mutex<ProfileCache> = Mutex::new(ProfileCache {
    overrides: BTreeMap::new(),
    resolved: None,
});

pub(super) fn replace_overrides(overrides: Profiles) {
    *PROFILES.lock().unwrap_or_else(PoisonError::into_inner) = ProfileCache {
        overrides,
        resolved: None,
    };
}

pub(super) fn read_overrides(
    mut read: impl FnMut(&str) -> Result<Option<Value>, ()>,
) -> Result<Profiles, ()> {
    let mut overrides = BTreeMap::new();
    for &species in SPECIES {
        if let Some(value) = read(species)? {
            overrides.insert(species, value);
        }
    }
    Ok(overrides)
}

pub(super) fn read_override(species: &str) -> Result<Option<Value>, ()> {
    let path = moddedmc_api::data_dir()
        .join("server")
        .join("dragon_attributes")
        .join(format!("{species}.json"));
    match std::fs::read(&path) {
        Ok(bytes) => parse(&bytes)
            .and_then(migrate_local_booleans)
            .filter(|profile| profile.get("extra").is_none_or(Value::is_object))
            .map(Some)
            .ok_or_else(|| {
                moddedmc_api::warn(&format!("Saint's Dragons: invalid {}", path.display()));
            }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => {
            moddedmc_api::warn(&format!(
                "Saint's Dragons: cannot read {}: {err}",
                path.display()
            ));
            Err(())
        }
    }
}

fn merge(base: &mut Value, overlay: Value) {
    if let (Some(base), Value::Object(overlay)) = (base.as_object_mut(), &overlay) {
        for (key, value) in overlay {
            merge(
                base.entry(key.clone()).or_insert(Value::Null),
                value.clone(),
            );
        }
    } else {
        *base = overlay;
    }
}

fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .filter(Value::is_object)
}

// Fabric migrates old server-local options into "extra" before loading the file.
// Apply the same migration in memory so an old option can override a datapack default.
fn migrate_local_booleans(mut profile: Value) -> Option<Value> {
    let fields = profile.as_object_mut()?;
    if let Some(legacy) = fields.remove("extra_booleans") {
        let extra = fields
            .entry("extra".to_owned())
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()?;
        for (key, value) in legacy.as_object()? {
            extra.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    Some(profile)
}

// DragonAttributeConfig.merge keeps numeric and boolean extras in independent maps.
fn merge_profile(base: &mut Value, mut overlay: Value) -> Option<()> {
    let overlay_fields = overlay.as_object_mut()?;
    let mut booleans = base
        .get("extra_booleans")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(extra) = overlay_fields.get_mut("extra") {
        let extra = extra.as_object_mut()?;
        extra.retain(|key, value| {
            if value.is_boolean() {
                booleans.insert(key.clone(), value.clone());
            }
            value.is_number()
        });
    }
    if let Some(legacy) = overlay_fields.remove("extra_booleans") {
        for (key, value) in legacy.as_object()? {
            let enabled = match value {
                Value::Bool(enabled) => *enabled,
                Value::String(enabled) => enabled.eq_ignore_ascii_case("true"),
                Value::Number(_) => false,
                _ => return None,
            };
            booleans.entry(key.clone()).or_insert(Value::Bool(enabled));
        }
    }
    merge(base, overlay);
    base["extra_booleans"] = Value::Object(booleans);
    Some(())
}

fn with_profile<T>(species: &str, f: impl FnOnce(Option<&Value>) -> T) -> T {
    let name = species.strip_prefix("saintsdragons:").unwrap_or(species);
    let Some(resources) = crate::RESOURCES.get() else {
        return f(None);
    };
    let generation = resources.generation();
    let mut cache = PROFILES.lock().unwrap_or_else(PoisonError::into_inner);
    if cache
        .resolved
        .as_ref()
        .is_none_or(|(old, _)| *old != generation)
    {
        let profiles = SPECIES
            .iter()
            .map(|&species| {
                let mut root = serde_json::json!({});
                if let Some(datapack) = resources
                    .read(&format!("saintsdragons:dragon_attributes/{species}.json"))
                    .and_then(|bytes| parse(&bytes))
                {
                    let _ = merge_profile(&mut root, datapack);
                }
                if let Some(local) = cache.overrides.get(species) {
                    let _ = merge_profile(&mut root, local.clone());
                }
                (species, root)
            })
            .collect();
        cache.resolved = Some((generation, profiles));
    }
    f(cache
        .resolved
        .as_ref()
        .and_then(|(_, profiles)| profiles.get(name)))
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|v| v.is_finite())
}

pub fn number(species: &str, key: &str, fallback: f64) -> f64 {
    with_profile(species, |root| {
        finite(root.and_then(|r| r.get(key))).unwrap_or(fallback)
    })
}

pub fn extra(species: &str, key: &str, fallback: f64) -> f64 {
    with_profile(species, |root| {
        finite(root.and_then(|r| r.get("extra")?.get(key))).unwrap_or(fallback)
    })
}

pub fn food_chance(species: &str, food: &str, fallback: f64) -> f64 {
    extra(species, &format!("taming_chance_{food}"), fallback).clamp(0.0, 100.0)
}

pub fn cindervane_food_chance(item: &str) -> f64 {
    with_profile("cindervane", |root| cindervane_food_chance_from(root, item))
}

// CindervaneInteractionHandler.java:312-330, shared by adult and baby taming.
fn cindervane_food_chance_from(root: Option<&Value>, item: &str) -> f64 {
    let chance = |key: &str| finite(root.and_then(|r| r.get("extra")?.get(key)));
    let base = chance("taming_chance_base").unwrap_or(4.0);
    let hearty = chance("taming_chance_hearty").unwrap_or(2.0);
    match item {
        crate::taming::HEARTY_MEAL => hearty,
        "minecraft:chicken" => chance("taming_chance_chicken").unwrap_or(if base > hearty {
            (base + hearty) * 0.5
        } else {
            base
        }),
        _ => base,
    }
    .clamp(0.0, 100.0)
}

pub fn wild_flight_multiplier(species: &str, mob: moddedmc_api::entities::Entity<'_>) -> f64 {
    if crate::taming::is_tamed(mob) {
        1.0
    } else {
        extra(species, "wild_flying_speed_multiplier", 1.0).max(0.0)
    }
}

pub fn extra_bool(species: &str, key: &str, fallback: bool) -> bool {
    with_profile(species, |root| {
        root.and_then(|r| r.get("extra_booleans")?.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(fallback)
    })
}

pub fn legacy_taming(species: &str) -> bool {
    extra_bool(species, "legacy_taming", false)
}

pub fn aggressive_wild(species: &str) -> bool {
    let species = species.trim_start_matches("saintsdragons:");
    matches!(
        species,
        "cindervane"
            | "raevyx"
            | "varasuchus"
            | "ignivorus"
            | "stegonaut"
            | "volitans"
            | "atroxiia"
    ) && extra_bool(
        species,
        "aggressive_wild",
        matches!(species, "volitans" | "varasuchus"),
    )
}

pub fn ability_number(species: &str, ability: &str, key: &str, fallback: f64) -> f64 {
    with_profile(species, |root| {
        finite(root.and_then(|r| r.get("abilities")?.get(ability)?.get(key)))
            .filter(|v| *v >= 0.0)
            .unwrap_or(fallback)
    })
}

pub fn damage(species: &str, ability: &str, fallback: f32) -> f32 {
    with_profile(species, |root| damage_from(root, ability, fallback))
}

fn damage_from(root: Option<&Value>, ability: &str, fallback: f32) -> f32 {
    finite(root.and_then(|r| r.get("abilities")?.get(ability)?.get("damage")))
        .filter(|v| *v >= 0.0 && *v <= f64::from(f32::MAX))
        .map_or(fallback, |v| v as f32)
}

#[derive(Clone, Copy)]
pub(crate) struct VolitansBreathStats {
    pub damage: f32,
    pub poison_ticks: i32,
    pub poison_amplifier: i32,
}

pub(crate) fn volitans_breath_stats(poison: bool) -> VolitansBreathStats {
    with_profile("volitans", |root| volitans_breath_stats_from(root, poison))
}

fn volitans_breath_stats_from(root: Option<&Value>, poison: bool) -> VolitansBreathStats {
    let extra = |key: &str, fallback: f64| {
        finite(root.and_then(|r| r.get("extra")?.get(key))).unwrap_or(fallback)
    };
    VolitansBreathStats {
        damage: if poison {
            damage_from(root, "poison_breath", 1.4)
        } else {
            damage_from(root, "water_breath", 1.8)
        },
        poison_ticks: extra("poison_breath_poison_duration_ticks", 80.0)
            .round()
            .max(0.0) as i32,
        poison_amplifier: extra("poison_breath_poison_level", 1.0)
            .floor()
            .clamp(0.0, 4.0) as i32
            - 1,
    }
}

pub fn enabled(species: &str, ability: &str) -> bool {
    with_profile(species, |root| {
        root.and_then(|r| r.get("abilities")?.get(ability)?.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    })
}

pub fn attribute(species: &str, name: &str, fallback: f64) -> f64 {
    if matches!(species, "latcher" | "winged" | "whettled") {
        let value = match name {
            "minecraft:max_health" | "minecraft:armor" => {
                let key = name.strip_prefix("minecraft:").unwrap_or(name);
                let fallback = if species == "latcher" {
                    number("draconian_swarm", key, fallback)
                } else {
                    fallback
                };
                extra("draconian_swarm", &format!("{species}_{key}"), fallback)
            }
            "minecraft:attack_damage" => {
                let key = match species {
                    "latcher" => "latcher_bite",
                    "winged" => "winged_attack",
                    _ => "whettled_clawattack",
                };
                f64::from(damage("draconian_swarm", key, fallback as f32))
            }
            _ => fallback,
        };
        return if value >= 0.0 && (name != "minecraft:max_health" || value > 0.0) {
            value
        } else {
            fallback
        };
    }
    let key = match name {
        "minecraft:max_health" => "max_health",
        "minecraft:armor" => "armor",
        "minecraft:flying_speed" => "flying_speed",
        _ => return fallback,
    };
    let value = number(species, key, fallback);
    if value >= 0.0 && (key != "max_health" || value > 0.0) {
        value
    } else {
        fallback
    }
}

pub fn attributes(species: &str, attributes: &mut [(&str, f64)]) {
    for (name, value) in attributes {
        *value = attribute(species, name, *value);
    }
}

// Apply newly loaded profiles to adults once, without resetting the ordinary combat modifiers.
static APPLIED: Mutex<BTreeMap<[u8; 16], Vec<f64>>> = Mutex::new(BTreeMap::new());
const APPLIED_KEY: &str = "saintsdragons:configured_attributes";

#[derive(serde::Serialize, serde::Deserialize)]
struct AppliedProfile {
    values: Vec<f64>,
    #[serde(default)]
    unmodified_flight_base: bool,
}

fn configured_health(hp: f32, old_max: f32, new_max: f32, fill: bool) -> f32 {
    if fill && hp >= old_max {
        new_max
    } else {
        hp.min(new_max)
    }
}

pub fn apply(mob: Entity<'_>, species: &str, defaults: &[(&str, f64)]) {
    let swarm = matches!(species, "latcher" | "winged" | "whettled");
    if crate::eggs::is_juvenile(mob) || (!SPECIES.contains(&species) && !swarm) {
        return;
    }
    let Some(health) = crate::MOB_HEALTH.get() else {
        return;
    };
    let Some(uuid) = crate::MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    let selected: Vec<_> = defaults
        .iter()
        .filter(|(key, _)| {
            matches!(
                *key,
                "minecraft:max_health" | "minecraft:armor" | "minecraft:flying_speed"
            ) || (swarm && *key == "minecraft:attack_damage")
        })
        .map(|(key, fallback)| (*key, attribute(species, key, *fallback), *fallback))
        .collect();
    let values: Vec<_> = selected.iter().map(|(_, value, _)| *value).collect();
    let mut applied = APPLIED.lock().unwrap_or_else(PoisonError::into_inner);
    let saved = if applied.contains_key(&uuid) {
        None
    } else {
        mob.data(APPLIED_KEY)
            .and_then(|bytes| fastnbt::from_bytes::<AppliedProfile>(&bytes).ok())
    };
    // Older profiles could bake the happiness multiplier into Cindervane's
    // base speed as well as applying the separate total modifier.
    let repair_flight = species == "cindervane"
        && saved
            .as_ref()
            .is_some_and(|profile| !profile.unmodified_flight_base);
    let previous = applied
        .get(&uuid)
        .or(saved.as_ref().map(|profile| &profile.values));
    if previous == Some(&values) && !repair_flight {
        applied.entry(uuid).or_insert(values);
        return;
    }
    let old_health = crate::MOBS.get().and_then(|mobs| mobs.health(mob));
    for (index, (key, value, default)) in selected.into_iter().enumerate() {
        if !(repair_flight && key == "minecraft:flying_speed")
            && previous.map_or(value == default, |old| old.get(index) == Some(&value))
        {
            continue;
        }
        if !health.set_attribute(mob, key, value) {
            return;
        }
        if key == "minecraft:max_health"
            && let Some((hp, max)) = old_health
        {
            let effective_max = if species == "raevyx" {
                crate::MOBS
                    .get()
                    .and_then(|mobs| mobs.health(mob))
                    .map_or(value as f32, |(_, max)| max)
            } else {
                value as f32
            };
            health.set(
                mob,
                // A swarm fills health on initial spawn only. Reapplying a
                // profile to a loaded mob merely clamps to the new maximum.
                configured_health(
                    hp,
                    max,
                    effective_max,
                    species != "raevyx" && (!swarm || previous.is_none()),
                ),
            );
        }
    }
    if let Ok(bytes) = fastnbt::to_bytes(&AppliedProfile {
        values: values.clone(),
        unmodified_flight_base: true,
    }) && mob.set_data(APPLIED_KEY, &bytes)
    {
        applied.insert(uuid, values);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volitans_breath_uses_mode_specific_damage_and_poison_overrides() {
        let defaults = volitans_breath_stats_from(None, true);
        assert!((defaults.damage - 1.4).abs() < 1e-6);
        assert_eq!((defaults.poison_ticks, defaults.poison_amplifier), (80, 0));
        assert!((volitans_breath_stats_from(None, false).damage - 1.8).abs() < 1e-6);
        let profile = serde_json::json!({
            "abilities": {"poison_breath": {"damage": 0}, "water_breath": {"damage": 5.5}},
            "extra": {"poison_breath_poison_duration_ticks": 42.6, "poison_breath_poison_level": 3}
        });
        let poison = volitans_breath_stats_from(Some(&profile), true);
        assert!(poison.damage.abs() < 1e-6);
        assert_eq!((poison.poison_ticks, poison.poison_amplifier), (43, 2));
        assert!((volitans_breath_stats_from(Some(&profile), false).damage - 5.5).abs() < 1e-6);
        let disabled = serde_json::json!({"extra": {
            "poison_breath_poison_duration_ticks": -5, "poison_breath_poison_level": 0
        }});
        let disabled = volitans_breath_stats_from(Some(&disabled), true);
        assert_eq!((disabled.poison_ticks, disabled.poison_amplifier), (0, -1));
    }
    #[test]
    fn cindervane_chicken_chance_uses_profile_or_released_fallback() {
        // CindervaneInteractionHandler.java:312-330; dragon_attributes/cindervane.json:26-28.
        let packaged = parse(include_bytes!(
            "../resources/data/saintsdragons/dragon_attributes/cindervane.json"
        ));
        let chicken = "minecraft:chicken";
        assert_eq!(
            cindervane_food_chance_from(packaged.as_ref(), chicken),
            33.3333
        );
        assert_eq!(cindervane_food_chance_from(None, chicken), 3.0);
        assert_eq!(
            cindervane_food_chance_from(None, crate::taming::HEARTY_MEAL),
            2.0
        );
        for (base, hearty, expected) in [(60.0, 20.0, 40.0), (20.0, 60.0, 20.0), (30.0, 30.0, 30.0)]
        {
            let profile = serde_json::json!({"extra": {"taming_chance_base": base, "taming_chance_hearty": hearty}});
            assert_eq!(
                cindervane_food_chance_from(Some(&profile), chicken),
                expected
            );
        }
        let explicit = serde_json::json!({"extra": {"taming_chance_chicken": 0.0}});
        assert_eq!(cindervane_food_chance_from(Some(&explicit), chicken), 0.0);
    }

    #[test]
    fn swarm_attribute_reload_clamps_without_healing() {
        for (hp, old, new, initial, expected) in [
            (12.0, 12.0, 18.0, true, 18.0),
            (12.0, 12.0, 18.0, false, 12.0),
            (10.0, 12.0, 8.0, false, 8.0),
            (5.0, 12.0, 18.0, false, 5.0),
        ] {
            assert!((configured_health(hp, old, new, initial) - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn local_override_keeps_unrelated_datapack_ability_fields() {
        let mut base =
            serde_json::json!({"max_health":80,"abilities":{"bite":{"damage":12,"enabled":true}}});
        assert!(
            merge_profile(
                &mut base,
                serde_json::json!({"abilities":{"bite":{"damage":25}}}),
            )
            .is_some()
        );
        assert_eq!(base["max_health"], 80);
        assert_eq!(base["abilities"]["bite"]["damage"], 25);
        assert_eq!(base["abilities"]["bite"]["enabled"], true);
    }

    #[test]
    fn profile_merge_keeps_extra_types_and_legacy_precedence() {
        let mut base = serde_json::json!({});
        assert!(
            merge_profile(
                &mut base,
                serde_json::json!({
                    "extra": {"dive_loop_enabled": false, "chance": 0.5},
                    "extra_booleans": {"dive_loop_enabled": true, "legacy_taming": "TRUE"}
                }),
            )
            .is_some()
        );
        assert!(
            merge_profile(
                &mut base,
                serde_json::json!({
                    "extra": {"dive_loop_enabled": 3, "chance": true, "legacy_taming": false},
                    "extra_booleans": {"dive_loop_enabled": true, "legacy_taming": true}
                }),
            )
            .is_some()
        );
        assert_eq!(base["extra"]["chance"], 0.5);
        assert_eq!(base["extra_booleans"]["chance"], true);
        assert_eq!(base["extra"]["dive_loop_enabled"], 3);
        assert_eq!(base["extra_booleans"]["dive_loop_enabled"], false);
        assert_eq!(base["extra_booleans"]["legacy_taming"], false);
        assert!(
            merge_profile(
                &mut base,
                serde_json::json!({"extra": {"chance": 1}, "extra_booleans": {"bad": []}}),
            )
            .is_none()
        );
        assert_eq!(base["extra"]["chance"], 0.5);
    }

    #[test]
    fn legacy_local_booleans_override_datapack_defaults() {
        let mut base = serde_json::json!({"extra_booleans": {"dive_loop_enabled": true}});
        let local = migrate_local_booleans(serde_json::json!({
            "extra": {"legacy_taming": false},
            "extra_booleans": {"dive_loop_enabled": false, "legacy_taming": true}
        }));
        assert!(
            local
                .and_then(|local| merge_profile(&mut base, local))
                .is_some()
        );
        assert_eq!(base["extra_booleans"]["dive_loop_enabled"], false);
        assert_eq!(base["extra_booleans"]["legacy_taming"], false);
    }
}
