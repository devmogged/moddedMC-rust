//! Settings from the pinned 26.1.2-1.13.2 ConfigRegistry general table.

use moddedmc_api::{Pos, content::Content};
use std::sync::OnceLock;

use crate::release_settings::{self as release, StartupScalar};

pub(crate) const DEFAULT_IO_TICKS: u64 = release::IO_DEFAULT_SPEED.default as u64;

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Settings {
    pub drawer_poll: i64,
    pub exchange_buffer: u32,
    pub io_ticks: u64,
    pub remote_threshold: i64,
    pub chunk_refresh: i64,
    pub recipe_max_alternatives: usize,
    excluded_blocks: Option<Vec<String>>,
    facades_enabled: bool,
    stone_facade_allowed: bool,
}

const DEFAULT: Settings = Settings {
    drawer_poll: release::DRAWER_POLL_INTERVAL.default,
    exchange_buffer: release::EXCHANGEBUFFER.default as u32,
    io_ticks: DEFAULT_IO_TICKS,
    remote_threshold: release::ITEMRANGE.default,
    chunk_refresh: release::CHUNKLOADER_REFRESH_TICKS.default,
    recipe_max_alternatives: release::RECIPEMAXTAGS.default as usize,
    excluded_blocks: None,
    facades_enabled: true,
    // The released default facade deny list does not match minecraft:stone.
    stone_facade_allowed: true,
};

static ACTIVE: OnceLock<Settings> = OnceLock::new();

pub(crate) fn active() -> &'static Settings {
    ACTIVE.get().unwrap_or(&DEFAULT)
}

pub(crate) fn load() {
    ACTIVE.get_or_init(|| {
        let file = moddedmc_api::data_dir().join("server.toml");
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return DEFAULT,
            Err(_) => {
                moddedmc_api::warn("storagenetwork: cannot read server.toml; using defaults");
                return DEFAULT;
            }
        };
        let Ok(root) = toml::from_str::<toml::Table>(&text) else {
            moddedmc_api::warn("storagenetwork: invalid server.toml; using defaults");
            return DEFAULT;
        };
        let (settings, invalid) = parse(&root);
        for key in invalid {
            moddedmc_api::warn(&format!(
                "storagenetwork: invalid {key} in server.toml; using its default"
            ));
        }
        settings
    });
}

fn parse(root: &toml::Table) -> (Settings, Vec<&'static str>) {
    let [section] = release::IO_DEFAULT_SPEED.section else {
        return (DEFAULT, vec!["storagenetwork table"]);
    };
    let Some(value) = root.get(*section) else {
        return (DEFAULT, Vec::new());
    };
    let Some(general) = value.as_table() else {
        return (DEFAULT, vec!["storagenetwork table"]);
    };
    let mut invalid = Vec::new();
    let mut read = |option: StartupScalar<i64>| {
        option.read(root).unwrap_or_else(|key| {
            invalid.push(key);
            option.default
        })
    };
    let mut settings = Settings {
        drawer_poll: read(release::DRAWER_POLL_INTERVAL),
        exchange_buffer: read(release::EXCHANGEBUFFER) as u32,
        io_ticks: read(release::IO_DEFAULT_SPEED) as u64,
        remote_threshold: read(release::ITEMRANGE),
        chunk_refresh: read(release::CHUNKLOADER_REFRESH_TICKS),
        recipe_max_alternatives: read(release::RECIPEMAXTAGS) as usize,
        excluded_blocks: general.get("NotallowedBlocks").and_then(|value| {
            let parsed: Option<Vec<String>> = value.as_array().and_then(|entries| {
                entries
                    .iter()
                    .map(|entry| entry.as_str().map(str::to_owned))
                    .collect()
            });
            if parsed.is_none() {
                invalid.push("NotallowedBlocks");
            }
            parsed
        }),
        ..DEFAULT
    };
    if let Some(value) = general.get("facades") {
        if let Some(facades) = value.as_table() {
            if let Some(enabled) = facades.get("enabled") {
                if let Some(enabled) = enabled.as_bool() {
                    settings.facades_enabled = enabled;
                } else {
                    invalid.push("facades.enabled");
                }
            }
            if let Some(entries) = facades.get("itemsNotAllowed") {
                let parsed: Option<Vec<&str>> = entries.as_array().and_then(|entries| {
                    entries.iter().map(toml::Value::as_str).collect()
                });
                if let Some(entries) = parsed {
                    settings.stone_facade_allowed = !facade_excludes_stone(&entries);
                } else {
                    invalid.push("facades.itemsNotAllowed");
                }
            }
        } else {
            invalid.push("facades table");
        }
    }
    (settings, invalid)
}

