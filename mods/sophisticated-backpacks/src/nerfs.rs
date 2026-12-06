//! Active upgrade admission and the release's optional encumbrance effect.
use super::*;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    too_many_backpacks_slowness: bool,
    max_number_of_backpacks: usize,
    slowness_levels_per_additional_backpack: f64,
    only_worn_backpack_triggers_upgrades: bool,
    nerf_effect: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            too_many_backpacks_slowness: false,
            max_number_of_backpacks: 3,
            slowness_levels_per_additional_backpack: 1.0,
            only_worn_backpack_triggers_upgrades: false,
            nerf_effect: "minecraft:slowness".into(),
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        (1..=27).contains(&self.max_number_of_backpacks)
            && (0.1..=5.0).contains(&self.slowness_levels_per_additional_backpack)
            && storage_config::valid_id(&self.nerf_effect)
    }

    fn amplifier(&self, count: usize) -> Option<u8> {
        let additional = count.saturating_sub(self.max_number_of_backpacks);
        if !self.too_many_backpacks_slowness || additional == 0 {
            return None;
        }
        Some(
            ((additional as f64 * self.slowness_levels_per_additional_backpack)
                .ceil()
                .clamp(1.0, 10.0) as u8)
                - 1,
        )
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("nerfs.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(Config::valid)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid nerfs.json; using release defaults");
                    Config::default()
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read nerfs.json; using release defaults");
                Config::default()
            }
        },
    );
}

fn config() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

pub(super) fn active_slot(slot: usize) -> bool {
    !config().only_worn_backpack_triggers_upgrades || slot == 38
}

// BackpackItem.inventoryTick receives an EquipmentSlot for equipment,
// including the selected main hand and the offhand.
fn jukebox_tick_slot(only_worn: bool, slot: u32, selected: Option<u32>) -> bool {
    !only_worn || (36..=40).contains(&slot) || (slot < 9 && selected == Some(slot))
}

pub(super) fn inventory_tick_slot(slot: u32, selected: u8) -> bool {
    jukebox_tick_slot(
        config().only_worn_backpack_triggers_upgrades,
        slot,
        Some(u32::from(selected)),
    )
}

pub(super) fn jukebox_keep_alive(entity: Entity<'_>, id: u64, tier: u8) -> bool {
    let only_worn = config().only_worn_backpack_triggers_upgrades;
    // The caller already verified unique physical custody.
    if !only_worn {
        return true;
    }
    let selected = entity.player_selected_slot();
    (0..=40).any(|slot| {
        jukebox_tick_slot(only_worn, slot, selected)
            && entity
                .player_inventory_stack(slot)
                .as_deref()
                .and_then(single_bag)
                == Some((id, tier))
    })
}

#[cfg(test)]
#[test]
fn jukebox_keep_alive_requires_equipment_when_configured() {
    assert!(jukebox_tick_slot(false, 12, Some(2)));
    assert!(!jukebox_tick_slot(true, 12, Some(2)));
    assert!(!jukebox_tick_slot(true, 1, Some(2)));
    assert!(jukebox_tick_slot(true, 2, Some(2)));
    assert!(jukebox_tick_slot(true, 38, None));
    assert!(jukebox_tick_slot(true, 40, None));
}

pub(super) fn active_carrier(entity: Entity<'_>, id: u64, tier: u8) -> bool {
    jukebox_keep_alive(entity, id, tier)
}

pub(super) fn tick(world: World<'_>, host: &Host, now: u64) {
    let config = config();
    if !config.too_many_backpacks_slowness || !now.is_multiple_of(40) {
        return;
    }
    for id in host.entities.players(world) {
        host.entities.with_entity(world, id, |entity| {
            let count = [38, 40]
                .into_iter()
                .chain(0..36)
                .filter(|&slot| {
                    entity
                        .player_inventory_item(slot)
                        .as_deref()
                        .and_then(tier)
                        .is_some()
                })
                .count();
            if let Some(amplifier) = config.amplifier(count)
                && !entity.add_effect(&config.nerf_effect, 80, amplifier, false, false)
                && config.nerf_effect != "minecraft:slowness"
            {
                entity.add_effect("minecraft:slowness", 80, amplifier, false, false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_encumbrance_rounds_up_and_caps_at_ten_levels() {
        assert_eq!(Config::default().amplifier(40), None);
        let config: Config = serde_json::from_str(
            r#"{"tooManyBackpacksSlowness":true,"slownessLevelsPerAdditionalBackpack":0.6}"#,
        )
        .unwrap();
        assert!(config.valid());
        assert_eq!(config.amplifier(3), None);
        assert_eq!(config.amplifier(4), Some(0));
        assert_eq!(config.amplifier(5), Some(1));
        assert_eq!(config.amplifier(40), Some(9));
        assert!(
            !serde_json::from_str::<Config>(r#"{"maxNumberOfBackpacks":28}"#)
                .unwrap()
                .valid()
        );
    }
}
