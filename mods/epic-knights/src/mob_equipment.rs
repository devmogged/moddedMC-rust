//! Source equipment pools, selected once at fresh mob spawn.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, content::World, entities::Entity,
};
use serde::Deserialize;
use std::sync::OnceLock;

type Choices = [Option<String>; 6];
static SETTINGS: OnceLock<Settings> = OnceLock::new();

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Settings {
    equip_monsters: bool,
    equip_monsters_only_if_hard: bool,
    equip_chance: f64,
    override_equipment: bool,
    groups: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    mobs: Vec<String>,
    #[serde(default)]
    dimensions: Vec<String>,
    #[serde(default)]
    chance: Option<f64>,
    // Main hand, feet, legs, chest, head, offhand.
    slots: [Vec<String>; 6],
}

fn pool(ids: &str) -> Vec<String> {
    ids.split_whitespace()
        .map(|id| {
            if id.contains(':') {
                id.to_owned()
            } else {
                format!("magistuarmory:{id}")
            }
        })
        .collect()
}

fn rusted(mob: &str, skeleton: bool) -> Group {
    Group {
        mobs: vec![format!("minecraft:{mob}")],
        dimensions: vec!["minecraft:overworld".into()],
        chance: None,
        slots: [
            pool(if skeleton {
                "rusted_bastardsword minecraft:bow"
            } else {
                "rusted_bastardsword rusted_bastardsword rusted_heavymace"
            }),
            pool("rustedchainmail_boots rustedcrusader_boots"),
            pool("rustedchainmail_leggings"),
            pool("rustedchainmail_chestplate rustedcrusader_chestplate rustedhalfarmor_chestplate"),
            pool(
                "rustedchainmail_helmet rustednorman_helmet rustedkettlehat rustedbarbute rustedgreathelm",
            ),
            pool("corruptedroundshield"),
        ],
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            equip_monsters: true,
            equip_monsters_only_if_hard: true,
            equip_chance: 0.5,
            override_equipment: false,
            groups: vec![
                rusted("zombie", false),
                rusted("skeleton", true),
                Group {
                    mobs: vec![
                        "minecraft:piglin_brute".into(),
                        "minecraft:zombified_piglin".into(),
                    ],
                    dimensions: vec![],
                    chance: None,
                    slots: [
                        pool("gold_bastardsword gold_guisarme gold_shortsword gold_lochaberaxe"),
                        pool("minecraft:golden_boots gambeson_boots"),
                        pool("minecraft:golden_leggings"),
                        pool("minecraft:golden_chestplate brigandine_chestplate"),
                        pool("minecraft:golden_helmet"),
                        pool("gold_buckler gold_target"),
                    ],
                },
                Group {
                    mobs: vec!["minecraft:wither_skeleton".into()],
                    dimensions: vec![],
                    chance: Some(0.3),
                    slots: [
                        pool("steel_zweihander steel_flamebladedsword steel_lucernhammer"),
                        pool("gothic_boots"),
                        pool("gothic_leggings maximilian_leggings"),
                        pool("gothic_chestplate maximilian_chestplate"),
                        pool("sallet maximilian_helmet maximilian_helmet"),
                        vec![],
                    ],
                },
            ],
        }
    }
}

impl Settings {
    fn valid(&self) -> bool {
        let chance = |v: f64| (0.0..=1.0).contains(&v);
        chance(self.equip_chance) && self.groups.iter().all(|g| g.chance.is_none_or(chance))
    }

