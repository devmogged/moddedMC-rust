use std::{fs, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    worldgen_configured_features::{self, PlacementFilters},
};
use serde::Deserialize;

static FILTERS: OnceLock<PlacementFilters> = OnceLock::new();
const DEFAULT_CONFIG: &str = "[worldgen]\ndisableWorldGen = false\n";

#[derive(Default, Deserialize)]
#[serde(default)]
struct CommonConfig {
    worldgen: WorldgenConfig,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WorldgenConfig {
    disable_world_gen: bool,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = FILTERS.set(worldgen_configured_features::require_placement_filters()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let filters = FILTERS.get().ok_or(RegistrationError::InvalidDefinition)?;
    filters.register(
        registry,
        "create:config_filter",
        !load().worldgen.disable_world_gen,
    )
}

fn load() -> CommonConfig {
    let path = moddedmc_api::data_dir().join("common.toml");
    match fs::read_to_string(&path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(config) => return config,
            Err(error) => {
                moddedmc_api::warn(&format!("Create: invalid {}: {error}", path.display()))
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Err(error) = fs::write(&path, DEFAULT_CONFIG) {
                moddedmc_api::warn(&format!("Create: cannot write {}: {error}", path.display()));
            }
        }
        Err(error) => {
            moddedmc_api::warn(&format!("Create: cannot read {}: {error}", path.display()))
        }
    }
    CommonConfig::default()
}
