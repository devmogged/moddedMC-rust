//! Startup settings from the released 1.7.2 common configuration.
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
                if let Err(error) =
                    std::fs::write(&path, crate::release_settings::STARTUP_DEFAULTS_TOML)
                {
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
        let shipped: Table =
            toml::from_str(crate::release_settings::STARTUP_DEFAULTS_TOML).unwrap();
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
