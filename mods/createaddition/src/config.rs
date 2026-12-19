//! Startup settings from the released 1.7.2 common configuration.
use std::sync::OnceLock;
use toml::Table;

use crate::release_settings as release;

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
    fe_at_max_rpm: release::FE_RPM.default,
    max_stress: release::MAX_STRESS.default,
    motor_rpm_range: release::ELECTRIC_MOTOR_RPM_RANGE.default,
    motor_min_consumption: release::ELECTRIC_MOTOR_MINIMUM_CONSUMPTION.default,
    motor_max_input: release::ELECTRIC_MOTOR_MAX_INPUT.default,
    motor_capacity: release::ELECTRIC_MOTOR_CAPACITY.default,
    pump_rpm_range: release::ELECTRIC_PUMP_RPM_RANGE.default,
    pump_fe_at_max_rpm: release::ELECTRIC_PUMP_FE_RPM.default,
    pump_max_input: release::ELECTRIC_PUMP_MAX_INPUT.default,
    pump_capacity: release::ELECTRIC_PUMP_CAPACITY.default,
    generator_max_output: release::ALTERNATOR_MAX_OUTPUT.default,
    generator_capacity: release::ALTERNATOR_CAPACITY.default,
    rolling_duration: release::ROLLING_MILL_PROCESSING_DURATION.default,
    rolling_stress: release::ROLLING_MILL_STRESS.default,
    generator_efficiency: release::ALTERNATOR_EFFICIENCY.default,
    tesla_input: release::TESLA_COIL_MAX_INPUT.default,
    tesla_charge: release::TESLA_COIL_CHARGE_RATE.default,
    tesla_recipe_rate: release::TESLA_COIL_RECIPE_CHARGE_RATE.default,
    tesla_capacity: release::TESLA_COIL_CAPACITY.default,
    tesla_discharge: release::TESLA_COIL_HURT_ENERGY_REQUIRED.default,
    tesla_range: release::TESLA_COIL_HURT_RANGE.default,
    tesla_mob_damage: release::TESLA_COIL_HURT_DMG_MOB.default,
    tesla_player_damage: release::TESLA_COIL_HURT_DMG_PLAYER.default,
    tesla_mob_effect: release::TESLA_COIL_HURT_EFFECT_TIME_MOB.default,
    tesla_player_effect: release::TESLA_COIL_HURT_EFFECT_TIME_PLAYER.default,
    tesla_cooldown: release::TESLA_COIL_HURT_FIRE_COOLDOWN.default,
    amulet_rate: release::ELECTRUM_AMULET_CHARGE_RATE.default,
    capacitor_capacity: release::CAPACITOR_CAPACITY.default,
    capacitor_rate: release::CAPACITOR_CHARGE_RATE.default,
    sandpaper_uses: release::DIAMOND_GRIT_SANDPAPER_USES.default,
    audio_enabled: release::AUDIO_ENABLED.default,
    amulet_effect_enabled: release::AMULET_EFFECT_ENABLED.default,
    barbed_wire_damage: release::BARBED_WIRE_DAMAGE.default,
    burner_capacity: release::LIQUID_BLAZE_BURNER_MAX_LIQUID_CAPACITY.default,
    burner_max_heat: release::LIQUID_BLAZE_BURNER_MAX_HEAT_CAPACITY.default,
    connector_network_internal_buffer: release::CONNECTOR_NETWORK_INTERNAL_BUFFER.default,
    small_connector_max_input: release::SMALL_CONNECTOR_MAX_INPUT.default,
    small_connector_max_output: release::SMALL_CONNECTOR_MAX_OUTPUT.default,
    small_connector_wire_length: release::SMALL_CONNECTOR_MAX_LENGTH.default,
    small_light_connector_consumption: release::SMALL_LIGHT_CONNECTOR_CONSUMPTION.default,
    large_connector_max_input: release::LARGE_CONNECTOR_MAX_INPUT.default,
    large_connector_max_output: release::LARGE_CONNECTOR_MAX_OUTPUT.default,
    large_connector_wire_length: release::LARGE_CONNECTOR_MAX_LENGTH.default,
    connector_ignore_face_check: release::CONNECTOR_IGNORE_FACE_CHECK.default,
    connector_allow_passive_io: release::CONNECTOR_ALLOW_PASSIVE_IO.default,
    accumulator_max_input: release::ACCUMULATOR_MAX_INPUT.default,
    accumulator_max_output: release::ACCUMULATOR_MAX_OUTPUT.default,
    accumulator_capacity: release::ACCUMULATOR_CAPACITY.default,
    accumulator_max_height: release::ACCUMULATOR_MAX_HEIGHT.default,
    accumulator_max_width: release::ACCUMULATOR_MAX_WIDTH.default,
    pei_max_input: release::PEI_MAX_INPUT.default,
    pei_max_output: release::PEI_MAX_OUTPUT.default,
    docking_connector_capacity: release::DOCKING_CONNECTOR_CAPACITY.default,
};
static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn get() -> &'static Settings {
    SETTINGS.get().unwrap_or(&DEFAULT)
}

