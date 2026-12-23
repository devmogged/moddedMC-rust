//! Server configuration; defaults match Easy Villagers 1.1.49.
use serde::Deserialize;
use std::{
    path::Path,
    sync::{Arc, LazyLock, RwLock},
};

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    pub breeding_time: i64,
    pub converting_time: i64,
    pub farm_speed: u64,
    pub crop_blacklist: Vec<String>,
    pub iron_farm_spawn_time: i64,
    pub trader_restock_min_time: i64,
    pub trader_restock_max_time: i64,
    pub auto_trader_restock_min_time: i64,
    pub auto_trader_restock_max_time: i64,
    pub auto_trader_cooldown: u64,
    pub incubator_speed: i32,
    pub trade_cycling: bool,
    pub universal_reputation: bool,
    pub villager_sound_amount: u64,
    pub villager_inventory_sounds: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            breeding_time: 1200,
            converting_time: 6000,
            farm_speed: 10,
            crop_blacklist: crate::release_startup_id_lists::CROP_BLACKLIST
                .iter()
                .copied()
                .map(str::to_owned)
                .collect(),
            iron_farm_spawn_time: 4800,
            trader_restock_min_time: 1200,
            trader_restock_max_time: 3600,
            auto_trader_restock_min_time: 1200,
            auto_trader_restock_max_time: 3600,
            auto_trader_cooldown: 20,
            incubator_speed: 2,
            trade_cycling: true,
            universal_reputation: true,
            villager_sound_amount: 20,
            villager_inventory_sounds: true,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Result<Self, String> {
        let s: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let max = i64::from(i32::MAX);
        if ![
            (s.breeding_time, 20),
            (s.converting_time, 20),
            (s.iron_farm_spawn_time, 201),
            (s.trader_restock_min_time, 1),
            (s.trader_restock_max_time, 2),
            (s.auto_trader_restock_min_time, 1),
            (s.auto_trader_restock_max_time, 2),
        ]
        .into_iter()
        .all(|(value, min)| (min..=max).contains(&value))
            || !(1..=max as u64).contains(&s.farm_speed)
            || !(1..=max as u64).contains(&s.auto_trader_cooldown)
            || !(1..=max as u64).contains(&s.villager_sound_amount)
            || !(1..=1024).contains(&s.incubator_speed)
        {
            return Err("Easy Villagers setting outside source bounds".into());
        }
        if s.crop_blacklist.iter().any(|id| !id.contains(':')) {
            return Err("crop_blacklist requires namespaced item IDs or #tags".into());
        }
        Ok(s)
    }

    pub fn auto_step(&self) -> u64 {
        let (mut a, mut b) = (20, self.auto_trader_cooldown);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    }

    pub fn crop_allowed(&self, id: &str, in_tag: impl Fn(&str, &str) -> bool) -> bool {
        !self.crop_blacklist.iter().any(|entry| {
            if let Some(tag) = entry.strip_prefix('#') {
                in_tag(tag, id)
            } else {
                entry == id
            }
        })
    }
}

pub(crate) fn restock_delay(seed: u64, min: i64, max: i64) -> i64 {
    min + (seed % (max - min).max(1) as u64) as i64
}

static SETTINGS: LazyLock<RwLock<Arc<Settings>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Settings::default())));

pub(crate) fn get() -> Arc<Settings> {
    SETTINGS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn publish(
    current: &RwLock<Arc<Settings>>,
    candidate: Result<Settings, String>,
) -> Result<(), String> {
    let candidate = Arc::new(candidate?);
    *current
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = candidate;
    Ok(())
}

pub(crate) fn load(dir: &Path) -> Result<(), String> {
    let path = dir.join("easy-villagers.json");
    let settings = match std::fs::read_to_string(&path) {
        Ok(text) => Settings::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("{}: {e}", path.display()));
    publish(&SETTINGS, settings)
}

pub(crate) fn reload() -> bool {
    if let Err(error) = load(moddedmc_api::data_dir()) {
        moddedmc_api::warn(&format!(
            "Easy Villagers: keeping previous configuration: {error}"
        ));
        return false;
    }
    true
}
