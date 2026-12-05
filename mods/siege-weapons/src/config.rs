use serde::{Deserialize, Serialize};
use std::sync::{OnceLock, RwLock};

use crate::physics::{Ammunition, WeaponKind};

pub const MAX_STAT: f32 = 1453.0;
// The current impact implementation visits blocks synchronously. Larger
// configured areas require a bounded host explosion/ignition operation.
pub const MAX_RADIUS: u8 = 8;
pub const MAX_BLAST_POWER: f32 = 64.0;

static CONFIG: OnceLock<RwLock<Config>> = OnceLock::new();

fn live() -> &'static RwLock<Config> {
    CONFIG.get_or_init(|| RwLock::new(Config::load()))
}

pub fn get() -> Config {
    *live()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn apply_reload(current: &RwLock<Config>, bytes: &[u8]) -> bool {
    let Ok(candidate) = serde_json::from_slice::<Config>(bytes) else {
        return false;
    };
    if !candidate.valid() {
        return false;
    }
    *current
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = candidate;
    true
}

pub fn reload() -> bool {
    if std::fs::read(moddedmc_api::data_dir().join("server.json"))
        .is_ok_and(|bytes| apply_reload(live(), &bytes))
    {
        return true;
    }
    moddedmc_api::warn(
        "siegeweapons: invalid or unreadable server.json; keeping previous configuration",
    );
    false
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Config {
    catapult_health: f32,
    catapult_cobble_cluster_damage: f32,
    catapult_cobble_damage: f32,
    catapult_cobble_destruction: f32,
    fire_pot_range: u8,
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
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Self>(&bytes) {
                Ok(config) if config.valid() => config,
                _ => {
                    moddedmc_api::warn(
                        "siegeweapons: invalid server.json (health/damage 0..1453, blast 0..64, fire 0..8); using defaults",
                    );
                    Self::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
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
                    "siegeweapons: could not read server.json: {error}"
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

    pub fn fire_radius(self, ammo: Ammunition) -> u8 {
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
            br#"{"catapultHealth":300,"ballistaProjectileDamage":40}"#
        ));
        assert!(!apply_reload(
            &current,
            br#"{"catapultHealth":900,"firePotRange":9}"#
        ));
        let config = *current.read().unwrap();
        assert_eq!(config.health(WeaponKind::Catapult), 300.0);
        assert_eq!(config.damage(Ammunition::BallistaBolt), 40.0);
    }

    #[test]
    fn release_keys_defaults_and_bounds() {
        let config: Config = serde_json::from_str(r#"{"catapultHealth":1453,"catapultCobbleClusterDamage":0,"catapultCobbleDamage":100,"catapultCobbleDestruction":64,"firePotRange":0,"explosionPotDestruction":7,"ballistaHealth":350,"ballistaProjectileDamage":30}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.health(WeaponKind::Catapult), 1453.0);
        assert_eq!(config.health(WeaponKind::Ballista), 350.0);
        assert_eq!(config.damage(Ammunition::Cluster), 0.0);
        assert_eq!(config.damage(Ammunition::Cobble), 100.0);
        assert_eq!(config.damage(Ammunition::BallistaBolt), 30.0);
        assert_eq!(config.blast(Ammunition::Cobble), 64.0);
        assert_eq!(config.blast(Ammunition::ExplosivePot), 3.5);
        assert_eq!(config.fire_radius(Ammunition::FirePot), 0);
        for invalid in [
            r#"{"catapultHealth":-1}"#,
            r#"{"ballistaProjectileDamage":1454}"#,
            r#"{"firePotRange":9}"#,
            r#"{"explosionPotDestruction":64.1}"#,
        ] {
            assert!(!serde_json::from_str::<Config>(invalid).unwrap().valid());
        }
        let default: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(default.health(WeaponKind::Catapult), 600.0);
        assert_eq!(default.fire_radius(Ammunition::FirePot), 2);
        assert!(serde_json::from_str::<Config>(r#"{"misspelled":1}"#).is_err());
    }
}
