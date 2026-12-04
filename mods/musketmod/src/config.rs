//! Server settings from Musket Mod 1.5.4's version 4 configuration.
use std::sync::OnceLock;

const CONFIG_VERSION: u32 = 4;

macro_rules! parse_setting {
    ($value:expr, u8) => { parse_setting!(@integer $value, u8) };
    ($value:expr, u16) => { parse_setting!(@integer $value, u16) };
    (@integer $value:expr, $ty:ty) => {
        // Config.java reads a float and casts integer settings toward zero.
        $value.parse::<f32>().ok().map(f32::trunc)
            .filter(|v| (0.0..=f32::from(<$ty>::MAX)).contains(v))
            .map(|v| v as $ty)
    };
    ($value:expr, $ty:ty) => { $value.parse::<$ty>().ok() };
}

macro_rules! settings {
    ($($field:ident: $ty:ident = $default:expr, $key:literal $(| $alias:literal)*, $range:expr;)*) => {
        #[derive(Debug, PartialEq)]
        pub struct Config {
            $(pub $field: $ty,)*
        }

        impl Default for Config {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }

        impl Config {
            fn to_file(&self) -> String {
                use std::fmt::Write as _;
                let mut text = format!("version = {CONFIG_VERSION}\n");
                $(let _ = writeln!(text, "{} = {}", $key, self.$field);)*
                text
            }

            fn parse(text: &str) -> (Self, u32) {
                let mut config = Self::default();
                let mut version = 0;
                for line in text.lines() {
                    let line = line.split('#').next().unwrap_or_default();
                    let Some((key, value)) = line.split_once('=') else { continue };
                    let value = value.trim();
                    match key.trim() {
                        "version" => {
                            version = value.parse::<u32>().unwrap_or_default();
                        }
                        $($key $(| $alias)* => {
                            config.$field = parse_setting!(value, $ty)
                                .filter(|v| ($range).contains(v)).unwrap_or($default);
                        })*
                        _ => {}
                    }
                }
                if f32::from(config.loading_stages) * config.loading_stage_duration * 20.0 > f32::from(u16::MAX) {
                    config.loading_stage_duration = Self::default().loading_stage_duration;
                }
                // Config.java upgrades the previous release's exact defaults.
                if version < CONFIG_VERSION {
                    let defaults = Self::default();
                    if config.musket_damage.to_bits() == 20.5_f64.to_bits() {
                        config.musket_damage = defaults.musket_damage;
                    }
                    if config.bayonet_damage == 4 {
                        config.bayonet_damage = defaults.bayonet_damage;
                    }
                    if config.pistol_durability == 150 {
                        config.pistol_durability = defaults.pistol_durability;
                    }
                }
                (config, version)
            }
        }
    };
}