// FLib StringParseUtil.isInList(list, identifier, true): exact namespace
// entries match; otherwise strip '*' from the path and test substring in the
// same namespace. Java split discards trailing empty fields and a malformed
// list entry ends the search. Only Stone is supported as a facade here.
fn facade_excludes_stone(entries: &[&str]) -> bool {
    for entry in entries {
        if entry.is_empty() {
            continue;
        }
        if *entry == "minecraft" {
            return true;
        }
        let mut parts: Vec<_> = entry.split(':').collect();
        while parts.last() == Some(&"") {
            parts.pop();
        }
        if parts.len() <= 1 {
            return false;
        }
        let pattern = parts[1].replace('*', "");
        if parts[0] == "minecraft" && "stone".contains(pattern.as_str()) {
            return true;
        }
    }
    false
}

pub(crate) fn facades_enabled() -> bool {
    active().facades_enabled
}

pub(crate) fn allows_stone_facade() -> bool {
    active().stone_facade_allowed
}

/// A denied block is not an inventory, following ConfigRegistry.isTargetAllowed.
/// This list uses exact names, unlike the separate facade wildcard rules.
fn allows_target_id(settings: &Settings, id: &str) -> bool {
    id != "minecraft:air"
        && settings.excluded_blocks.as_ref().map_or(
            !crate::release_startup_id_lists::EXCLUDED_BLOCKS.contains(&id),
            |excluded| !excluded.iter().any(|entry| entry == id),
        )
}

pub(crate) fn allows_target(content: Content, state: u32) -> bool {
    content.describe_state(state).is_some_and(|selector| {
        let id = selector
            .split_once('[')
            .map_or(selector.as_str(), |(id, _)| id);
        allows_target_id(active(), id)
    })
}

/// Both the Receiver registration index and retained cable/Receiver leases
/// use the released world-clock cadence for routine refresh.
pub(crate) fn chunk_refresh_due(clock: Option<i64>, tick: u64) -> bool {
    let interval = active().chunk_refresh;
    clock
        .unwrap_or((tick % interval as u64) as i64)
        .rem_euclid(interval)
        == 0
}

