use crate::release_settings as release;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BiomeAffinity {
    None,
    Cold,
    Neutral,
    Warm,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub wind_enable: bool,
    pub wind_change_interval_min: u32,
    pub wind_change_interval_max: u32,
    pub wind_transition_time: u32,
    pub wind_rain_min_strength: f64,
    pub wind_storm_min_strength: f64,
    pub wind_max_speed_influence: f64,
    pub ship_general_paddling_modifier: f64,
    pub ship_general_do_item_drop: bool,
    pub ship_general_collision_damage: f64,
    pub ship_general_collision_knock_back: bool,
    pub mount_black_list: Vec<String>,
    pub driver_entities: Vec<String>,
    pub dockyard_buildable_ships: Vec<String>,
    pub vanilla_boat_slowdown_enable: bool,
    pub vanilla_boat_speed_factor: f64,
    pub ship_container_cog_container_size: usize,
    pub ship_container_brigg_container_size: usize,
    pub ship_container_galley_container_size: usize,
    pub ship_container_dhow_container_size: usize,
    pub ship_container_drakkar_container_size: usize,
    pub ship_container_caravel_container_size: usize,
    pub ship_container_galleon_container_size: usize,
    pub ship_general_sail_cooldown: u16,
    pub ship_general_cannon_damage: f32,
    pub ship_general_cannon_destruction: f32,
    pub ship_general_despawn_time_sunken: f64,
    pub water_animal_flee_radius: f64,
    pub water_animal_flee_speed: f64,
    pub water_animal_flee_distance: f64,
    pub sail_damage_enable: bool,
    pub ship_general_biome_modifier: f64,
    pub ship_general_container_modifier: f64,
    pub ship_general_cannon_modifier: f64,
    pub ship_general_shield_damage_reduction: f64,
    pub ship_upgrade_cost_modifier: f64,
    pub ship_upgrade_time_modifier: f64,
    pub ship_upgrade_refund_modifier: f64,
    pub ship_upgrade_enable: bool,
    pub ship_upgrade_iron_scantlings_health: f64,
    pub ship_upgrade_cotton_sails_speed: f64,
    pub ship_upgrade_copper_plating_rotation: f64,
    pub ship_attribute_cog_max_health: f32,
    pub ship_attribute_cog_max_reverse_speed: f64,
    pub ship_attribute_brigg_max_health: f32,
    pub ship_attribute_brigg_max_reverse_speed: f64,
    pub ship_attribute_galley_max_health: f32,
    pub ship_attribute_galley_max_reverse_speed: f64,
    pub ship_attribute_dhow_max_health: f32,
    pub ship_attribute_dhow_max_reverse_speed: f64,
    pub ship_attribute_drakkar_max_health: f32,
    pub ship_attribute_drakkar_max_reverse_speed: f64,
    pub ship_attribute_caravel_max_health: f32,
    pub ship_attribute_caravel_max_reverse_speed: f64,
    pub ship_attribute_galleon_max_health: f32,
    pub ship_attribute_galleon_max_reverse_speed: f64,
    pub ship_attribute_cog_acceleration: f64,
    pub ship_attribute_brigg_acceleration: f64,
    pub ship_attribute_galley_acceleration: f64,
    pub ship_attribute_dhow_acceleration: f64,
    pub ship_attribute_drakkar_acceleration: f64,
    pub ship_attribute_caravel_acceleration: f64,
    pub ship_attribute_galleon_acceleration: f64,
    pub ship_attribute_cog_rotation_acceleration: f64,
    pub ship_attribute_brigg_rotation_acceleration: f64,
    pub ship_attribute_galley_rotation_acceleration: f64,
    pub ship_attribute_dhow_rotation_acceleration: f64,
    pub ship_attribute_drakkar_rotation_acceleration: f64,
    pub ship_attribute_caravel_rotation_acceleration: f64,
    pub ship_attribute_galleon_rotation_acceleration: f64,
    pub ship_attribute_cog_max_rotation_speed: f64,
    pub ship_attribute_brigg_max_rotation_speed: f64,
    pub ship_attribute_galley_max_rotation_speed: f64,
    pub ship_attribute_dhow_max_rotation_speed: f64,
    pub ship_attribute_drakkar_max_rotation_speed: f64,
    pub ship_attribute_caravel_max_rotation_speed: f64,
    pub ship_attribute_galleon_max_rotation_speed: f64,
    pub ship_modifier_cog_biome: BiomeAffinity,
    pub ship_modifier_brigg_biome: BiomeAffinity,
    pub ship_modifier_galley_biome: BiomeAffinity,
    pub ship_modifier_dhow_biome: BiomeAffinity,
    pub ship_modifier_drakkar_biome: BiomeAffinity,
    pub ship_modifier_caravel_biome: BiomeAffinity,
    pub ship_modifier_galleon_biome: BiomeAffinity,
    pub ship_attribute_cog_max_speed: f64,
    pub ship_attribute_brigg_max_speed: f64,
    pub ship_attribute_galley_max_speed: f64,
    pub ship_attribute_dhow_max_speed: f64,
    pub ship_attribute_drakkar_max_speed: f64,
    pub ship_attribute_caravel_max_speed: f64,
    pub ship_attribute_galleon_max_speed: f64,
}