    fn choose(&self, mob: &str, dimension: &str, difficulty: u8, seed: u64) -> Choices {
        if !self.equip_monsters || (self.equip_monsters_only_if_hard && difficulty != 3) {
            return Default::default();
        }
        let groups: Vec<_> = self
            .groups
            .iter()
            .filter(|g| {
                g.mobs.iter().any(|id| id == mob)
                    && (g.dimensions.is_empty() || g.dimensions.iter().any(|id| id == dimension))
            })
            .collect();
        if groups.is_empty() {
            return Default::default();
        }
        let mut rng = Random(seed);
        let group = groups[rng.bounded(groups.len() as u64) as usize];
        let chance = group.chance.unwrap_or(self.equip_chance);
        std::array::from_fn(|slot| {
            let items = &group.slots[slot];
            let chance = if slot == 5 { chance * 0.5 } else { chance };
            let selected = if items.is_empty() || chance == 0.0 {
                None
            } else {
                // Source rolls an integer in floor(item count / chance), not
                // a separate Bernoulli followed by a uniform item selection.
                let bound = (items.len() as f64 / chance).min(f64::from(i32::MAX)) as u64;
                items.get(rng.bounded(bound.max(1)) as usize).cloned()
            };
            selected.or_else(|| self.override_equipment.then(|| "minecraft:air".to_owned()))
        })
    }
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn bounded(&mut self, bound: u64) -> u64 {
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let sample = self.next();
            if sample >= threshold {
                return sample % bound;
            }
        }
    }
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::equipment::require()?.require_mob_spawn_equipment()?;
    let path = moddedmc_api::data_dir().join("mob-equipment.json");
    let settings = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) if settings.valid() => settings,
            _ => {
                moddedmc_api::warn(
                    "Invalid Epic Knights mob-equipment.json; using release defaults",
                );
                Settings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            moddedmc_api::warn(&format!("Cannot read {}: {error}", path.display()));
            Settings::default()
        }
    };
    let _ = SETTINGS.set(settings);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    moddedmc_api::equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_mob_spawn_equipment(reg, choose)
}

fn choose(world: World<'_>, mob: Entity<'_>, difficulty: u8, seed: u64) -> Choices {
    let (Some(settings), Some(dimension)) = (SETTINGS.get(), world.dimension_id()) else {
        return Default::default();
    };
    let mob = mob.type_id();
    let mob = if mob.contains(':') {
        mob.to_owned()
    } else {
        format!("minecraft:{mob}")
    };
    settings.choose(&mob, dimension, difficulty, seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_respect_difficulty_dimension_and_slot_chances() {
        let settings = Settings::default();
        let choose = |mob, dim, diff, seed| settings.choose(mob, dim, diff, seed);
        assert!(
            choose("minecraft:zombie", "minecraft:overworld", 2, 1)
                .iter()
                .all(Option::is_none)
        );
        assert!(
            choose("minecraft:zombie", "minecraft:the_nether", 3, 1)
                .iter()
                .all(Option::is_none)
        );
        assert!(
            choose("minecraft:creeper", "minecraft:overworld", 3, 1)
                .iter()
                .all(Option::is_none)
        );
        let mut counts = [0; 6];
        for seed in 0..4096 {
            for (slot, value) in choose("minecraft:zombie", "minecraft:overworld", 3, seed)
                .into_iter()
                .enumerate()
            {
                if let Some(value) = value {
                    assert!(settings.groups[0].slots[slot].contains(&value));
                    counts[slot] += 1;
                }
            }
        }
        assert!(
            counts[..5]
                .iter()
                .all(|&count| (1800..2300).contains(&count))
        );
        assert!((850..1200).contains(&counts[5]));
        assert!((0..4096).any(|seed| {
            choose("minecraft:wither_skeleton", "minecraft:the_nether", 3, seed)[0].is_some()
        }));
    }

    #[test]
    fn override_clears_failed_and_empty_slots_and_config_validates() {
        let settings: Settings = serde_json::from_str(
            r#"{"equipMonstersOnlyIfHard":false,"equipChance":0,"overrideEquipment":true}"#,
        )
        .unwrap();
        assert!(settings.valid());
        assert!(
            settings
                .choose("minecraft:zombie", "minecraft:overworld", 1, 0)
                .into_iter()
                .all(|id| id.as_deref() == Some("minecraft:air"))
        );
        let invalid: Settings = serde_json::from_str(r#"{"equipChance":1.1}"#).unwrap();
        assert!(!invalid.valid());
    }
}
