//! Wireless Grid controller binding and installed transmitter range, saved in
//! named-root stack/block NBT. A transmitter must be in the same connected
//! controller graph.

use crate::{
    release_item_stack_limits::native_stack_limit,
    settings::{self, Settings},
    stack::Stack,
    storage_policy::Redstone,
    upgrade,
};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use std::{collections::HashMap, sync::OnceLock};

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_wireless";
const MAX_UPGRADES: usize = 4;
pub const RANGE: &str = "refinedstorage:range_upgrade";
pub const CREATIVE_RANGE: &str = "refinedstorage:creative_range_upgrade";

/// Only the reviewed ordinary and creative Wireless Grid registrations use
/// the released operand here. Other existing special defaults stay unchanged.
pub fn item_defaults(id: &str, carrier: &str) -> Option<Vec<u8>> {
    let stack_limit = native_stack_limit(id).unwrap_or(1);
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(carrier.into())),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(stack_limit),
            )])),
        ),
    ]))
    .ok()
}
/// The source's `DefaultEnergyUsage` config defaults.
const WIRELESS_TRANSMITTER_BASE_RANGE: u32 = 16;
const RANGE_UPGRADE_RANGE: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RangeConfig {
    base: u32,
    per_upgrade: u32,
}

const DEFAULT: RangeConfig = RangeConfig {
    base: WIRELESS_TRANSMITTER_BASE_RANGE,
    per_upgrade: RANGE_UPGRADE_RANGE,
};
static CONFIG: OnceLock<RangeConfig> = OnceLock::new();

fn parse_config(text: &str) -> Result<RangeConfig, String> {
    let root: toml::Value = toml::from_str(text).map_err(|err| err.to_string())?;
    let value = |section: &str, key: &str, default: u32| {
        let Some(table) = root.get(section) else {
            return Ok(default);
        };
        let table = table
            .as_table()
            .ok_or_else(|| format!("{section} must be a table"))?;
        let Some(value) = table.get(key) else {
            return Ok(default);
        };
        value
            .as_integer()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| value <= i32::MAX as u32)
            .ok_or_else(|| format!("{section}.{key} must be an integer in 0..=2147483647"))
    };
    Ok(RangeConfig {
        base: value("wirelessTransmitter", "baseRange", DEFAULT.base)?,
        per_upgrade: value("upgrade", "rangeUpgradeRange", DEFAULT.per_upgrade)?,
    })
}

pub fn load_config() {
    CONFIG.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse_config(&text) {
                Ok(config) => config,
                Err(err) => {
                    moddedmc_api::warn(&format!(
                        "refinedstorage: invalid range configuration: {err}"
                    ));
                    DEFAULT
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => DEFAULT,
            Err(err) => {
                moddedmc_api::warn(&format!(
                    "refinedstorage: cannot read range configuration: {err}"
                ));
                DEFAULT
            }
        }
    });
}

#[derive(Clone, Debug, Default)]
pub struct Transmitter {
    pub upgrades: Vec<Stack>,
    pub redstone: Redstone,
}
impl Transmitter {
    pub fn enabled(&self, world: World<'_>, site: Pos) -> bool {
        self.redstone.active(world.has_neighbor_signal(site))
    }

    /// A connected antenna still has to be active to validate this player.
    pub fn allows_player(&self, world: World<'_>, site: Pos, player: [f64; 3]) -> bool {
        self.enabled(world, site) && in_range(player, site, self.range())
    }