impl Default for Config {
    fn default() -> Self {
        let speed = |kind| crate::ship::profile(kind).expect("built-in hull").speed * 69.;
        let rotation = |kind| {
            crate::ship::profile(kind)
                .expect("built-in hull")
                .rotation_attribute
        };
        Self {
            wind_enable: release::WIND_ENABLE.default,
            wind_change_interval_min: release::WIND_CHANGE_INTERVAL_MIN.default as u32,
            wind_change_interval_max: release::WIND_CHANGE_INTERVAL_MAX.default as u32,
            wind_transition_time: release::WIND_TRANSITION_TIME.default as u32,
            wind_rain_min_strength: release::WIND_RAIN_MIN_STRENGTH.default,
            wind_storm_min_strength: release::WIND_STORM_MIN_STRENGTH.default,
            wind_max_speed_influence: release::WIND_MAX_SPEED_INFLUENCE.default,
            ship_general_paddling_modifier: release::SHIP_GENERAL_PADDLING_MODIFIER.default,
            ship_general_do_item_drop: release::SHIP_GENERAL_DO_ITEM_DROP.default,
            ship_general_collision_damage: 7.5,
            ship_general_collision_knock_back: release::SHIP_GENERAL_COLLISION_KNOCK_BACK.default,
            mount_black_list: [
                "minecraft:ender_dragon",
                "minecraft:wither",
                "minecraft:ghast",
                "minecraft:warden",
                "minecraft:ravager",
                "alexmobs:cachalot_whale",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            driver_entities: vec!["recruits:captain".into()],
            dockyard_buildable_ships: Vec::new(),
            vanilla_boat_slowdown_enable: release::VANILLA_BOAT_SLOWDOWN_ENABLE.default,
            vanilla_boat_speed_factor: release::VANILLA_BOAT_SPEED_FACTOR.default,
            ship_container_cog_container_size: 108,
            ship_container_brigg_container_size: 162,
            ship_container_galley_container_size: 54,
            ship_container_dhow_container_size: 135,
            ship_container_drakkar_container_size: 54,
            ship_container_caravel_container_size: 81,
            ship_container_galleon_container_size: 216,
            ship_general_sail_cooldown: release::SHIP_GENERAL_SAIL_COOLDOWN.default as u16,
            ship_general_cannon_damage: 25.,
            ship_general_cannon_destruction: 1.,
            ship_general_despawn_time_sunken: release::SHIP_GENERAL_DESPAWN_TIME_SUNKEN.default,
            // SmallShipsConfig.java:322-327.
            water_animal_flee_radius: release::WATER_ANIMAL_FLEE_RADIUS.default,
            water_animal_flee_speed: release::WATER_ANIMAL_FLEE_SPEED.default,
            water_animal_flee_distance: release::WATER_ANIMAL_FLEE_DISTANCE.default,
            sail_damage_enable: release::SAIL_DAMAGE_ENABLE.default,
            ship_general_biome_modifier: release::SHIP_GENERAL_BIOME_MODIFIER.default,
            ship_general_container_modifier: release::SHIP_GENERAL_CONTAINER_MODIFIER.default,
            ship_general_cannon_modifier: 2.5,
            ship_general_shield_damage_reduction: 3.,
            // SmallShipsConfig.java:339-340.
            ship_upgrade_cost_modifier: release::SHIP_UPGRADE_COST_MODIFIER.default,
            // SmallShipsConfig.java:343-344.
            ship_upgrade_time_modifier: release::SHIP_UPGRADE_TIME_MODIFIER.default,
            // SmallShipsConfig.java:347-348.
            ship_upgrade_refund_modifier: release::SHIP_UPGRADE_REFUND_MODIFIER.default,
            ship_upgrade_enable: release::SHIP_UPGRADE_ENABLE.default,
            ship_upgrade_iron_scantlings_health: release::SHIP_UPGRADE_IRON_SCANTLINGS_HEALTH
                .default,
            ship_upgrade_cotton_sails_speed: release::SHIP_UPGRADE_COTTON_SAILS_SPEED.default,
            ship_upgrade_copper_plating_rotation: release::SHIP_UPGRADE_COPPER_PLATING_ROTATION
                .default,
            ship_attribute_cog_max_health: crate::ship::profile(0).expect("built-in hull").health,
            ship_attribute_cog_max_reverse_speed: 0.1,
            ship_attribute_brigg_max_health: crate::ship::profile(1).expect("built-in hull").health,
            ship_attribute_brigg_max_reverse_speed: 0.1,
            ship_attribute_galley_max_health: crate::ship::profile(2)
                .expect("built-in hull")
                .health,
            ship_attribute_galley_max_reverse_speed: 0.1,
            ship_attribute_dhow_max_health: crate::ship::profile(3).expect("built-in hull").health,
            ship_attribute_dhow_max_reverse_speed: 0.1,
            ship_attribute_drakkar_max_health: crate::ship::profile(4)
                .expect("built-in hull")
                .health,
            ship_attribute_drakkar_max_reverse_speed: 0.1,
            ship_attribute_caravel_max_health: crate::ship::profile(5)
                .expect("built-in hull")
                .health,
            ship_attribute_caravel_max_reverse_speed: 0.1,
            ship_attribute_galleon_max_health: crate::ship::profile(6)
                .expect("built-in hull")
                .health,
            ship_attribute_galleon_max_reverse_speed: 0.1,
            ship_attribute_cog_acceleration: 0.010,
            ship_attribute_brigg_acceleration: 0.010,
            ship_attribute_galley_acceleration: 0.010,
            ship_attribute_dhow_acceleration: 0.010,
            ship_attribute_drakkar_acceleration: 0.010,
            ship_attribute_caravel_acceleration: 0.010,
            ship_attribute_galleon_acceleration: 0.007,
            ship_attribute_cog_rotation_acceleration: 0.750,
            ship_attribute_brigg_rotation_acceleration: 0.600,
            ship_attribute_galley_rotation_acceleration: 0.900,
            ship_attribute_dhow_rotation_acceleration: 0.750,
            ship_attribute_drakkar_rotation_acceleration: 0.750,
            ship_attribute_caravel_rotation_acceleration: 0.750,
            ship_attribute_galleon_rotation_acceleration: 0.500,
            ship_attribute_cog_max_rotation_speed: rotation(0),
            ship_attribute_brigg_max_rotation_speed: rotation(1),
            ship_attribute_galley_max_rotation_speed: rotation(2),
            ship_attribute_dhow_max_rotation_speed: rotation(3),
            ship_attribute_drakkar_max_rotation_speed: rotation(4),
            ship_attribute_caravel_max_rotation_speed: rotation(5),
            ship_attribute_galleon_max_rotation_speed: rotation(6),
            ship_modifier_cog_biome: BiomeAffinity::Cold,
            ship_modifier_brigg_biome: BiomeAffinity::Cold,
            ship_modifier_galley_biome: BiomeAffinity::Warm,
            ship_modifier_dhow_biome: BiomeAffinity::Warm,
            ship_modifier_drakkar_biome: BiomeAffinity::Cold,
            ship_modifier_caravel_biome: BiomeAffinity::None,
            ship_modifier_galleon_biome: BiomeAffinity::None,
            ship_attribute_cog_max_speed: speed(0),
            ship_attribute_brigg_max_speed: speed(1),
            ship_attribute_galley_max_speed: speed(2),
            ship_attribute_dhow_max_speed: speed(3),
            ship_attribute_drakkar_max_speed: speed(4),
            ship_attribute_caravel_max_speed: speed(5),
            ship_attribute_galleon_max_speed: speed(6),
        }
    }
}

fn entity_id_matches(configured: &str, actual: &str) -> bool {
    configured == actual
        || (!actual.contains(':') && configured.strip_prefix("minecraft:") == Some(actual))
}

impl Config {
    fn valid(&self) -> bool {
        self.wind_change_interval_min > 0
            && self.wind_change_interval_min <= self.wind_change_interval_max
            && self.wind_change_interval_max <= i32::MAX as u32 / 20
            && self.wind_transition_time <= i32::MAX as u32 / 20
            && release::WIND_RAIN_MIN_STRENGTH.accepts(self.wind_rain_min_strength)
            && release::WIND_STORM_MIN_STRENGTH.accepts(self.wind_storm_min_strength)
            && release::WIND_MAX_SPEED_INFLUENCE.accepts(self.wind_max_speed_influence)
            && release::SHIP_GENERAL_PADDLING_MODIFIER.accepts(self.ship_general_paddling_modifier)
            && (0. ..=100.).contains(&self.ship_general_collision_damage)
            && release::VANILLA_BOAT_SPEED_FACTOR.accepts(self.vanilla_boat_speed_factor)
            && (0..7).all(|kind| crate::cargo::capacity_layout(self.hold_capacity(kind)).is_some())
            && release::SHIP_GENERAL_SAIL_COOLDOWN
                .accepts(i32::from(self.ship_general_sail_cooldown))
            && (0. ..=100.).contains(&self.ship_general_cannon_damage)
            && (0. ..=100.).contains(&self.ship_general_cannon_destruction)
            && release::SHIP_GENERAL_DESPAWN_TIME_SUNKEN
                .accepts(self.ship_general_despawn_time_sunken)
            && release::WATER_ANIMAL_FLEE_RADIUS.accepts(self.water_animal_flee_radius)
            && release::WATER_ANIMAL_FLEE_SPEED.accepts(self.water_animal_flee_speed)
            && release::WATER_ANIMAL_FLEE_DISTANCE.accepts(self.water_animal_flee_distance)
            && release::SHIP_GENERAL_BIOME_MODIFIER.accepts(self.ship_general_biome_modifier)
            && release::SHIP_GENERAL_CONTAINER_MODIFIER
                .accepts(self.ship_general_container_modifier)
            && (-500. ..=500.).contains(&self.ship_general_cannon_modifier)
            && (-500. ..=500.).contains(&self.ship_general_shield_damage_reduction)
            && release::SHIP_UPGRADE_COST_MODIFIER.accepts(self.ship_upgrade_cost_modifier)
            && release::SHIP_UPGRADE_TIME_MODIFIER.accepts(self.ship_upgrade_time_modifier)
            && release::SHIP_UPGRADE_REFUND_MODIFIER.accepts(self.ship_upgrade_refund_modifier)
            && release::SHIP_UPGRADE_IRON_SCANTLINGS_HEALTH
                .accepts(self.ship_upgrade_iron_scantlings_health)
            && release::SHIP_UPGRADE_COTTON_SAILS_SPEED
                .accepts(self.ship_upgrade_cotton_sails_speed)
            && release::SHIP_UPGRADE_COPPER_PLATING_ROTATION
                .accepts(self.ship_upgrade_copper_plating_rotation)
            && (0..7).all(|kind| (1. ..=10000.).contains(&self.max_health(kind)))
            && (0..7).all(|kind| (0. ..=100.).contains(&self.max_reverse_speed(kind)))
            && (0..7).all(|kind| (0. ..=100.).contains(&self.acceleration(kind)))
            && (0..7).all(|kind| (0. ..=100.).contains(&self.max_speed_kmh(kind)))
            && (0..7).all(|kind| (0. ..=100.).contains(&self.rotation_acceleration(kind)))
            && (0..7).all(|kind| (0. ..=100.).contains(&self.max_rotation_attribute(kind)))
    }

