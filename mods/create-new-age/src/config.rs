//! Native startup configuration using the exact release's server TOML keys.
use std::sync::OnceLock;
use toml::Value;

use crate::release_settings::{self as release, StartupScalar};

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub su_to_energy: f64,
    pub max_coils: usize,
    pub conductivity: f64,
    pub depth: u32,
    pub energiser_speed: f64,
    pub overheating: f64,
    pub pipe_loss: f64,
    pub heater_heat: f64,
    pub solar_heat: f64,
    pub wire_length: i32,
    pub light_capacity: i64,
    pub light_extraction: i64,
    pub motor_su: f64,
    pub motor_capacity: [i64; 3],
    pub motor_speed: [i32; 3],
    pub motor_stress: [f32; 3],
    pub extension_multiplier: [f32; 2],
    pub extension_capacity: [i64; 2],
    pub extension_step: [i32; 2],
    pub max_rods: usize,
    pub rod_heat: f64,
    pub rod_loss: f64,
    pub explosion_scale: f64,
    pub explosion_fire: bool,
    pub overheat_explosion: f64,
    pub geiger: bool,
    pub nausea: bool,
}
const MOTOR_CAPACITY: [StartupScalar<i32>; 3] = [
    release::BASIC_MOTOR_CAPACITY,
    release::ADVANCED_MOTOR_CAPACITY,
    release::REINFORCED_MOTOR_CAPACITY,
];

const MOTOR_SPEED: [StartupScalar<f64>; 3] = [
    release::BASIC_MOTOR_SPEED,
    release::ADVANCED_MOTOR_SPEED,
    release::REINFORCED_MOTOR_SPEED,
];

const MOTOR_STRESS: [StartupScalar<f64>; 3] = [
    release::BASIC_MOTOR_STRESS,
    release::ADVANCED_MOTOR_STRESS,
    release::REINFORCED_MOTOR_STRESS,
];

const EXTENSION_MULTIPLIER: [StartupScalar<f64>; 2] = [
    release::BASIC_MOTOR_EXTENSION_MULTIPLIER,
    release::ADVANCED_MOTOR_EXTENSION_MULTIPLIER,
];

const EXTENSION_CAPACITY: [StartupScalar<i32>; 2] = [
    release::BASIC_MOTOR_EXTENSION_EXTRA_CAPACITY,
    release::ADVANCED_MOTOR_EXTENSION_EXTRA_CAPACITY,
];

const EXTENSION_STEP: [StartupScalar<i32>; 2] = [
    release::BASIC_MOTOR_EXTENSION_SCROLL_STEP,
    release::ADVANCED_MOTOR_EXTENSION_SCROLL_STEP,
];

pub const DEFAULT: Settings = Settings {
    su_to_energy: release::SU_TO_ENERGY.default,
    max_coils: release::MAX_COILS.default as usize,
    conductivity: release::CONDUCTIVITY_MULTIPLIER.default,
    depth: release::MAX_PATHFINDING_DEPTH.default as u32,
    energiser_speed: release::ENERGISER_SPEED_MULTIPLIER.default,
    overheating: release::OVERHEATING_MULTIPLIER.default,
    pipe_loss: release::PASSIVE_PIPE_HEAT_LOSS.default,
    heater_heat: release::HEATER_REQUIRED_HEAT_MULTIPLIER.default,
    solar_heat: release::SOLAR_PANEL_HEAT_MULTIPLIER.default,
    wire_length: release::MAX_WIRE_LENGTH.default,
    light_capacity: release::STREET_LIGHT_CAPACITY.default as i64,
    light_extraction: release::STREET_LIGHT_LEVEL_EXTRACTION.default as i64,
    motor_su: release::MOTOR_SUMULTIPLIER.default,
    motor_capacity: [
        MOTOR_CAPACITY[0].default as i64,
        MOTOR_CAPACITY[1].default as i64,
        MOTOR_CAPACITY[2].default as i64,
    ],
    motor_speed: [
        MOTOR_SPEED[0].default as i32,
        MOTOR_SPEED[1].default as i32,
        MOTOR_SPEED[2].default as i32,
    ],
    motor_stress: [
        MOTOR_STRESS[0].default as f32,
        MOTOR_STRESS[1].default as f32,
        MOTOR_STRESS[2].default as f32,
    ],
    extension_multiplier: [
        EXTENSION_MULTIPLIER[0].default as f32,
        EXTENSION_MULTIPLIER[1].default as f32,
    ],
    extension_capacity: [
        EXTENSION_CAPACITY[0].default as i64,
        EXTENSION_CAPACITY[1].default as i64,
    ],
    extension_step: [EXTENSION_STEP[0].default, EXTENSION_STEP[1].default],
    max_rods: release::MAX_RODS_IN_DIRECTION.default as usize,
    rod_heat: release::NUCLEAR_REACTOR_ROD_HEAT.default,
    rod_loss: release::NUCLEAR_REACTOR_ROD_HEAT_LOSS.default,
    explosion_scale: release::RADIATION_DAMAGE_EXPLOSION_SCALE.default,
    explosion_fire: release::RADIATION_DAMAGE_EXPLOSION_FIRE.default,
    overheat_explosion: release::REACTOR_OVERHEAT_EXPLOSION_MULTIPLIER.default,
    geiger: release::GEIGER_COUNTER_SOUNDS.default,
    nausea: release::NAUSEA_INDUCING_RADIATION.default,
};
static SETTINGS: OnceLock<Settings> = OnceLock::new();
pub fn get() -> &'static Settings {
    SETTINGS.get().unwrap_or(&DEFAULT)
}

