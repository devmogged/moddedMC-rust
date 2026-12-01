//! Wireless Grid controller binding and installed transmitter range, saved in
//! named-root stack/block NBT. A transmitter must be in the same connected
//! controller graph.

use crate::{
    settings::{self, Settings},
    stack::Stack,
    upgrade,
};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_wireless";
const MAX_UPGRADES: usize = 4;
pub const RANGE: &str = "refinedstorage:range_upgrade";
pub const CREATIVE_RANGE: &str = "refinedstorage:creative_range_upgrade";
/// The source's `DefaultEnergyUsage` config defaults.
const WIRELESS_TRANSMITTER_BASE_RANGE: u32 = 16;
const RANGE_UPGRADE_RANGE: u32 = 8;

#[derive(Clone, Debug, Default)]
pub struct Transmitter {
    pub upgrades: Vec<Stack>,
}
impl Transmitter {
    /// `getRange`: the base range, then `RANGE_UPGRADE_RANGE` per range upgrade.
    pub fn range(&self) -> u32 {
        if self.upgrades.iter().any(|item| item.id == CREATIVE_RANGE) {
            return i32::MAX as u32;
        }
        WIRELESS_TRANSMITTER_BASE_RANGE + self.upgrades.len() as u32 * RANGE_UPGRADE_RANGE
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
        let mut state = Self::default();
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
            Value::Compound(Compound::from([(
                "upgrades".into(),
                Value::List(
                    self.upgrades
                        .iter()
                        .map(upgrade::encode_installed)
                        .collect(),
                ),
            )])),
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
mod tests {
    use super::*;
    #[test]
    fn bound_remote_has_full_dimension_and_restart_safe_coordinates() {
        let site = Pos {
            x: -45,
            y: 90,
            z: 1034,
        };
        let bytes = bind("minecraft:overworld", site).unwrap();
        let (dim, loaded) = bound(&bytes).unwrap();
        assert_eq!(dim, "minecraft:overworld");
        assert_eq!(loaded, site);
        assert!(bound(b"invalid").is_none());
        assert!(bind("", Pos { x: 0, y: 0, z: 0 }).is_none());
    }
    #[test]
    fn range_is_the_base_plus_eight_per_upgrade_from_the_block_position() {
        let at = Pos { x: 1, y: 80, z: 1 };
        let mut transmitter = Transmitter::default();
        // Without upgrades the source's 16-block base range applies.
        assert!(in_range([1.0, 80.0, 17.0], at, transmitter.range()));
        assert!(!in_range([1.0, 80.0, 17.5], at, transmitter.range()));
        let range_upgrade = Stack::of(RANGE).unwrap();
        assert!(transmitter.install(&range_upgrade));
        assert!(in_range([1.0, 80.0, 25.0], at, transmitter.range()));
        assert!(!in_range([1.0, 80.0, 25.5], at, transmitter.range()));
        for _ in 0..3 {
            assert!(transmitter.install(&range_upgrade));
        }
        assert!(!transmitter.install(&range_upgrade));
        let mut root = Compound::from([("foreign".into(), Value::Int(6))]);
        transmitter.encode(&mut root).unwrap();
        let copy: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(
            Transmitter::decode(&copy).unwrap().range(),
            transmitter.range()
        );
        assert_eq!(copy.get("foreign"), Some(&Value::Int(6)));
        let Value::Compound(saved) = root.get_mut(KEY).unwrap() else {
            unreachable!()
        };
        saved.insert("rangeUpgrades".into(), Value::Byte(7));
        assert!(Transmitter::decode(&root).is_none());
    }

    #[test]
    fn creative_range_occupies_one_slot_and_legacy_range_counts_migrate() {
        let root = Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([("rangeUpgrades".into(), Value::Byte(2))])),
        )]);
        let mut state = Transmitter::decode(&root).unwrap();
        assert_eq!(state.range(), 32);
        let creative = Stack::of(CREATIVE_RANGE).unwrap();
        assert!(state.install(&creative));
        assert!(!state.install(&creative));
        assert_eq!(state.range(), i32::MAX as u32);
        let mut saved = Compound::new();
        state.encode(&mut saved).unwrap();
        let mut restored = Transmitter::decode(&saved).unwrap();
        assert!(restored.upgrades.remove(2).same_item(&creative));
        assert_eq!(restored.range(), 32);
    }
}