    pub fn hold_capacity(&self, kind: usize) -> usize {
        [
            self.ship_container_cog_container_size,
            self.ship_container_brigg_container_size,
            self.ship_container_galley_container_size,
            self.ship_container_dhow_container_size,
            self.ship_container_drakkar_container_size,
            self.ship_container_caravel_container_size,
            self.ship_container_galleon_container_size,
        ][kind]
    }

    pub fn buildable(&self, kind: usize) -> bool {
        crate::ship::TYPES.get(kind).is_some_and(|name| {
            self.dockyard_buildable_ships.is_empty()
                || self
                    .dockyard_buildable_ships
                    .contains(&format!("smallships:{name}"))
        })
    }

    pub fn can_drive(&self, player: bool, id: &str) -> bool {
        player
            || self
                .driver_entities
                .iter()
                .any(|entry| entity_id_matches(entry, id))
    }

    pub fn may_board(&self, id: &str) -> bool {
        !self
            .mount_black_list
            .iter()
            .any(|entry| entity_id_matches(entry, id))
    }

    // SmallShipsConfig.java:97-108 and the seven hull attribute definitions.
    pub fn max_health(&self, kind: usize) -> f32 {
        [
            self.ship_attribute_cog_max_health,
            self.ship_attribute_brigg_max_health,
            self.ship_attribute_galley_max_health,
            self.ship_attribute_dhow_max_health,
            self.ship_attribute_drakkar_max_health,
            self.ship_attribute_caravel_max_health,
            self.ship_attribute_galleon_max_health,
        ][kind]
    }