    /// `getRange`: the base range, then `RANGE_UPGRADE_RANGE` per range upgrade.
    pub fn range(&self) -> u32 {
        self.configured_range(*CONFIG.get().unwrap_or(&DEFAULT))
    }
    fn configured_range(&self, config: RangeConfig) -> u32 {
        if self.upgrades.iter().any(|item| item.id == CREATIVE_RANGE) {
            return i32::MAX as u32;
        }
        config
            .base
            .saturating_add((self.upgrades.len() as u32).saturating_mul(config.per_upgrade))
            .min(i32::MAX as u32)
    }
    pub fn install(&mut self, item: &Stack) -> bool {
        if self.upgrades.len() >= MAX_UPGRADES
            || !matches!(item.id.as_str(), RANGE | CREATIVE_RANGE)
            || (item.id == CREATIVE_RANGE && self.upgrades.iter().any(|u| u.id == CREATIVE_RANGE))
        {
            return false;
        }
        let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(one);
        true
    }
}
impl Settings for Transmitter {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(value) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(data) = value else {
            return None;
        };
        let mut state = Self {
            redstone: match data.get("redstone") {
                None => Redstone::Ignore,
                Some(Value::Byte(mode)) => Redstone::from_id(*mode)?,
                _ => return None,
            },
            ..Self::default()
        };
        match (data.get("upgrades"), data.get("rangeUpgrades")) {
            (Some(Value::List(items)), None) => {
                if items.len() > MAX_UPGRADES {
                    return None;
                }
                for entry in items {
                    if !state.install(&upgrade::decode_installed(entry)?) {
                        return None;
                    }
                }
            }
            (None, Some(Value::Byte(count))) => {
                let count = usize::try_from(*count).ok()?;
                if count > MAX_UPGRADES {
                    return None;
                }
                for _ in 0..count {
                    state.upgrades.push(Stack::of(RANGE)?);
                }
            }
            _ => return None,
        }
        Some(state)
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.upgrades.len() > MAX_UPGRADES {
            return None;
        }
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("redstone".into(), Value::Byte(self.redstone.id())),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(upgrade::encode_installed)
                            .collect(),
                    ),
                ),
            ])),
        );
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Transmitter> {
    settings::load(world, site)
}
pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Transmitter) -> bool) -> bool {
    settings::update(world, site, change)
}

/// Network Grid item binding follows the source's explicit controller
/// ownership, and cannot be reused in another dimension.
pub fn bind(dimension: &str, root: Pos) -> Option<Vec<u8>> {
    if dimension.is_empty() || dimension.len() > 256 {
        return None;
    }
    fastnbt::to_bytes(&Compound::from([
        ("version".into(), Value::Int(1)),
        ("dimension".into(), Value::String(dimension.into())),
        ("x".into(), Value::Int(root.x)),
        ("y".into(), Value::Int(root.y)),
        ("z".into(), Value::Int(root.z)),
    ]))
    .ok()
}
pub fn bound(data: &[u8]) -> Option<(String, Pos)> {
    if data.is_empty() || data.len() > 2048 {
        return None;
    }
    let root: Compound = fastnbt::from_bytes(data).ok()?;
    if root.get("version") != Some(&Value::Int(1)) {
        return None;
    }
    let Value::String(dim) = root.get("dimension")? else {
        return None;
    };
    if dim.is_empty() || dim.len() > 256 {
        return None;
    }
    let coordinate = |key| match root.get(key) {
        Some(Value::Int(value)) => Some(*value),
        _ => None,
    };
    Some((
        dim.clone(),
        Pos {
            x: coordinate("x")?,
            y: coordinate("y")?,
            z: coordinate("z")?,
        },
    ))
}

/// `WirelessTransmitterNetworkNodeContainer.isValid`: distance from the block
/// position, not its centre.
pub fn in_range(player: [f64; 3], at: Pos, range: u32) -> bool {
    if player.iter().any(|value| !value.is_finite()) {
        return false;
    }
    let square = (player[0] - f64::from(at.x)).powi(2)
        + (player[1] - f64::from(at.y)).powi(2)
        + (player[2] - f64::from(at.z)).powi(2);
    square.is_finite() && square <= f64::from(range).powi(2)
}

#[cfg(test)]
mod stack_limit_tests {
    use super::*;

    #[test]
    fn released_wireless_stack_limits_match() -> Result<(), Box<dyn std::error::Error>> {
        for (id, carrier, reviewed) in [
            ("refinedstorage:wireless_grid", "minecraft:compass", true),
            (
                "refinedstorage:creative_wireless_grid",
                "minecraft:compass",
                true,
            ),
            (
                "refinedstorage:wireless_autocrafting_monitor",
                "minecraft:compass",
                false,
            ),
            ("refinedstorage:network_card", "minecraft:map", false),
        ] {
            assert_eq!(native_stack_limit(id), reviewed.then_some(1));
            let bytes = item_defaults(id, carrier).ok_or("missing item defaults")?;
            let stack: Compound = fastnbt::from_bytes(&bytes)?;
            let Some(Value::Compound(components)) = stack.get("components") else {
                return Err("missing item components".into());
            };
            assert_eq!(
                components.get("minecraft:max_stack_size"),
                Some(&Value::Int(1))
            );
            assert_eq!(stack.get("id"), Some(&Value::String(carrier.into())));
        }
        Ok(())
    }
}
