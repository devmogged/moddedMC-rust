//! Quark 4.1-489 SpawnerReplacerModule, disabled by default.
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    sync::{LazyLock, OnceLock, PoisonError, RwLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    lifecycle, spawner_ticks,
    worldgen_block_entities::{self, BlockEntities},
};

#[derive(Debug, Default, PartialEq, Eq)]
struct Config {
    enabled: bool,
    // Last valid entry for an entity wins. The checked host edit rejects unknown
    // target types, so retain earlier candidates if a later one is unknown.
    replacements: BTreeMap<String, Vec<String>>,
}

static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(|| RwLock::new(Config::default()));
static BLOCK_ENTITIES: OnceLock<BlockEntities> = OnceLock::new();

fn resource_id(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let namespace = if namespace.is_empty() {
        "minecraft"
    } else {
        namespace
    };
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    if path.is_empty()
        || !namespace.bytes().all(valid)
        || !path.bytes().all(|c| valid(c) || c == b'/')
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut config = Self::default();
        for (key, value) in value.as_object()? {
            match key.as_str() {
                "enabled" => config.enabled = value.as_bool()?,
                "replaceMobs" => {
                    for pair in value.as_array()? {
                        let mut ids = pair.as_str()?.trim_end_matches(',').split(',');
                        let (Some(from), Some(to), None) = (ids.next(), ids.next(), ids.next())
                        else {
                            continue;
                        };
                        if let (Some(from), Some(to)) = (resource_id(from), resource_id(to)) {
                            config.replacements.entry(from).or_default().push(to);
                        }
                    }
                }
                _ => return None,
            }
        }
        Some(config)
    }

    fn load() -> Option<Self> {
        match fs::read_to_string(moddedmc_api::data_dir().join("spawner-replacer.json")) {
            Ok(text) => Self::parse(&text),
            Err(err) if err.kind() == ErrorKind::NotFound => Some(Self::default()),
            Err(err) => {
                moddedmc_api::error(&format!("quark: cannot read spawner-replacer.json: {err}"));
                None
            }
        }
    }
}

fn reload() -> bool {
    let Some(config) = Config::load() else {
        moddedmc_api::error("quark: invalid spawner-replacer.json; retaining previous settings");
        return false;
    };
    *CONFIG.write().unwrap_or_else(PoisonError::into_inner) = config;
    true
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    spawner_ticks::require()?;
    let _ = BLOCK_ENTITIES.set(worldgen_block_entities::require()?);
    lifecycle::require()?.require_config_reload()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // Invalid startup config leaves the release default (disabled) intact.
    reload();
    spawner_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .subscribe(reg, tick)?;
    lifecycle::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_config_reload(reg, reload)
}

fn tick(world: World<'_>, pos: Pos) {
    let config = CONFIG.read().unwrap_or_else(PoisonError::into_inner);
    if !config.enabled || config.replacements.is_empty() {
        return;
    }
    let api = *BLOCK_ENTITIES
        .get()
        .expect("spawner API required at startup");
    let Some(current) = api.spawner_target(world, pos) else {
        return;
    };
    if let Some(candidates) = config.replacements.get(&current) {
        for next in candidates.iter().rev() {
            if next == &current || api.replace_spawner_target(world, pos, &current, next) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_defaults_and_mapping_syntax() {
        assert_eq!(Config::parse("{}"), Some(Config::default()));
        let config = Config::parse(r#"{"enabled":true,"replaceMobs":["spider,minecraft:skeleton","minecraft:spider,quark:crab","bad", "pig, cow", "pig,fox,bat", "Pig,cow"]}"#).unwrap();
        assert!(config.enabled);
        assert_eq!(config.replacements.len(), 1);
        assert_eq!(
            config.replacements["minecraft:spider"],
            ["minecraft:skeleton", "quark:crab"]
        );
        assert!(Config::parse(r#"{"replaceMobs":[42]}"#).is_none());
    }
}
