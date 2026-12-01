//! Startup settings from the released 1.7.2 common configuration.
use std::sync::OnceLock;
use toml::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub fe_at_max_rpm: i32,
    pub max_stress: i32,
    pub motor_rpm_range: i32,
    pub motor_min_consumption: i32,
    pub motor_max_input: i32,
    pub motor_capacity: i32,
    pub pump_rpm_range: i32,
    pub pump_fe_at_max_rpm: i32,
    pub pump_max_input: i32,
    pub pump_capacity: i32,
    pub generator_max_output: i32,
    pub generator_capacity: i32,
    pub rolling_duration: i32,
    pub rolling_stress: i32,
    pub generator_efficiency: f64,
}
const DEFAULT: Settings = Settings {
    fe_at_max_rpm: 480,
    max_stress: 16384,
    motor_rpm_range: 256,
    motor_min_consumption: 8,
    motor_max_input: 5000,
    motor_capacity: 5000,
    pump_rpm_range: 256,
    pump_fe_at_max_rpm: 120,
    pump_max_input: 5000,
    pump_capacity: 5000,
    generator_max_output: 5000,
    generator_capacity: 5000,
    rolling_duration: 120,
    rolling_stress: 8,
    generator_efficiency: 0.75,
};
static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn get() -> &'static Settings {
    SETTINGS.get().unwrap_or(&DEFAULT)
}

fn integer(root: &Value, section: &str, key: &str, default: i32, min: i32, max: i32) -> i32 {
    root.get(section)
        .and_then(|v| v.get(key))
        .and_then(Value::as_integer)
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| (min..=max).contains(n))
        .unwrap_or(default)
}

fn parse(root: &Value) -> Settings {
    Settings {
        fe_at_max_rpm: integer(
            root,
            "general",
            "fe_at_max_rpm",
            DEFAULT.fe_at_max_rpm,
            0,
            i32::MAX,
        ),
        max_stress: integer(
            root,
            "general",
            "max_stress",
            DEFAULT.max_stress,
            0,
            i32::MAX,
        ),
        motor_rpm_range: integer(
            root,
            "electric_motor",
            "motor_rpm_range",
            DEFAULT.motor_rpm_range,
            1,
            i32::MAX,
        ),
        motor_min_consumption: integer(
            root,
            "electric_motor",
            "motor_min_consumption",
            DEFAULT.motor_min_consumption,
            0,
            i32::MAX,
        ),
        motor_max_input: integer(
            root,
            "electric_motor",
            "motor_max_input",
            DEFAULT.motor_max_input,
            0,
            i32::MAX,
        ),
        motor_capacity: integer(
            root,
            "electric_motor",
            "motor_capacity",
            DEFAULT.motor_capacity,
            0,
            i32::MAX,
        ),
        pump_rpm_range: integer(
            root,
            "electric_pump",
            "pump_rpm_range",
            DEFAULT.pump_rpm_range,
            1,
            i32::MAX,
        ),
        pump_fe_at_max_rpm: integer(
            root,
            "electric_pump",
            "pump_fe_at_max_rpm",
            DEFAULT.pump_fe_at_max_rpm,
            1,
            i32::MAX,
        ),
        pump_max_input: integer(
            root,
            "electric_pump",
            "pump_max_input",
            DEFAULT.pump_max_input,
            0,
            i32::MAX,
        ),
        pump_capacity: integer(
            root,
            "electric_pump",
            "pump_capacity",
            DEFAULT.pump_capacity,
            0,
            i32::MAX,
        ),
        generator_max_output: integer(
            root,
            "alternator",
            "generator_max_output",
            DEFAULT.generator_max_output,
            0,
            i32::MAX,
        ),
        generator_capacity: integer(
            root,
            "alternator",
            "generator_capacity",
            DEFAULT.generator_capacity,
            0,
            i32::MAX,
        ),
        rolling_duration: integer(
            root,
            "rolling_mill",
            "rolling_mill_processing_duration",
            DEFAULT.rolling_duration,
            0,
            i32::MAX,
        ),
        rolling_stress: integer(
            root,
            "rolling_mill",
            "rolling_mill_stress",
            DEFAULT.rolling_stress,
            0,
            1024,
        ),
        generator_efficiency: root
            .get("alternator")
            .and_then(|v| v.get("generator_efficiency"))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|n| (0.01..=1.0).contains(n))
            .unwrap_or(DEFAULT.generator_efficiency),
    }
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("createaddition-common.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Value>(&text) {
                Ok(root) => parse(&root),
                Err(error) => {
                    moddedmc_api::warn(&format!("Additions: invalid {}: {error}", path.display()));
                    DEFAULT
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Err(error) = std::fs::write(&path, include_str!("../common-defaults.toml")) {
                    moddedmc_api::warn(&format!(
                        "Additions: cannot write {}: {error}",
                        path.display()
                    ));
                }
                DEFAULT
            }
            Err(error) => {
                moddedmc_api::warn(&format!(
                    "Additions: cannot read {}: {error}",
                    path.display()
                ));
                DEFAULT
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_defaults_and_range_validation() {
        assert_eq!(
            parse(&toml::from_str(include_str!("../common-defaults.toml")).unwrap()),
            DEFAULT
        );
        let configured = parse(&toml::from_str("[general]\nfe_at_max_rpm = 960\nmax_stress = 8192\n[electric_motor]\nmotor_rpm_range = 64\nmotor_capacity = -1\n[electric_pump]\npump_capacity = 320\n[alternator]\ngenerator_efficiency = 0.5\n[rolling_mill]\nrolling_mill_stress = 1025").unwrap());
        assert_eq!(configured.fe_at_max_rpm, 960);
        assert_eq!(configured.max_stress, 8192);
        assert_eq!(configured.motor_rpm_range, 64);
        assert_eq!(configured.motor_capacity, 5000);
        assert_eq!(configured.pump_capacity, 320);
        assert_eq!(configured.generator_efficiency, 0.5);
        assert_eq!(configured.rolling_stress, 8);
    }
}
