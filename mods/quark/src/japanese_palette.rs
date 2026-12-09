//! JapanesePaletteModule's independent paper and bamboo groups (Quark 4.1-489).
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_physics::BlockPhysics,
    content::Content, resources,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    paper: bool,
    bamboo: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            paper: true,
            bamboo: true,
        }
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn parse(text: &str) -> Option<Settings> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut settings = Settings::default();
    for (key, value) in value.as_object()? {
        match key.as_str() {
            "enabled" => settings.enabled = value.as_bool()?,
            "enablePaperBlocks" => settings.paper = value.as_bool()?,
            "enableBambooMats" => settings.bamboo = value.as_bool()?,
            _ => return None,
        }
    }
    Some(settings)
}

fn load() -> Settings {
    match fs::read_to_string(moddedmc_api::data_dir().join("japanese-palette.json")) {
        Ok(text) => parse(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid japanese-palette.json; using release defaults");
            Settings::default()
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => Settings::default(),
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read japanese-palette.json: {err}; using release defaults"
            ));
            Settings::default()
        }
    }
}

pub(crate) fn require(content: Content, physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    resources::require()?.require_pack_item_filter()?;
    content.require_can_survive()?;
    content.require_state_shapes()?;
    physics.require_state_predicates()?;
    let _ = SETTINGS.set(load());
    Ok(())
}

pub(crate) fn paper_enabled() -> bool {
    SETTINGS.get().is_some_and(|s| s.enabled && s.paper)
}

pub(crate) fn bamboo_enabled() -> bool {
    SETTINGS.get().is_some_and(|s| s.enabled && s.bamboo)
}

pub(crate) fn disable_items(
    registry: &mut Registry<'_>,
    items: &[&str],
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for item in items {
        resources.disable_pack_item(registry, item)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_defaults_and_independent_switches() {
        assert_eq!(parse("{}"), Some(Settings::default()));
        assert_eq!(
            parse(r#"{"enablePaperBlocks":false}"#),
            Some(Settings {
                paper: false,
                ..Settings::default()
            })
        );
        assert_eq!(
            parse(r#"{"enableBambooMats":false}"#),
            Some(Settings {
                bamboo: false,
                ..Settings::default()
            })
        );
        assert_eq!(
            parse(r#"{"enabled":false}"#),
            Some(Settings {
                enabled: false,
                ..Settings::default()
            })
        );
        assert_eq!(parse(r#"{"enablePaperBlocks":1}"#), None);
    }
}