    // The released controlShip uses a fixed manoeuvring gear rather than
    // this legacy attribute. Preserve and validate the configuration field.
    fn max_reverse_speed(&self, kind: usize) -> f64 {
        [
            self.ship_attribute_cog_max_reverse_speed,
            self.ship_attribute_brigg_max_reverse_speed,
            self.ship_attribute_galley_max_reverse_speed,
            self.ship_attribute_dhow_max_reverse_speed,
            self.ship_attribute_drakkar_max_reverse_speed,
            self.ship_attribute_caravel_max_reverse_speed,
            self.ship_attribute_galleon_max_reverse_speed,
        ][kind]
    }

    pub fn acceleration(&self, kind: usize) -> f64 {
        match kind {
            0 => self.ship_attribute_cog_acceleration,
            1 => self.ship_attribute_brigg_acceleration,
            2 => self.ship_attribute_galley_acceleration,
            3 => self.ship_attribute_dhow_acceleration,
            4 => self.ship_attribute_drakkar_acceleration,
            5 => self.ship_attribute_caravel_acceleration,
            6 => self.ship_attribute_galleon_acceleration,
            _ => 0.,
        }
    }

    // SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,
    // 495-496,527-528,559-560: per-hull maximum speed in km/h.
    pub fn max_speed_kmh(&self, kind: usize) -> f64 {
        match kind {
            0 => self.ship_attribute_cog_max_speed,
            1 => self.ship_attribute_brigg_max_speed,
            2 => self.ship_attribute_galley_max_speed,
            3 => self.ship_attribute_dhow_max_speed,
            4 => self.ship_attribute_drakkar_max_speed,
            5 => self.ship_attribute_caravel_max_speed,
            6 => self.ship_attribute_galleon_max_speed,
            _ => 0.,
        }
    }

    // SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560.
    pub fn rotation_acceleration(&self, kind: usize) -> f64 {
        match kind {
            0 => self.ship_attribute_cog_rotation_acceleration,
            1 => self.ship_attribute_brigg_rotation_acceleration,
            2 => self.ship_attribute_galley_rotation_acceleration,
            3 => self.ship_attribute_dhow_rotation_acceleration,
            4 => self.ship_attribute_drakkar_rotation_acceleration,
            5 => self.ship_attribute_caravel_rotation_acceleration,
            6 => self.ship_attribute_galleon_rotation_acceleration,
            _ => 0.,
        }
    }

    // SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560.
    fn max_rotation_attribute(&self, kind: usize) -> f64 {
        match kind {
            0 => self.ship_attribute_cog_max_rotation_speed,
            1 => self.ship_attribute_brigg_max_rotation_speed,
            2 => self.ship_attribute_galley_max_rotation_speed,
            3 => self.ship_attribute_dhow_max_rotation_speed,
            4 => self.ship_attribute_drakkar_max_rotation_speed,
            5 => self.ship_attribute_caravel_max_rotation_speed,
            6 => self.ship_attribute_galleon_max_rotation_speed,
            _ => 0.,
        }
    }

    // Ship.java:361-367 converts the attribute to degrees per tick.
    pub fn max_rotation_speed(&self, kind: usize) -> f64 {
        1.8 + self.max_rotation_attribute(kind) * 0.1
    }

