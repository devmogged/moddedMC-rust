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
    pub tesla_input: i32,
    pub tesla_charge: i32,
    pub tesla_recipe_rate: i32,
    pub tesla_capacity: i32,
    pub tesla_discharge: i32,
    pub tesla_range: i32,
    pub tesla_mob_damage: i32,
    pub tesla_player_damage: i32,
    pub tesla_mob_effect: i32,
    pub tesla_player_effect: i32,
    pub tesla_cooldown: i32,
    pub amulet_rate: i32,
    pub capacitor_capacity: i32,
    pub capacitor_rate: i32,
    pub sandpaper_uses: i32,
    pub audio_enabled: bool,
    pub amulet_effect_enabled: bool,
    pub barbed_wire_damage: f64,
    pub burner_capacity: i32,
    pub burner_max_heat: i32,
    pub connector_network_internal_buffer: i32,
    pub small_connector_max_input: i32,
    pub small_connector_max_output: i32,
    pub small_connector_wire_length: i32,
    pub small_light_connector_consumption: i32,
    pub large_connector_max_input: i32,
    pub large_connector_max_output: i32,
    pub large_connector_wire_length: i32,
    pub connector_ignore_face_check: bool,
    pub connector_allow_passive_io: bool,
    pub accumulator_max_input: i32,
    pub accumulator_max_output: i32,
    pub accumulator_capacity: i32,
    pub accumulator_max_height: i32,
    pub accumulator_max_width: i32,
    pub pei_max_input: i32,
    pub pei_max_output: i32,
    #[allow(dead_code)] // Read only by the optional Create Aeronautics compatibility mixin.
    pub docking_connector_capacity: i32,
}
pub(crate) const DEFAULT: Settings = Settings {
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
    tesla_input: 10000,
    tesla_charge: 5000,
    tesla_recipe_rate: 2000,
    tesla_capacity: 40000,
    tesla_discharge: 1000,
    tesla_range: 3,
    tesla_mob_damage: 3,
    tesla_player_damage: 2,
    tesla_mob_effect: 20,
    tesla_player_effect: 20,
    tesla_cooldown: 20,
    amulet_rate: 2,
    capacitor_capacity: 5000,
    capacitor_rate: 500,
    sandpaper_uses: 1024,
    audio_enabled: true,
    amulet_effect_enabled: true,
    barbed_wire_damage: 2.0,
    burner_capacity: 1000,
    burner_max_heat: 10000,
    connector_network_internal_buffer: 80_000,
    small_connector_max_input: 1000,
    small_connector_max_output: 1000,
    small_connector_wire_length: 16,
    small_light_connector_consumption: 1,
    large_connector_max_input: 5000,
    large_connector_max_output: 5000,
    large_connector_wire_length: 32,
    connector_ignore_face_check: true,
    connector_allow_passive_io: true,
    accumulator_max_input: 5000,
    accumulator_max_output: 5000,
    accumulator_capacity: 2_000_000,
    accumulator_max_height: 5,
    accumulator_max_width: 3,
    pei_max_input: 5000,
    pei_max_output: 5000,
    docking_connector_capacity: 80_000,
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

pub(crate) fn parse(root: &Value) -> Settings {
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
        tesla_input: integer(
            root,
            "tesla_coil",
            "tesla_coil_max_input",
            DEFAULT.tesla_input,
            0,
            i32::MAX,
        ),
        tesla_charge: integer(
            root,
            "tesla_coil",
            "tesla_coil_charge_rate",
            DEFAULT.tesla_charge,
            0,
            i32::MAX,
        ),
        tesla_recipe_rate: integer(
            root,
            "tesla_coil",
            "tesla_coil_recipe_charge_rate",
            DEFAULT.tesla_recipe_rate,
            0,
            i32::MAX,
        ),
        tesla_capacity: integer(
            root,
            "tesla_coil",
            "tesla_coil_capacity",
            DEFAULT.tesla_capacity,
            0,
            i32::MAX,
        ),
        tesla_discharge: integer(
            root,
            "tesla_coil",
            "tesla_coil_hurt_energy_required",
            DEFAULT.tesla_discharge,
            0,
            i32::MAX,
        ),
        tesla_range: integer(
            root,
            "tesla_coil",
            "tesla_coil_hurt_range",
            DEFAULT.tesla_range,
            0,
            i32::MAX,
        ),
        tesla_mob_damage: integer(
            root,
            "tesla_coil",
            "tesla_coil_hurt_mob",
            DEFAULT.tesla_mob_damage,
            0,
            i32::MAX,
        ),
        tesla_player_damage: integer(
            root,
            "tesla_coil",
            "tesla_coil_hurt_player",
            DEFAULT.tesla_player_damage,
            0,
            i32::MAX,
        ),
        tesla_mob_effect: integer(
            root,
            "tesla_coil",
            "tesla_coil_effect_time_mob",
            DEFAULT.tesla_mob_effect,
            0,
            i32::MAX,
        ),
        tesla_player_effect: integer(
            root,
            "tesla_coil",
            "tesla_coil_effect_time_player",
            DEFAULT.tesla_player_effect,
            0,
            i32::MAX,
        ),
        tesla_cooldown: integer(
            root,
            "tesla_coil",
            "tesla_coil_fire_cooldown",
            DEFAULT.tesla_cooldown,
            0,
            i32::MAX,
        ),
        amulet_rate: integer(
            root,
            "misc",
            "electrum_amulet_charge_rate",
            DEFAULT.amulet_rate,
            0,
            i32::MAX,
        ),
        capacitor_capacity: integer(
            root,
            "misc",
            "capacitor_capacity",
            DEFAULT.capacitor_capacity,
            1,
            i32::MAX,
        ),
        capacitor_rate: integer(
            root,
            "misc",
            "capacitor_charge_rate",
            DEFAULT.capacitor_rate,
            1,
            i32::MAX,
        ),
        sandpaper_uses: integer(
            root,
            "misc",
            "diamond_grit_sandpaper_uses",
            DEFAULT.sandpaper_uses,
            3,
            i32::MAX,
        ),
        audio_enabled: root
            .get("general")
            .and_then(|v| v.get("audio_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(DEFAULT.audio_enabled),
        amulet_effect_enabled: root
            .get("misc")
            .and_then(|v| v.get("amulet_effect_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(DEFAULT.amulet_effect_enabled),
        barbed_wire_damage: root
            .get("misc")
            .and_then(|v| v.get("barbed_wire_damage"))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|n| (0.0..=f64::from(f32::MAX)).contains(n))
            .unwrap_or(DEFAULT.barbed_wire_damage),
        burner_capacity: integer(
            root,
            "liquid_blaze_burner",
            "liquid_blaze_burner_max_liquid_capacity",
            DEFAULT.burner_capacity,
            100,
            i32::MAX,
        ),
        burner_max_heat: integer(
            root,
            "liquid_blaze_burner",
            "liquid_blaze_burner_max_heat_capacity",
            DEFAULT.burner_max_heat,
            0,
            i32::MAX,
        ),
        connector_network_internal_buffer: integer(
            root,
            "wires",
            "connector_network_internal_buffer",
            DEFAULT.connector_network_internal_buffer,
            80_000,
            i32::MAX,
        ),
        small_connector_max_input: integer(
            root,
            "wires",
            "small_connector_max_input",
            DEFAULT.small_connector_max_input,
            0,
            i32::MAX,
        ),
        small_connector_max_output: integer(
            root,
            "wires",
            "small_connector_max_output",
            DEFAULT.small_connector_max_output,
            0,
            i32::MAX,
        ),
        small_connector_wire_length: integer(
            root,
            "wires",
            "small_connector_wire_length",
            DEFAULT.small_connector_wire_length,
            0,
            256,
        ),
        small_light_connector_consumption: integer(
            root,
            "wires",
            "small_light_connector_consumption",
            DEFAULT.small_light_connector_consumption,
            0,
            i32::MAX,
        ),
        large_connector_max_input: integer(
            root,
            "wires",
            "large_connector_max_input",
            DEFAULT.large_connector_max_input,
            0,
            i32::MAX,
        ),
        large_connector_max_output: integer(
            root,
            "wires",
            "large_connector_max_output",
            DEFAULT.large_connector_max_output,
            0,
            i32::MAX,
        ),
        large_connector_wire_length: integer(
            root,
            "wires",
            "large_connector_wire_length",
            DEFAULT.large_connector_wire_length,
            0,
            256,
        ),
        connector_ignore_face_check: root
            .get("wires")
            .and_then(|v| v.get("connector_ignore_face_check"))
            .and_then(Value::as_bool)
            .unwrap_or(DEFAULT.connector_ignore_face_check),
        connector_allow_passive_io: root
            .get("wires")
            .and_then(|v| v.get("connector_allow_passive_io"))
            .and_then(Value::as_bool)
            .unwrap_or(DEFAULT.connector_allow_passive_io),
        accumulator_max_input: integer(
            root,
            "accumulator",
            "accumulator_max_input",
            DEFAULT.accumulator_max_input,
            0,
            i32::MAX,
        ),
        accumulator_max_output: integer(
            root,
            "accumulator",
            "accumulator_max_output",
            DEFAULT.accumulator_max_output,
            0,
            i32::MAX,
        ),
        accumulator_capacity: integer(
            root,
            "accumulator",
            "accumulator_capacity",
            DEFAULT.accumulator_capacity,
            0,
            i32::MAX,
        ),
        accumulator_max_height: integer(
            root,
            "accumulator",
            "accumulator_max_height",
            DEFAULT.accumulator_max_height,
            1,
            8,
        ),
        accumulator_max_width: integer(
            root,
            "accumulator",
            "accumulator_max_width",
            DEFAULT.accumulator_max_width,
            1,
            8,
        ),
        pei_max_input: integer(
            root,
            "portable_energy_interface",
            "pei_max_input",
            DEFAULT.pei_max_input,
            0,
            i32::MAX,
        ),
        pei_max_output: integer(
            root,
            "portable_energy_interface",
            "pei_max_output",
            DEFAULT.pei_max_output,
            0,
            i32::MAX,
        ),
        docking_connector_capacity: integer(
            root,
            "compatibility",
            "docking_connector_capacity",
            DEFAULT.docking_connector_capacity,
            1,
            i32::MAX,
        ),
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

    #[test]
    fn charging_fixture_and_invalid_values() {
        let configured = parse(
            &toml::from_str(include_str!(
                "../../../tests/fixtures/createaddition-charge-config/createaddition-common.toml"
            ))
            .unwrap(),
        );
        assert_eq!(configured.tesla_input, 400);
        assert_eq!(configured.tesla_charge, 75);
        assert_eq!(configured.tesla_recipe_rate, 100);
        assert_eq!(configured.tesla_capacity, 10000);
        assert_eq!(configured.tesla_discharge, 750);
        assert_eq!(configured.tesla_range, 1);
        assert_eq!(configured.tesla_mob_damage, 5);
        assert_eq!(configured.tesla_player_damage, 4);
        assert_eq!(configured.tesla_mob_effect, 40);
        assert_eq!(configured.tesla_player_effect, 30);
        assert_eq!(configured.tesla_cooldown, 10);
        assert_eq!(configured.capacitor_capacity, 1800);
        assert_eq!(configured.capacitor_rate, 125);
        assert_eq!(configured.amulet_rate, 1);
        assert_eq!(configured.sandpaper_uses, 8);
        assert_eq!(configured.barbed_wire_damage, 4.0);
        assert!(!configured.amulet_effect_enabled);
        assert!(!configured.audio_enabled);
        let invalid = parse(&toml::from_str("[tesla_coil]\ntesla_coil_capacity = -1\n[misc]\ncapacitor_capacity = 0\ndiamond_grit_sandpaper_uses = 2\nbarbed_wire_damage = -1.0").unwrap());
        assert_eq!(invalid, DEFAULT);
    }

    #[test]
    fn liquid_burner_fixture_and_invalid_values() {
        let configured = parse(
            &toml::from_str(include_str!(
                "../../../tests/fixtures/createaddition-burner-config/createaddition-common.toml"
            ))
            .unwrap(),
        );
        assert_eq!(configured.burner_capacity, 2500);
        assert_eq!(configured.burner_max_heat, 0);
        let positive_heat = parse(
            &toml::from_str("[liquid_blaze_burner]\nliquid_blaze_burner_max_heat_capacity = 4000")
                .unwrap(),
        );
        assert_eq!(positive_heat.burner_max_heat, 4000);

        let invalid = parse(
            &toml::from_str(
                "[liquid_blaze_burner]\nliquid_blaze_burner_max_liquid_capacity = 99\nliquid_blaze_burner_max_heat_capacity = -1",
            )
            .unwrap(),
        );
        assert_eq!(invalid.burner_capacity, DEFAULT.burner_capacity);
        assert_eq!(invalid.burner_max_heat, DEFAULT.burner_max_heat);
    }

    #[test]
    fn network_and_storage_fixture_and_invalid_values() {
        let configured = parse(
            &toml::from_str(include_str!(
                "../../../tests/fixtures/createaddition-network-config/createaddition-common.toml"
            ))
            .unwrap(),
        );
        assert_eq!(configured.connector_network_internal_buffer, 160_000);
        assert_eq!(configured.small_connector_max_input, 250);
        assert_eq!(configured.small_connector_max_output, 350);
        assert_eq!(configured.small_connector_wire_length, 24);
        assert_eq!(configured.small_light_connector_consumption, 4);
        assert_eq!(configured.large_connector_max_input, 6000);
        assert_eq!(configured.large_connector_max_output, 7000);
        assert_eq!(configured.large_connector_wire_length, 48);
        assert!(!configured.connector_ignore_face_check);
        assert!(!configured.connector_allow_passive_io);
        assert_eq!(configured.accumulator_max_input, 200);
        assert_eq!(configured.accumulator_max_output, 300);
        assert_eq!(configured.accumulator_capacity, 100_000);
        assert_eq!(configured.accumulator_max_height, 4);
        assert_eq!(configured.accumulator_max_width, 2);
        assert_eq!(configured.pei_max_input, 400);
        assert_eq!(configured.pei_max_output, 500);
        assert_eq!(configured.docking_connector_capacity, 90_000);

        let invalid = parse(
            &toml::from_str(
                "[wires]\nconnector_network_internal_buffer = 79999\nsmall_connector_wire_length = 257\n[accumulator]\naccumulator_max_height = 9\naccumulator_max_width = 0\n[portable_energy_interface]\npei_max_input = -1\n[compatibility]\ndocking_connector_capacity = 0",
            )
            .unwrap(),
        );
        assert_eq!(
            invalid.connector_network_internal_buffer,
            DEFAULT.connector_network_internal_buffer
        );
        assert_eq!(
            invalid.small_connector_wire_length,
            DEFAULT.small_connector_wire_length
        );
        assert_eq!(
            invalid.accumulator_max_height,
            DEFAULT.accumulator_max_height
        );
        assert_eq!(invalid.accumulator_max_width, DEFAULT.accumulator_max_width);
        assert_eq!(invalid.pei_max_input, DEFAULT.pei_max_input);
        assert_eq!(
            invalid.docking_connector_capacity,
            DEFAULT.docking_connector_capacity
        );
    }
}