fn value<T>(root: &Value, option: StartupScalar<T>) -> Option<&Value> {
    option
        .section
        .iter()
        .try_fold(root, |table, &key| table.get(key))?
        .get(option.key)
}

fn integer(root: &Value, option: StartupScalar<i32>) -> i32 {
    value(root, option)
        .and_then(Value::as_integer)
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| {
            option
                .bounds
                .is_some_and(|(min, max)| (min..=max).contains(n))
        })
        .unwrap_or(option.default)
}

fn float(root: &Value, option: StartupScalar<f64>) -> f64 {
    value(root, option)
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        .filter(|n| {
            option
                .bounds
                .is_some_and(|(min, max)| (min..=max).contains(n))
        })
        .unwrap_or(option.default)
}

fn boolean(root: &Value, option: StartupScalar<bool>) -> bool {
    value(root, option)
        .and_then(Value::as_bool)
        .unwrap_or(option.default)
}

fn parse(root: &Value) -> Settings {
    Settings {
        su_to_energy: float(root, release::SU_TO_ENERGY),
        max_coils: integer(root, release::MAX_COILS) as usize,
        conductivity: float(root, release::CONDUCTIVITY_MULTIPLIER),
        depth: integer(root, release::MAX_PATHFINDING_DEPTH) as u32,
        energiser_speed: float(root, release::ENERGISER_SPEED_MULTIPLIER),
        overheating: float(root, release::OVERHEATING_MULTIPLIER),
        pipe_loss: float(root, release::PASSIVE_PIPE_HEAT_LOSS),
        heater_heat: float(root, release::HEATER_REQUIRED_HEAT_MULTIPLIER),
        solar_heat: float(root, release::SOLAR_PANEL_HEAT_MULTIPLIER),
        wire_length: integer(root, release::MAX_WIRE_LENGTH),
        light_capacity: i64::from(integer(root, release::STREET_LIGHT_CAPACITY)),
        light_extraction: i64::from(integer(root, release::STREET_LIGHT_LEVEL_EXTRACTION)),
        motor_su: float(root, release::MOTOR_SUMULTIPLIER),
        motor_capacity: MOTOR_CAPACITY.map(|option| i64::from(integer(root, option))),
        motor_speed: MOTOR_SPEED.map(|option| float(root, option) as i32),
        motor_stress: MOTOR_STRESS
            .map(|option| float(root, option).min(f64::from(f32::MAX)) as f32),
        extension_multiplier: EXTENSION_MULTIPLIER
            .map(|option| float(root, option).min(f64::from(f32::MAX)) as f32),
        extension_capacity: EXTENSION_CAPACITY.map(|option| i64::from(integer(root, option))),
        extension_step: EXTENSION_STEP.map(|option| integer(root, option)),
        max_rods: integer(root, release::MAX_RODS_IN_DIRECTION) as usize,
        rod_heat: float(root, release::NUCLEAR_REACTOR_ROD_HEAT),
        rod_loss: float(root, release::NUCLEAR_REACTOR_ROD_HEAT_LOSS),
        explosion_scale: float(root, release::RADIATION_DAMAGE_EXPLOSION_SCALE),
        explosion_fire: boolean(root, release::RADIATION_DAMAGE_EXPLOSION_FIRE),
        overheat_explosion: float(root, release::REACTOR_OVERHEAT_EXPLOSION_MULTIPLIER),
        geiger: boolean(root, release::GEIGER_COUNTER_SOUNDS),
        nausea: boolean(root, release::NAUSEA_INDUCING_RADIATION),
    }
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("server.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Value>(&text) {
                Ok(root) => parse(&root),
                Err(error) => {
                    moddedmc_api::warn(&format!("New Age: invalid {}: {error}", path.display()));
                    DEFAULT
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Err(error) = std::fs::write(&path, include_str!("../server-defaults.toml")) {
                    moddedmc_api::warn(&format!(
                        "New Age: cannot write {}: {error}",
                        path.display()
                    ));
                }
                DEFAULT
            }
            Err(error) => {
                moddedmc_api::warn(&format!("New Age: cannot read {}: {error}", path.display()));
                DEFAULT
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_sections_keep_tier_order_exact_names_and_native_numeric_types() {
        let root: Value = toml::from_str(
            r#"
maxCoils = 1
basicMotorCapacity = 99999
[Motors]
basicMotorCapacity = 22000
advancedMotorCapacity = 0
reinforcedMotorCapacity = 44000
basicMotorSpeed = 32.5
["Motor Extensions"]
advancedMotorExtensionExtraCapacity = 10000
[Reactor]
ReactorRodHeat = 45
nauseaInducingRadiation = false
"#,
        )
        .unwrap();
        let parsed = parse(&root);
        assert_eq!(parsed.max_coils, 1);
        assert_eq!(parsed.motor_capacity, [22_000, 64_000, 44_000]);
        assert_eq!(parsed.motor_speed, [32, 256, 256]);
        assert_eq!(parsed.extension_capacity, [64_000, 10_000]);
        assert_eq!(parsed.rod_heat.to_bits(), 45.0_f64.to_bits());
        assert!(!parsed.nausea);
    }

    #[test]
    fn generated_stress_conversion_keeps_finite_range_and_fallback() {
        for (toml, expected) in [
            ("", 0.029296875_f64),
            ("suToEnergy = 0", 0.0),
            ("suToEnergy = 0.03125", 0.03125),
            ("suToEnergy = 1.7976931348623157e308", f64::MAX),
            ("suToEnergy = -0.000001", 0.029296875),
            ("suToEnergy = inf", 0.029296875),
        ] {
            let root: Value = toml::from_str(toml).unwrap();
            assert_eq!(parse(&root).su_to_energy.to_bits(), expected.to_bits());
        }
    }
}
