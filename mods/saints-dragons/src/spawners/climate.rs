//! 1.20.1 Biome.coldEnoughToSnow, including the fixed Y=80 boundary.
//! This is a temperature test even when the candidate is sheltered or the sky is clear.
use std::{collections::BTreeMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    worldgen_environment::{self, Environment},
    worldgen_lookup::{self, RegistryLookup},
    worldgen_sampling::{self, Sampling, Simplex},
};

static INPUTS: OnceLock<(Environment, RegistryLookup, Sampling)> = OnceLock::new();
static CLIMATE: OnceLock<Climate> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = INPUTS.set((
        worldgen_environment::require()?,
        worldgen_lookup::require_registry()?,
        worldgen_sampling::require()?,
    ));
    Ok(())
}

struct Climate {
    temperature: Simplex,
    frozen: Simplex,
    foliage: Simplex,
    groups: Vec<(String, f32, bool)>,
}

fn adjustment(y: i32, noise: impl FnOnce() -> f64) -> f32 {
    if y <= 80 {
        return 0.0;
    }
    ((noise() * 8.0) as f32 + y as f32 - 80.0) * 0.05 / 40.0
}

fn frozen_modifier(id: &str, definition: Option<&[u8]>) -> Option<bool> {
    let Some(bytes) = definition else {
        return Some(matches!(
            id,
            "minecraft:frozen_ocean" | "minecraft:deep_frozen_ocean"
        ));
    };
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    match value.as_object()?.get("temperature_modifier") {
        None => Some(false),
        Some(name) => match name.as_str()? {
            "none" => Some(false),
            "frozen" => Some(true),
            _ => None,
        },
    }
}

impl Climate {
    fn read() -> Option<Self> {
        let (env, registry, sampling) = *INPUTS.get()?;
        let files = *crate::RESOURCES.get()?;
        let overrides = files.list("worldgen/biome")?;
        // The worldgen registry freezes at world startup. Build one seeded
        // biome selector per distinct climate, including pack overrides.
        let mut groups = BTreeMap::<(u32, bool), Vec<String>>::new();
        for entry in registry.snapshot()?.biomes {
            let id = entry.id;
            let Some((ns, path)) = id.split_once(':') else {
                continue;
            };
            let Some(weather) = env.weather(&id) else {
                continue;
            };
            let resource = format!("{ns}:worldgen/biome/{path}.json");
            let definition = if overrides.contains(&resource) {
                let Some(data) = files.read(&resource) else {
                    continue;
                };
                Some(data)
            } else {
                None
            };
            if let Some(frozen) = frozen_modifier(&id, definition.as_deref()) {
                groups
                    .entry((weather.temperature.to_bits(), frozen))
                    .or_default()
                    .push(id);
            }
        }
        if groups.is_empty() {
            return None;
        }
        Some(Self {
            temperature: sampling.simplex(1234, 0..=0)?,
            frozen: sampling.simplex(3456, -2..=0)?,
            foliage: sampling.simplex(2345, 0..=0)?,
            groups: groups
                .into_iter()
                .map(|((bits, frozen), ids)| (ids.join("|"), f32::from_bits(bits), frozen))
                .collect(),
        })
    }

    fn temperate(&self, world: World<'_>, p: Pos) -> Option<bool> {
        let (x, z) = (f64::from(p.x), f64::from(p.z));
        for (biomes, temperature, frozen) in &self.groups {
            if !world.in_seeded_biome_or_raw(p, biomes)? {
                continue;
            }
            let mut base = *temperature;
            if *frozen {
                let patch = self.frozen.sample(x * 0.05, z * 0.05, false) * 7.0
                    + self.foliage.sample(x * 0.2, z * 0.2, false);
                if patch < 0.3 && self.foliage.sample(x * 0.09, z * 0.09, false) < 0.8 {
                    base = 0.2;
                }
            }
            let drop = adjustment(p.y, || {
                self.temperature.sample(
                    f64::from(p.x as f32 / 8.0),
                    f64::from(p.z as f32 / 8.0),
                    false,
                )
            });
            return Some(base - drop >= 0.15);
        }
        None
    }
}

pub(super) fn temperate(world: World<'_>, p: Pos) -> bool {
    // A missing registry during startup must not poison later passes.
    if CLIMATE.get().is_none()
        && let Some(c) = Climate::read()
    {
        let _ = CLIMATE.set(c);
    }
    CLIMATE.get().and_then(|c| c.temperate(world, p)) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altitude_uses_release_boundary_and_noise_before_rounding() {
        assert_eq!(adjustment(80, || unreachable!()), 0.0);
        assert_eq!(adjustment(81, || -0.125), 0.0);
        assert_eq!(adjustment(120, || 0.0), 0.05);
        assert!(0.2 - adjustment(121, || 0.0) < 0.15);
        assert!(0.2 - adjustment(120, || 0.0) >= 0.15);
    }

    #[test]
    fn an_override_can_add_or_remove_the_frozen_modifier() {
        let ocean = "minecraft:frozen_ocean";
        assert_eq!(frozen_modifier(ocean, None), Some(true));
        assert_eq!(frozen_modifier(ocean, Some(b"{}")), Some(false));
        assert_eq!(
            frozen_modifier("test:warm", Some(br#"{"temperature_modifier":"frozen"}"#)),
            Some(true)
        );
        assert_eq!(
            frozen_modifier(ocean, Some(br#"{"temperature_modifier":"bad"}"#)),
            None
        );
    }
}
