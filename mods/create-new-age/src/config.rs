//! Native startup configuration using the exact release's server TOML keys.
use std::sync::OnceLock;
use toml::Table;

pub(crate) use crate::release_settings::StartupSettings as Settings;

pub(crate) const DEFAULT: Settings = Settings::DEFAULT;
static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub(crate) fn get() -> &'static Settings {
    SETTINGS.get().unwrap_or(&DEFAULT)
}

fn parse(root: &Table) -> Settings {
    Settings::read(root)
}

pub(crate) fn load() {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("server.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Table>(&text) {
                Ok(root) => parse(&root),
                Err(error) => {
                    moddedmc_api::warn(&format!("New Age: invalid {}: {error}", path.display()));
                    DEFAULT
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Err(error) =
                    std::fs::write(&path, crate::release_settings::STARTUP_DEFAULTS_TOML)
                {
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
    fn generated_first_boot_defaults_include_original_unused_option() {
        let shipped: Table = crate::release_settings::STARTUP_DEFAULTS_TOML
            .parse()
            .unwrap();
        assert_eq!(parse(&shipped), DEFAULT);
        assert_eq!(
            shipped
                .get("passiveHeatSourceMultiplier")
                .and_then(toml::Value::as_float),
            Some(1.0)
        );
    }

    #[test]
    fn generated_sections_keep_tier_order_exact_names_and_native_numeric_types() {
        let root: Table = toml::from_str(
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
            let root: Table = toml::from_str(toml).unwrap();
            assert_eq!(parse(&root).su_to_energy.to_bits(), expected.to_bits());
        }
    }
}