pub(crate) fn parse(root: &Table) -> Settings {
    Settings {
        fe_at_max_rpm: release::FE_RPM.or_default(root),
        max_stress: release::MAX_STRESS.or_default(root),
        motor_rpm_range: release::ELECTRIC_MOTOR_RPM_RANGE.or_default(root),
        motor_min_consumption: release::ELECTRIC_MOTOR_MINIMUM_CONSUMPTION.or_default(root),
        motor_max_input: release::ELECTRIC_MOTOR_MAX_INPUT.or_default(root),
        motor_capacity: release::ELECTRIC_MOTOR_CAPACITY.or_default(root),
        pump_rpm_range: release::ELECTRIC_PUMP_RPM_RANGE.or_default(root),
        pump_fe_at_max_rpm: release::ELECTRIC_PUMP_FE_RPM.or_default(root),
        pump_max_input: release::ELECTRIC_PUMP_MAX_INPUT.or_default(root),
        pump_capacity: release::ELECTRIC_PUMP_CAPACITY.or_default(root),
        generator_max_output: release::ALTERNATOR_MAX_OUTPUT.or_default(root),
        generator_capacity: release::ALTERNATOR_CAPACITY.or_default(root),
        rolling_duration: release::ROLLING_MILL_PROCESSING_DURATION.or_default(root),
        rolling_stress: release::ROLLING_MILL_STRESS.or_default(root),
        generator_efficiency: release::ALTERNATOR_EFFICIENCY.or_default(root),
        tesla_input: release::TESLA_COIL_MAX_INPUT.or_default(root),
        tesla_charge: release::TESLA_COIL_CHARGE_RATE.or_default(root),
        tesla_recipe_rate: release::TESLA_COIL_RECIPE_CHARGE_RATE.or_default(root),
        tesla_capacity: release::TESLA_COIL_CAPACITY.or_default(root),
        tesla_discharge: release::TESLA_COIL_HURT_ENERGY_REQUIRED.or_default(root),
        tesla_range: release::TESLA_COIL_HURT_RANGE.or_default(root),
        tesla_mob_damage: release::TESLA_COIL_HURT_DMG_MOB.or_default(root),
        tesla_player_damage: release::TESLA_COIL_HURT_DMG_PLAYER.or_default(root),
        tesla_mob_effect: release::TESLA_COIL_HURT_EFFECT_TIME_MOB.or_default(root),
        tesla_player_effect: release::TESLA_COIL_HURT_EFFECT_TIME_PLAYER.or_default(root),
        tesla_cooldown: release::TESLA_COIL_HURT_FIRE_COOLDOWN.or_default(root),
        amulet_rate: release::ELECTRUM_AMULET_CHARGE_RATE.or_default(root),
        capacitor_capacity: release::CAPACITOR_CAPACITY.or_default(root),
        capacitor_rate: release::CAPACITOR_CHARGE_RATE.or_default(root),
        sandpaper_uses: release::DIAMOND_GRIT_SANDPAPER_USES.or_default(root),
        audio_enabled: release::AUDIO_ENABLED.or_default(root),
        amulet_effect_enabled: release::AMULET_EFFECT_ENABLED.or_default(root),
        barbed_wire_damage: release::BARBED_WIRE_DAMAGE.or_default(root),
        burner_capacity: release::LIQUID_BLAZE_BURNER_MAX_LIQUID_CAPACITY.or_default(root),
        burner_max_heat: release::LIQUID_BLAZE_BURNER_MAX_HEAT_CAPACITY.or_default(root),
        connector_network_internal_buffer: release::CONNECTOR_NETWORK_INTERNAL_BUFFER
            .or_default(root),
        small_connector_max_input: release::SMALL_CONNECTOR_MAX_INPUT.or_default(root),
        small_connector_max_output: release::SMALL_CONNECTOR_MAX_OUTPUT.or_default(root),
        small_connector_wire_length: release::SMALL_CONNECTOR_MAX_LENGTH.or_default(root),
        small_light_connector_consumption: release::SMALL_LIGHT_CONNECTOR_CONSUMPTION
            .or_default(root),
        large_connector_max_input: release::LARGE_CONNECTOR_MAX_INPUT.or_default(root),
        large_connector_max_output: release::LARGE_CONNECTOR_MAX_OUTPUT.or_default(root),
        large_connector_wire_length: release::LARGE_CONNECTOR_MAX_LENGTH.or_default(root),
        connector_ignore_face_check: release::CONNECTOR_IGNORE_FACE_CHECK.or_default(root),
        connector_allow_passive_io: release::CONNECTOR_ALLOW_PASSIVE_IO.or_default(root),
        accumulator_max_input: release::ACCUMULATOR_MAX_INPUT.or_default(root),
        accumulator_max_output: release::ACCUMULATOR_MAX_OUTPUT.or_default(root),
        accumulator_capacity: release::ACCUMULATOR_CAPACITY.or_default(root),
        accumulator_max_height: release::ACCUMULATOR_MAX_HEIGHT.or_default(root),
        accumulator_max_width: release::ACCUMULATOR_MAX_WIDTH.or_default(root),
        pei_max_input: release::PEI_MAX_INPUT.or_default(root),
        pei_max_output: release::PEI_MAX_OUTPUT.or_default(root),
        docking_connector_capacity: release::DOCKING_CONNECTOR_CAPACITY.or_default(root),
    }
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("createaddition-common.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Table>(&text) {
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
    fn installed_defaults_and_overrides_use_the_same_machine_bindings() {
        let shipped: Table = toml::from_str(include_str!("../common-defaults.toml")).unwrap();
        assert_eq!(parse(&shipped), DEFAULT);
        let configured: Table = toml::from_str(
            "[electric_motor]\nmotor_rpm_range = 64\nmotor_capacity = -1\n\
             [wires]\nconnector_allow_passive_io = false\nlarge_connector_wire_length = 257\n",
        )
        .unwrap();
        let parsed = parse(&configured);
        assert_eq!(parsed.motor_rpm_range, 64);
        assert_eq!(parsed.motor_capacity, 5000);
        assert_eq!(parsed.large_connector_wire_length, 32);
        assert!(!parsed.connector_allow_passive_io);
    }

    #[test]
    fn generated_alternator_efficiency_keeps_both_endpoints_and_fallback() {
        for (toml, expected) in [
            ("", 0.75_f64),
            ("[alternator]\ngenerator_efficiency = 0.01", 0.01),
            ("[alternator]\ngenerator_efficiency = 1", 1.0),
            ("[alternator]\ngenerator_efficiency = 0.5", 0.5),
            ("[alternator]\ngenerator_efficiency = 0.009", 0.75),
            ("[alternator]\ngenerator_efficiency = 1.001", 0.75),
            ("[alternator]\ngenerator_efficiency = nan", 0.75),
        ] {
            let root: Table = toml::from_str(toml).unwrap();
            assert_eq!(
                parse(&root).generator_efficiency.to_bits(),
                expected.to_bits()
            );
        }
    }
}