settings! {
    bullet_max_distance: f64 = 256.0, "bulletMaxDistance", 0.0..=f64::MAX;
    loading_stages: u8 = 3, "loadingStages", 2..=255;
    loading_stage_duration: f32 = 0.5, "loadingStageDuration", 0.25..=3276.75;
    pvp_damage_multiplier: f64 = 1.0, "pvpDamageMultiplier", 0.0..=f64::from(f32::MAX);
    mob_damage_multiplier: f64 = 0.5, "mobDamageMultiplier", 0.0..=f64::from(f32::MAX);
    pistol_pillager_chance: f64 = 0.2, "pistolPillagerChance", 0.0..=1.0;
    musket_skeleton_chance: f64 = 0.05, "musketSkeletonChance", 0.0..=1.0;
    damage_per_power_level: f64 = 0.5, "damagePerPowerLevel", 0.0..=f64::from(f32::MAX);
    musket_bullet_std_dev: f64 = 1.0, "musketBulletStdDev" | "bulletStdDev", 0.0..=180.0;
    musket_bullet_speed: f64 = 180.0, "musketBulletSpeed" | "bulletSpeed", f64::MIN_POSITIVE..=1_000_000.0;
    musket_damage: f64 = 16.0, "musketDamage" | "damageMin", 0.0..=f64::from(f32::MAX);
    headshot_damage_multiplier: f64 = 1.3, "headshotDamageMultiplier", 0.0..=f64::from(f32::MAX);
    bayonet_damage: u16 = 5, "bayonetDamage", 1..=u16::MAX;
    bayonet_speed: f64 = 2.0, "bayonetSpeed", 0.0..=f64::from(f32::MAX);
    musket_durability: u16 = 250, "musketDurability" | "durability", 1..=u16::MAX;
    scoped_musket_bullet_std_dev: f64 = 0.2, "scopedMusketBulletStdDev", 0.0..=180.0;
    scope_zoom: f64 = 3.0, "scopeZoom", f64::MIN_POSITIVE..=f64::from(f32::MAX);
    bullet_gravity_multiplier: f64 = 0.5, "bulletGravityMultiplier", 0.0..=1.0;
    scoped_musket_durability: u16 = 150, "scopedMusketDurability", 1..=u16::MAX;
    blunderbuss_bullet_std_dev: f64 = 2.5, "blunderbussBulletStdDev", 0.0..=180.0;
    blunderbuss_bullet_speed: f64 = 160.0, "blunderbussBulletSpeed", f64::MIN_POSITIVE..=1_000_000.0;
    blunderbuss_damage: f64 = 21.0, "blunderbussDamage", 0.0..=f64::from(f32::MAX);
    blunderbuss_pellet_count: u8 = 9, "blunderbussPelletCount", 1..=255;
    blunderbuss_durability: u16 = 200, "blunderbussDurability", 1..=u16::MAX;
    pistol_bullet_std_dev: f64 = 1.5, "pistolBulletStdDev", 0.0..=180.0;
    pistol_bullet_speed: f64 = 140.0, "pistolBulletSpeed", f64::MIN_POSITIVE..=1_000_000.0;
    pistol_damage: f64 = 12.0, "pistolDamage" | "pistolDamageMin", 0.0..=f64::from(f32::MAX);
    reduction_per_quick_charge_level: f32 = 0.15, "reductionPerQuickChargeLevel", 0.0..=f32::MAX;
    pistol_durability: u16 = 200, "pistolDurability", 1..=u16::MAX;
    dispenser_bullet_std_dev: f64 = 2.0, "dispenserBulletStdDev", 0.0..=180.0;
    dispenser_bullet_speed: f64 = 120.0, "dispenserBulletSpeed", f64::MIN_POSITIVE..=1_000_000.0;
    dispenser_damage: f64 = 10.0, "dispenserDamage", 0.0..=f64::from(f32::MAX);
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn get() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

pub fn load() {
    let path = moddedmc_api::data_dir().join("musketmod.txt");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let (config, version) = Config::parse(&text);
            if version < CONFIG_VERSION
                && let Err(error) = std::fs::write(&path, config.to_file())
            {
                moddedmc_api::warn(&format!("Musket Mod: cannot upgrade config: {error}"));
            }
            config
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let config = Config::default();
            if let Err(error) = std::fs::write(path, config.to_file()) {
                moddedmc_api::warn(&format!("Musket Mod: cannot create config: {error}"));
            }
            config
        }
        Err(error) => {
            moddedmc_api::warn(&format!("Musket Mod: cannot read config: {error}"));
            Config::default()
        }
    };
    let _ = CONFIG.set(config);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_independent_overrides() {
        assert_eq!(Config::parse("").0, Config::default());
        assert_eq!(
            Config::parse(&Config::default().to_file()).0,
            Config::default()
        );
        assert_eq!(Config::default().loading_stages, 3);
        assert_eq!(
            Config::default().musket_damage.to_bits(),
            16.0_f64.to_bits()
        );
        let (config, _) = Config::parse(
            "musketDamage = 32 # override\nloadingStages = 0\npistolBulletSpeed = NaN",
        );
        assert_eq!(
            config,
            Config {
                musket_damage: 32.0,
                ..Config::default()
            }
        );
    }

    #[test]
    fn integer_settings_accept_source_float_syntax_without_overflow() {
        let (config, _) = Config::parse(
            "loadingStages = 4.9\nmusketDurability = 3e2\nbayonetDamage = 6.8\n\
             pistolDurability = 65536.0\nblunderbussPelletCount = NaN",
        );
        assert_eq!(config.loading_stages, 4);
        assert_eq!(config.musket_durability, 300);
        assert_eq!(config.bayonet_damage, 6);
        assert_eq!(
            config.pistol_durability,
            Config::default().pistol_durability
        );
        assert_eq!(
            config.blunderbuss_pellet_count,
            Config::default().blunderbuss_pellet_count
        );
    }

    #[test]
    fn legacy_defaults_upgrade_without_overwriting_other_settings() {
        let settings =
            "musketDamage = 20.5\nbayonetDamage = 4\npistolDurability = 150\npistolDamage = 13";
        let (legacy, version) = Config::parse(&format!("version = 3\n{settings}"));
        assert_eq!(version, 3);
        assert_eq!(legacy.musket_damage.to_bits(), 16.0_f64.to_bits());
        assert_eq!(legacy.bayonet_damage, 5);
        assert_eq!(legacy.pistol_durability, 200);
        assert_eq!(legacy.pistol_damage.to_bits(), 13.0_f64.to_bits());
        assert_eq!(Config::parse(&legacy.to_file()), (legacy, 4));
        let (current, _) = Config::parse(&format!("version = 4\n{settings}"));
        assert_eq!(current.musket_damage.to_bits(), 20.5_f64.to_bits());
        assert_eq!(current.bayonet_damage, 4);
        assert_eq!(current.pistol_durability, 150);
    }
}
