use serde::{Deserialize, Serialize};
use std::{
    io::ErrorKind,
    path::Path,
    sync::{OnceLock, RwLock},
};

use crate::physics::{Ammunition, WeaponKind};

pub const MAX_STAT: f32 = 1453.0;
pub const MAX_RADIUS: u16 = 1453;
pub const MAX_BLAST_POWER: f32 = MAX_STAT;

static CONFIG: OnceLock<RwLock<Config>> = OnceLock::new();

fn live() -> &'static RwLock<Config> {
    CONFIG.get_or_init(|| RwLock::new(Config::load()))
}

pub fn get() -> Config {
    *live()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn apply_reload(current: &RwLock<Config>, candidate: Option<Config>) -> bool {
    let Some(candidate) = candidate.filter(|config| config.valid()) else {
        return false;
    };
    *current
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = candidate;
    true
}

pub fn reload() -> bool {
    if read_candidate(moddedmc_api::data_dir())
        .is_ok_and(|candidate| apply_reload(live(), candidate))
    {
        return true;
    }
    moddedmc_api::warn(
        "siegeweapons: invalid or missing server configuration; keeping previous values",
    );
    false
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ForgeConfig {
    Section {
        #[serde(rename = "Siege Weapons")]
        config: Config,
    },
    Flat(Config),
}

fn parse_forge(text: &str) -> Result<Config, toml::de::Error> {
    toml::from_str(text).map(|file| match file {
        ForgeConfig::Section { config } | ForgeConfig::Flat(config) => config,
    })
}

fn read_candidate(directory: &Path) -> Result<Option<Config>, String> {
    match std::fs::read(directory.join("server.json")) {
        Ok(bytes) => {
            return serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    match std::fs::read_to_string(directory.join("siegeweapons-server.toml")) {
        Ok(text) => parse_forge(&text)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Config {
    catapult_health: f32,
    catapult_cobble_cluster_damage: f32,
    catapult_cobble_damage: f32,
    catapult_cobble_destruction: f32,
    fire_pot_range: u16,
    explosion_pot_destruction: f32,
    ballista_health: f32,
    ballista_projectile_damage: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            catapult_health: 600.0,
            catapult_cobble_cluster_damage: 25.0,
            catapult_cobble_damage: 65.0,
            catapult_cobble_destruction: 2.5,
            fire_pot_range: 2,
            explosion_pot_destruction: 3.5,
            ballista_health: 200.0,
            ballista_projectile_damage: 20.0,
        }
    }
}

impl Config {
    fn valid(self) -> bool {
        [
            self.catapult_health,
            self.catapult_cobble_cluster_damage,
            self.catapult_cobble_damage,
            self.ballista_health,
            self.ballista_projectile_damage,
        ]
        .into_iter()
        .all(|value| (0.0..=MAX_STAT).contains(&value))
            && [
                self.catapult_cobble_destruction,
                self.explosion_pot_destruction,
            ]
            .into_iter()
            .all(|value| (0.0..=MAX_BLAST_POWER).contains(&value))
            && self.fire_pot_range <= MAX_RADIUS
    }

    pub fn load() -> Self {
        let path = moddedmc_api::data_dir().join("server.json");
        match read_candidate(moddedmc_api::data_dir()) {
            Ok(Some(config)) if config.valid() => config,
            Ok(Some(_)) => {
                moddedmc_api::warn(
                    "siegeweapons: out-of-range server configuration; using defaults",
                );
                Self::default()
            }
            Ok(None) => {
                let defaults = Self::default();
                if let Ok(bytes) = serde_json::to_vec_pretty(&defaults)
                    && let Err(error) = std::fs::write(&path, bytes)
                {
                    moddedmc_api::warn(&format!(
                        "siegeweapons: could not write server.json: {error}"
                    ));
                }
                defaults
            }
            Err(error) => {
                moddedmc_api::warn(&format!(
                    "siegeweapons: could not read server configuration: {error}"
                ));
                Self::default()
            }
        }
    }

    pub fn health(self, kind: WeaponKind) -> f32 {
        match kind {
            WeaponKind::Catapult => self.catapult_health,
            WeaponKind::Ballista => self.ballista_health,
        }
    }

    pub fn damage(self, ammo: Ammunition) -> f32 {
        match ammo {
            Ammunition::Cobble => self.catapult_cobble_damage,
            Ammunition::Cluster => self.catapult_cobble_cluster_damage,
            Ammunition::BallistaBolt => self.ballista_projectile_damage,
            _ => ammo.damage(),
        }
    }

    pub fn blast(self, ammo: Ammunition) -> f32 {
        match ammo {
            Ammunition::Cobble => self.catapult_cobble_destruction,
            // The release's owner-taking constructor (used by the catapult)
            // fixes explosive pots at 3.5; only its entity factory reads config.
            _ => ammo.blast_power(),
        }
    }

    pub fn fire_radius(self, ammo: Ammunition) -> u16 {
        if ammo == Ammunition::FirePot {
            self.fire_pot_range
        } else {
            0
        }
    }

    pub fn factory_blast(self, ammo: Ammunition) -> f32 {
        if ammo == Ammunition::ExplosivePot {
            self.explosion_pot_destruction
        } else {
            self.blast(ammo)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_replaces_only_a_valid_snapshot() {
        let current = RwLock::new(Config::default());
        assert!(apply_reload(
            &current,
            serde_json::from_str(r#"{"catapultHealth":300,"ballistaProjectileDamage":40}"#).ok()
        ));
        assert!(!apply_reload(
            &current,
            serde_json::from_str(r#"{"catapultHealth":900,"firePotRange":1454}"#).ok()
        ));
        let config = *current.read().unwrap();
        assert_eq!(config.health(WeaponKind::Catapult), 300.0);
        assert_eq!(config.damage(Ammunition::BallistaBolt), 40.0);
    }

    #[test]
    fn reads_forge_flat_and_named_section_configurations() {
        for header in ["", "[\"Siege Weapons\"]\n"] {
            let config = parse_forge(&format!(
                "{header}catapultHealth = 720.5 # override\nfirePotRange = 5\n"
            ))
            .unwrap();
            assert!(config.valid());
            assert_eq!(config.health(WeaponKind::Catapult), 720.5);
            assert_eq!(config.health(WeaponKind::Ballista), 200.0);
            assert_eq!(config.fire_radius(Ammunition::FirePot), 5);
        }
    }

    #[test]
    fn release_keys_defaults_and_bounds() {
        let config: Config = serde_json::from_str(r#"{"catapultHealth":1453,"catapultCobbleClusterDamage":0,"catapultCobbleDamage":100,"catapultCobbleDestruction":1453,"firePotRange":0,"explosionPotDestruction":7,"ballistaHealth":350,"ballistaProjectileDamage":30}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.health(WeaponKind::Catapult), 1453.0);
        assert_eq!(config.health(WeaponKind::Ballista), 350.0);
        assert_eq!(config.damage(Ammunition::Cluster), 0.0);
        assert_eq!(config.damage(Ammunition::Cobble), 100.0);
        assert_eq!(config.damage(Ammunition::BallistaBolt), 30.0);
        assert_eq!(config.blast(Ammunition::Cobble), 1453.0);
        assert_eq!(config.blast(Ammunition::ExplosivePot), 3.5);
        assert_eq!(config.fire_radius(Ammunition::FirePot), 0);
        for invalid in [
            r#"{"catapultHealth":-1}"#,
            r#"{"ballistaProjectileDamage":1454}"#,
            r#"{"firePotRange":1454}"#,
            r#"{"explosionPotDestruction":1453.1}"#,
        ] {
            assert!(!serde_json::from_str::<Config>(invalid).unwrap().valid());
        }
        let default: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(default.health(WeaponKind::Catapult), 600.0);
        assert_eq!(default.fire_radius(Ammunition::FirePot), 2);
        assert!(serde_json::from_str::<Config>(r#"{"misspelled":1}"#).is_err());
    }
}
