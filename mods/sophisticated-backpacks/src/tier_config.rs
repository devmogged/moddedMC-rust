//! Startup slot configuration. Saved profiles keep existing capacity intact.
use super::*;

pub(super) const MAX_UPGRADES: u8 = 10;
pub(super) const MAX_ITEMS: usize = 144;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Profile {
    pub inventory_slot_count: usize,
    pub upgrade_slot_count: usize,
}

impl Profile {
    pub fn valid(self) -> bool {
        (1..=MAX_ITEMS).contains(&self.inventory_slot_count)
            && self.upgrade_slot_count <= usize::from(MAX_UPGRADES)
    }

    pub fn release(tier: u8) -> Option<Self> {
        let &(_, _, inventory_slot_count, upgrade_slot_count) = TIERS.get(usize::from(tier))?;
        Some(Self {
            inventory_slot_count,
            upgrade_slot_count,
        })
    }

    pub fn expanded(self, other: Self) -> Self {
        Self {
            inventory_slot_count: self.inventory_slot_count.max(other.inventory_slot_count),
            upgrade_slot_count: self.upgrade_slot_count.max(other.upgrade_slot_count),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Override {
    inventory_slot_count: Option<usize>,
    upgrade_slot_count: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    leather_backpack: Override,
    copper_backpack: Override,
    iron_backpack: Override,
    gold_backpack: Override,
    diamond_backpack: Override,
    netherite_backpack: Override,
}

impl Config {
    fn profiles(self) -> Option<[Profile; 6]> {
        let mut profiles = TIERS.map(|(_, _, inventory_slot_count, upgrade_slot_count)| Profile {
            inventory_slot_count,
            upgrade_slot_count,
        });
        for (profile, override_) in profiles.iter_mut().zip([
            self.leather_backpack,
            self.copper_backpack,
            self.iron_backpack,
            self.gold_backpack,
            self.diamond_backpack,
            self.netherite_backpack,
        ]) {
            profile.inventory_slot_count = override_
                .inventory_slot_count
                .unwrap_or(profile.inventory_slot_count);
            profile.upgrade_slot_count = override_
                .upgrade_slot_count
                .unwrap_or(profile.upgrade_slot_count);
            if !profile.valid() {
                return None;
            }
        }
        Some(profiles)
    }
}

static CONFIG: OnceLock<[Profile; 6]> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(|| {
        let defaults = || {
            TIERS.map(|(_, _, inventory_slot_count, upgrade_slot_count)| Profile {
                inventory_slot_count,
                upgrade_slot_count,
            })
        };
        match std::fs::read(moddedmc_api::data_dir().join("tiers.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .and_then(Config::profiles)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid tiers.json; using release defaults");
                    defaults()
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => defaults(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read tiers.json; using release defaults");
                defaults()
            }
        }
    });
}

pub(super) fn profile(tier: u8) -> Option<Profile> {
    CONFIG
        .get()
        .and_then(|p| p.get(usize::from(tier)).copied())
        .or_else(|| Profile::release(tier))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_bounds_and_independent_tier_overrides() {
        let config: Config = serde_json::from_str(r#"{"leatherBackpack":{"inventorySlotCount":144,"upgradeSlotCount":0},"netheriteBackpack":{"upgradeSlotCount":10}}"#).unwrap();
        let profiles = config.profiles().unwrap();
        assert_eq!(
            profiles[0],
            Profile {
                inventory_slot_count: 144,
                upgrade_slot_count: 0
            }
        );
        assert_eq!(profiles[1], Profile::release(1).unwrap());
        assert_eq!(profiles[5].upgrade_slot_count, 10);
        for bad in [
            r#"{"leatherBackpack":{"inventorySlotCount":0}}"#,
            r#"{"leatherBackpack":{"inventorySlotCount":145}}"#,
            r#"{"leatherBackpack":{"upgradeSlotCount":11}}"#,
        ] {
            assert!(
                serde_json::from_str::<Config>(bad)
                    .unwrap()
                    .profiles()
                    .is_none()
            );
        }
    }
}