    // SmallShipsConfig.java:274-275; ContainerShip.java:415-418.
    pub fn cargo_speed_factor(&self, kind: usize, fill: f64) -> f64 {
        if kind == 3 {
            1.
        } else {
            1. - fill.clamp(0., 1.) * self.ship_general_container_modifier / 100.
        }
    }

    pub fn biome_speed_factor(&self, kind: usize, color: Option<u32>) -> f64 {
        use BiomeAffinity::*;
        let affinity = match kind {
            0 => self.ship_modifier_cog_biome,
            1 => self.ship_modifier_brigg_biome,
            2 => self.ship_modifier_galley_biome,
            3 => self.ship_modifier_dhow_biome,
            4 => self.ship_modifier_drakkar_biome,
            5 => self.ship_modifier_caravel_biome,
            6 => self.ship_modifier_galleon_biome,
            _ => None,
        };
        let Some(color) = color else {
            return 1.;
        };
        let biome = if color < 4_100_000 {
            Cold
        } else if color > 4_300_000 {
            Warm
        } else {
            Neutral
        };
        let modifier = self.ship_general_biome_modifier / 100.;
        1. + match (affinity, biome) {
            (None, _) => 0.,
            (a, b) if a == b => modifier,
            (Cold | Warm, Neutral) => -modifier / 4.,
            _ => -modifier,
        }
    }
}

static CONFIG: LazyLock<RwLock<Arc<Config>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Config::default())));

pub fn get() -> Arc<Config> {
    CONFIG
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

pub fn load() {
    let _ = reload();
}

pub fn reload() -> bool {
    let path = moddedmc_api::data_dir().join("server.json");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(config) if config.valid() => config,
            _ => {
                moddedmc_api::warn(
                    "Small Ships: invalid server.json; keeping previous configuration",
                );
                return false;
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(error) => {
            moddedmc_api::warn(&format!("Small Ships: cannot read server.json: {error}"));
            return false;
        }
    };
    *CONFIG
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(config);
    true
}