/// ItemRemote compares the squared distance to the center of the bound
/// Root directly with the setting, not with the setting squared. It uses
/// the same coordinate comparison for targets in another dimension.
pub(crate) fn in_remote_range(feet: [f64; 3], root: Pos, threshold: i64) -> bool {
    if threshold == -1 {
        return true;
    }
    let center = [root.x, root.y, root.z].map(|n| f64::from(n) + 0.5);
    let squared = feet
        .into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>();
    squared < threshold as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_settings_use_the_general_table_and_validate_each_field() {
        let cases = [
            ("", DEFAULT, &[][..]),
            (
                "storagenetwork = false",
                DEFAULT,
                &["storagenetwork table"][..],
            ),
            (
                "[storagenetwork]\ndrawerPollInterval = 1\nexchangeBufferSize = 5000\nioDefaultSpeed = 4096\nremoteMaxRange = 8388607",
                Settings {
                    drawer_poll: 1,
                    exchange_buffer: 5000,
                    io_ticks: 4096,
                    remote_threshold: 8_388_607,
                    ..DEFAULT
                },
                &[],
            ),
            (
                "[storagenetwork]\ndrawerPollInterval = 4096\nexchangeBufferSize = 1\nioDefaultSpeed = 1\nremoteMaxRange = 0",
                Settings {
                    drawer_poll: 4096,
                    exchange_buffer: 1,
                    io_ticks: 1,
                    remote_threshold: 0,
                    ..DEFAULT
                },
                &[],
            ),
            (
                "[storagenetwork]\ndrawerPollInterval = -1\nexchangeBufferSize = 5001\nioDefaultSpeed = '12'\nremoteMaxRange = 32",
                Settings {
                    remote_threshold: 32,
                    ..DEFAULT
                },
                &["drawerPollInterval", "exchangeBufferSize", "ioDefaultSpeed"],
            ),
            (
                "[storagenetwork]\ndrawerPollInterval = 4097\nexchangeBufferSize = 0\nioDefaultSpeed = 0\nremoteMaxRange = -2",
                DEFAULT,
                &[
                    "drawerPollInterval",
                    "exchangeBufferSize",
                    "ioDefaultSpeed",
                    "remoteMaxRange",
                ],
            ),
        ];
        for (source, expected, invalid) in cases {
            let root = toml::from_str::<toml::Table>(source).unwrap();
            let actual = parse(&root);
            assert_eq!(actual.0, expected, "{source}");
            assert_eq!(actual.1, invalid, "{source}");
        }
    }

    #[test]
    fn connection_and_ticket_settings_use_released_limits_and_exact_names() {
        let parse_text = |source| parse(&toml::from_str::<toml::Table>(source).unwrap());
        let (defaults, errors) = parse_text("");
        assert!(errors.is_empty());
        assert_eq!(defaults.chunk_refresh, 20);
        assert!(!allows_target_id(&defaults, "extrautils2:playerchest"));

        let (configured, errors) = parse_text(
            "[storagenetwork]\nNotallowedBlocks = ['minecraft:barrel', 'minecraft:*_chest']\nchunkLoaderRefreshTicks = 4096",
        );
        assert!(errors.is_empty());
        assert_eq!(configured.chunk_refresh, 4096);
        assert!(!allows_target_id(&configured, "minecraft:barrel"));
        assert!(allows_target_id(&configured, "minecraft:trapped_chest"));
        assert!(allows_target_id(&configured, "extrautils2:playerchest"));
        assert!(!allows_target_id(&configured, "minecraft:air"));

        let (explicit_empty, errors) =
            parse_text("[storagenetwork]\nNotallowedBlocks = []\nchunkLoaderRefreshTicks = 1");
        assert!(errors.is_empty());
        assert_eq!(explicit_empty.chunk_refresh, 1);
        assert!(allows_target_id(&explicit_empty, "extrautils2:playerchest"));

        let (invalid, errors) =
            parse_text("[storagenetwork]\nNotallowedBlocks = [1]\nchunkLoaderRefreshTicks = 4097");
        assert_eq!(invalid, DEFAULT);
        assert_eq!(errors, ["chunkLoaderRefreshTicks", "NotallowedBlocks"]);
    }
    #[test]
    fn recipe_limit_preserves_release_bounds_and_falls_back_per_setting() {
        for (value, limit, invalid) in [
            (4, 64, true),
            (5, 5, false),
            (128, 128, false),
            (129, 64, true),
        ] {
            let text = format!("[storagenetwork]\njeiMaximumRecipeTags = {value}");
            let (settings, errors) = parse(&toml::from_str(&text).unwrap());
            assert_eq!(settings.recipe_max_alternatives, limit);
            assert_eq!(errors.contains(&"jeiMaximumRecipeTags"), invalid);
        }
    }

    #[test]
    fn ordinary_facade_respects_released_enable_and_stone_exclusions() {
        let parse_text = |source| parse(&toml::from_str::<toml::Table>(source).unwrap());
        let (defaults, errors) = parse_text("");
        assert!(errors.is_empty() && defaults.facades_enabled && defaults.stone_facade_allowed);
        let (disabled, errors) = parse_text(
            "[storagenetwork.facades]\nenabled = false\nitemsNotAllowed = ['minecraft:*stone']",
        );
        assert!(errors.is_empty() && !disabled.facades_enabled && !disabled.stone_facade_allowed);
        for (entries, excluded) in [
            (vec!["minecraft:stone"], true),
            (vec!["minecraft"], true),
            (vec!["minecraft:*"], true),
            (vec!["minecraft:st*"], true),
            (vec!["other:stone", "minecraft:*_sapling"], false),
            (vec!["invalid", "minecraft:stone"], false),
            (vec!["minecraft:", "minecraft:stone"], false),
            (vec!["", "minecraft:stone"], true),
        ] {
            assert_eq!(facade_excludes_stone(&entries), excluded);
        }
        let (invalid, errors) = parse_text(
            "[storagenetwork.facades]\nenabled = 'yes'\nitemsNotAllowed = [1]",
        );
        assert_eq!(invalid, DEFAULT);
        assert_eq!(errors, ["facades.enabled", "facades.itemsNotAllowed"]);
    }

    #[test]
    fn range_uses_a_strict_squared_threshold() {
        let root = Pos {
            x: 10,
            y: 100,
            z: 10,
        };
        assert!(in_remote_range([13.5, 100.5, 10.5], root, 16));
        assert!(!in_remote_range([14.5, 100.5, 10.5], root, 16));
        assert!(!in_remote_range([13.5, 103.5, 10.5], root, 16));
        assert!(!in_remote_range([10.5, 100.5, 10.5], root, 0));
        assert!(in_remote_range([100_000., 100., 100_000.], root, -1));
    }
}
