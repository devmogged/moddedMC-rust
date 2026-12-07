//! Reloadable mod settings. Spawn pool weights and biome rules are owned by the host.
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Settings {
    super_secret_settings: bool,
    wandering_trader_offers: bool,
    spiders_attack_flies: bool,
    wolves_attack_moose: bool,
    polar_bears_attack_seals: bool,
    cats_and_foxes_attack_jerboas: bool,
    dolphins_attack_flying_fish: bool,
    add_loot_to_chests: bool,
    #[serde(deserialize_with = "probability")]
    tusklin_shoes_bartering_chance: f64,
    limit_guster_spawns_to_weather: bool,
    raccoon_steal_from_chests: bool,
    crows_steal_crops: bool,
    toucan_fruit_matches: Vec<String>,
    acacia_blossoms_drop_from_leaves: bool,
    acacia_blossom_chance: u32,
    bananas_drop_from_leaves: bool,
    banana_chance: u32,
    cave_centipede_spawn_height: i32,
    mimicube_spawn_in_end_city: bool,
    beached_cachalot_whales: bool,
    beached_cachalot_whale_spawn_chance: u64,
    beached_cachalot_whale_spawn_delay: u32,
    cachalot_destruction: bool,
    cachalot_volume: f32,
    #[serde(deserialize_with = "probability")]
    leafcutter_anthill_spawn_chance: f64,
    seagull_stealing: bool,
    seagull_stealing_blacklist: Vec<String>,
    spawn_rolls: BTreeMap<String, u32>,
    emu_target_skeletons: bool,
    soul_vulture_spawn_on_fossil: bool,
    restrict_skelewag_spawns: bool,
    restrict_farseer_spawns: bool,
    farseer_border_spawn_distance: u32,
    restrict_underminer_spawns: bool,
    murmur_spawn_height: i32,
    blobfish_spawn_height: i32,
    restrict_pupfish_spawns: bool,
    pupfish_chunk_spawn_distance: i32,
    skreechers_summon_warden: bool,
    bunfungus_transformation: bool,
    warped_mosco_transformation: bool,
    warped_mosco_mob_triggers: Vec<String>,
    #[serde(deserialize_with = "underminer_distance")]
    underminer_disappear_distance: f64,
    #[serde(deserialize_with = "probability")]
    emu_pants_dodge_chance: f64,
    mungus_biome_transformation_type: u8,
    mungus_biome_matches: Vec<String>,
    fish_oil_meme: bool,
    lava_bottle_enabled: bool,
    #[serde(deserialize_with = "worm_damage_modifier")]
    void_worm_damage_modifier: f64,
    void_worm_summonable: bool,
    void_worm_spawn_dimensions: Vec<String>,
    #[serde(deserialize_with = "worm_max_health")]
    void_worm_max_health: f64,
    neutral_bone_serpents: bool,
    fireproof_tarantula_hawk: bool,
    mimicream_repair: bool,
    mimicream_blacklist: Vec<String>,
    falconry_teleports_back: bool,
    straddleboard_enchants: bool,
    leafcutter_ant_colony_size: u32,
    leafcutter_ant_repopulate_feedings: u32,
    #[serde(deserialize_with = "probability")]
    leafcutter_ant_fungus_grow_chance: f64,
    #[serde(deserialize_with = "probability")]
    leafcutter_ant_break_leaves_chance: f64,
    give_book_on_startup: bool,
    transmutation_blacklist: Vec<String>,
    limit_transmuting_to_loot_tables: bool,
    transmuting_experience_cost: u32,
    transmuting_table_explodes: bool,
    transmuting_weight_add_step: f64,
    transmuting_weight_remove_step: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            super_secret_settings: false,
            wandering_trader_offers: true,
            spiders_attack_flies: true,
            wolves_attack_moose: true,
            polar_bears_attack_seals: true,
            cats_and_foxes_attack_jerboas: true,
            dolphins_attack_flying_fish: true,
            add_loot_to_chests: true,
            tusklin_shoes_bartering_chance: f64::from(0.025_f32),
            limit_guster_spawns_to_weather: true,
            raccoon_steal_from_chests: true,
            crows_steal_crops: true,
            toucan_fruit_matches: [
                "minecraft:apple|minecraft:oak_sapling",
                "minecraft:golden_apple|minecraft:oak_sapling",
                "minecraft:enchanted_golden_apple|minecraft:oak_sapling",
                "alexsmobs:banana|minecraft:jungle_sapling",
            ]
            .map(str::to_owned)
            .into(),
            acacia_blossoms_drop_from_leaves: true,
            acacia_blossom_chance: 130,
            bananas_drop_from_leaves: true,
            banana_chance: 200,
            cave_centipede_spawn_height: 0,
            mimicube_spawn_in_end_city: true,
            beached_cachalot_whales: true,
            beached_cachalot_whale_spawn_chance: 5,
            beached_cachalot_whale_spawn_delay: 24_000,
            cachalot_destruction: true,
            cachalot_volume: 3.,
            leafcutter_anthill_spawn_chance: 0.005_f32 as f64,
            seagull_stealing: true,
            seagull_stealing_blacklist: Vec::new(),
            spawn_rolls: BTreeMap::new(),
            emu_target_skeletons: true,
            soul_vulture_spawn_on_fossil: true,
            restrict_skelewag_spawns: true,
            restrict_farseer_spawns: true,
            farseer_border_spawn_distance: 100,
            restrict_underminer_spawns: true,
            murmur_spawn_height: -30,
            blobfish_spawn_height: 25,
            restrict_pupfish_spawns: true,
            pupfish_chunk_spawn_distance: 2000,
            skreechers_summon_warden: true,
            bunfungus_transformation: true,
            warped_mosco_transformation: true,
            warped_mosco_mob_triggers: Vec::new(),
            underminer_disappear_distance: 8.,
            emu_pants_dodge_chance: 0.45,
            mungus_biome_transformation_type: 2,
            mungus_biome_matches: [
                "minecraft:red_mushroom|minecraft:mushroom_fields|minecraft:mycelium",
                "minecraft:brown_mushroom|minecraft:mushroom_fields|minecraft:mycelium",
                "minecraft:crimson_fungus|minecraft:crimson_forest|minecraft:crimson_nylium",
                "minecraft:warped_fungus|minecraft:warped_forest|minecraft:warped_nylium",
            ]
            .map(str::to_owned)
            .into(),
            fish_oil_meme: true,
            lava_bottle_enabled: true,
            void_worm_damage_modifier: 1.,
            void_worm_summonable: true,
            void_worm_spawn_dimensions: vec!["minecraft:the_end".into()],
            void_worm_max_health: 160.,
            neutral_bone_serpents: false,
            fireproof_tarantula_hawk: false,
            mimicream_repair: true,
            mimicream_blacklist: vec![
                "alexsmobs:blood_sprayer".into(),
                "alexsmobs:hemolymph_blaster".into(),
            ],
            falconry_teleports_back: false,
            straddleboard_enchants: true,
            leafcutter_ant_colony_size: 10,
            leafcutter_ant_repopulate_feedings: 25,
            leafcutter_ant_fungus_grow_chance: 0.3_f32 as f64,
            leafcutter_ant_break_leaves_chance: 0.2_f32 as f64,
            give_book_on_startup: true,
            transmutation_blacklist: vec!["minecraft:beacon".into()],
            limit_transmuting_to_loot_tables: false,
            transmuting_experience_cost: 3,
            transmuting_table_explodes: true,
            transmuting_weight_add_step: 3.,
            transmuting_weight_remove_step: 4.,
        }
    }
}

pub fn falconry_teleports_back() -> bool {
    with_settings(|settings| settings.falconry_teleports_back)
}

pub fn crows_steal_crops() -> bool {
    with_settings(|settings| settings.crows_steal_crops)
}

pub fn pupfish_colony() -> (bool, i32) {
    with_settings(|settings| {
        (
            settings.restrict_pupfish_spawns,
            settings
                .pupfish_chunk_spawn_distance
                .clamp(2, 1_000_000_000),
        )
    })
}

pub fn toucan_sapling(item: &str) -> Option<String> {
    with_settings(|settings| configured_toucan_sapling(settings, item).map(str::to_owned))
}

fn configured_toucan_sapling<'a>(settings: &'a Settings, item: &str) -> Option<&'a str> {
    settings.toucan_fruit_matches.iter().rev().find_map(|line| {
        let (fruit, sapling) = line.split_once('|')?;
        (fruit == item && !sapling.is_empty()).then_some(sapling)
    })
}

fn probability<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = <f64 as serde::Deserialize>::deserialize(d)?;
    if (0.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "probability must be between 0 and 1",
        ))
    }
}

fn worm_damage_modifier<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = <f64 as serde::Deserialize>::deserialize(d)?;
    if (0. ..=100.).contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "voidWormDamageModifier must be between 0 and 100",
        ))
    }
}

fn worm_max_health<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = <f64 as serde::Deserialize>::deserialize(d)?;
    if (0. ..=1_000_000.).contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "voidWormMaxHealth must be between 0 and 1000000",
        ))
    }
}

fn worm_summon_health(settings: &Settings, dimension: &str) -> Option<f64> {
    (settings.void_worm_summonable
        && settings
            .void_worm_spawn_dimensions
            .iter()
            .any(|id| id == dimension))
    .then_some(settings.void_worm_max_health)
}

pub fn void_worm_summon_health(dimension: &str) -> Option<f64> {
    with_settings(|s| worm_summon_health(s, dimension))
}

pub fn void_worm_max_health() -> f64 {
    with_settings(|s| s.void_worm_max_health)
}

pub fn void_worm_damage_modifier() -> f64 {
    with_settings(|s| s.void_worm_damage_modifier)
}

pub fn lava_bottle_enabled() -> bool {
    with_settings(|s| s.lava_bottle_enabled)
}

pub fn neutral_bone_serpents() -> bool {
    with_settings(|s| s.neutral_bone_serpents)
}

pub fn fireproof_tarantula_hawk() -> bool {
    with_settings(|s| s.fireproof_tarantula_hawk)
}

pub fn straddleboard_enchants() -> bool {
    with_settings(|settings| settings.straddleboard_enchants)
}

pub fn give_book_on_startup() -> bool {
    with_settings(|s| s.give_book_on_startup)
}

pub fn can_transmute(item: &str) -> bool {
    with_settings(|s| {
        !s.transmutation_blacklist
            .iter()
            .any(|blocked| blocked == item)
    })
}

pub fn transmuting_table_explodes() -> bool {
    with_settings(|s| s.transmuting_table_explodes)
}

pub fn transmuting_experience_cost() -> u32 {
    with_settings(|s| s.transmuting_experience_cost.min(100_000))
}

pub fn transmuting_weights() -> (bool, f64, f64) {
    with_settings(|s| {
        (
            s.limit_transmuting_to_loot_tables,
            s.transmuting_weight_add_step.clamp(1., 10_000.),
            s.transmuting_weight_remove_step.clamp(1., 10_000.),
        )
    })
}

pub fn leafcutter_colony_size() -> usize {
    with_settings(|settings| settings.leafcutter_ant_colony_size.clamp(2, 100_000) as usize)
}

pub fn leafcutter_repopulate_feedings() -> u32 {
    with_settings(|settings| settings.leafcutter_ant_repopulate_feedings.max(1))
}

pub fn leafcutter_fungus_grow_chance() -> f64 {
    with_settings(|settings| settings.leafcutter_ant_fungus_grow_chance)
}

pub fn leafcutter_break_leaves_chance() -> f64 {
    with_settings(|settings| settings.leafcutter_ant_break_leaves_chance)
}

fn underminer_distance<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = <f64 as serde::Deserialize>::deserialize(d)?;
    if (1. ..=10000.).contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "underminerDisappearDistance must be between 1 and 10000",
        ))
    }
}

pub fn emu_target_skeletons() -> bool {
    with_settings(|s| s.emu_target_skeletons)
}

pub fn wandering_trader_offers() -> bool {
    with_settings(|s| s.wandering_trader_offers)
}

pub fn limit_guster_spawns_to_weather() -> bool {
    with_settings(|s| s.limit_guster_spawns_to_weather)
}

pub fn vanilla_predators() -> [bool; 5] {
    with_settings(|settings| {
        [
            settings.spiders_attack_flies,
            settings.wolves_attack_moose,
            settings.polar_bears_attack_seals,
            settings.cats_and_foxes_attack_jerboas,
            settings.dolphins_attack_flying_fish,
        ]
    })
}

pub fn raccoon_steal_from_chests() -> bool {
    with_settings(|s| s.raccoon_steal_from_chests)
}

pub fn add_loot_to_chests() -> bool {
    with_settings(|settings| settings.add_loot_to_chests)
}

pub fn pigshoes_barter_chance() -> f64 {
    with_settings(|settings| {
        if settings.add_loot_to_chests {
            settings.tusklin_shoes_bartering_chance
        } else {
            0.
        }
    })
}

pub fn bananas() -> (bool, u32) {
    with_settings(|s| {
        (
            s.bananas_drop_from_leaves,
            s.banana_chance.min(i32::MAX as u32),
        )
    })
}

pub fn cave_centipede_spawn_height() -> i32 {
    with_settings(|s| s.cave_centipede_spawn_height.clamp(-64, 320))
}

pub fn mimicube_spawn_in_end_city() -> bool {
    with_settings(|s| s.mimicube_spawn_in_end_city)
}

pub fn beached_cachalot_schedule() -> (bool, u32, u64) {
    with_settings(|s| {
        (
            s.beached_cachalot_whales,
            s.beached_cachalot_whale_spawn_delay.min(i32::MAX as u32),
            s.beached_cachalot_whale_spawn_chance.min(100),
        )
    })
}

pub fn cachalot_destruction() -> bool {
    with_settings(|s| s.cachalot_destruction)
}

pub fn cachalot_volume() -> f32 {
    with_settings(|s| s.cachalot_volume.clamp(0., 10.))
}

pub fn anthills_generate() -> bool {
    with_settings(|s| s.leafcutter_anthill_spawn_chance > 0.)
}

pub fn acacia_blossoms() -> (bool, u32) {
    with_settings(|s| {
        (
            s.acacia_blossoms_drop_from_leaves,
            s.acacia_blossom_chance.min(i32::MAX as u32),
        )
    })
}

pub fn seagull_stealing() -> bool {
    with_settings(|s| s.seagull_stealing)
}

fn seagull_item_allowed(settings: &Settings, item: &str) -> bool {
    !settings
        .seagull_stealing_blacklist
        .iter()
        .any(|id| id == item)
}

pub fn seagull_can_steal_item(item: &str) -> bool {
    with_settings(|s| seagull_item_allowed(s, item))
}

pub fn soul_vulture_spawn_on_fossil() -> bool {
    with_settings(|s| s.soul_vulture_spawn_on_fossil)
}

pub fn restrict_skelewag_spawns() -> bool {
    with_settings(|s| s.restrict_skelewag_spawns)
}

pub fn farseer_border() -> (bool, u32) {
    with_settings(|s| {
        (
            s.restrict_farseer_spawns,
            s.farseer_border_spawn_distance.clamp(2, 1_000_000_000),
        )
    })
}

pub fn restrict_underminer_spawns() -> bool {
    with_settings(|s| s.restrict_underminer_spawns)
}

pub fn murmur_spawn_height() -> i32 {
    with_settings(|s| s.murmur_spawn_height.clamp(-64, 320))
}

pub fn blobfish_spawn_height() -> i32 {
    with_settings(|s| s.blobfish_spawn_height.clamp(-64, 320))
}

pub fn skreechers_summon_warden() -> bool {
    with_settings(|s| s.skreechers_summon_warden)
}

pub fn bunfungus_transformation() -> bool {
    with_settings(|s| s.bunfungus_transformation)
}

pub fn fish_oil_meme() -> bool {
    with_settings(|s| s.fish_oil_meme)
}

pub fn warped_mosco_transformation() -> (bool, Vec<String>) {
    with_settings(|s| {
        (
            s.warped_mosco_transformation,
            s.warped_mosco_mob_triggers.clone(),
        )
    })
}

pub fn underminer_disappear_distance() -> f64 {
    with_settings(|s| s.underminer_disappear_distance)
}

pub fn emu_pants_dodge_chance() -> f64 {
    with_settings(|s| s.emu_pants_dodge_chance)
}

pub fn mungus_biome_transformation_type() -> u8 {
    with_settings(|s| s.mungus_biome_transformation_type.min(2))
}

pub fn mungus_terrain(mushroom: &str) -> Option<(String, String)> {
    with_settings(|settings| {
        settings.mungus_biome_matches.iter().rev().find_map(|line| {
            let (item, target) = line.split_once('|')?;
            let (biome, ground) = target.split_once('|')?;
            (item == mushroom && !biome.is_empty() && !ground.is_empty())
                .then(|| (biome.to_owned(), ground.to_owned()))
        })
    })
}

pub fn mimicream_allowed(item: &str) -> bool {
    with_settings(|settings| {
        settings.mimicream_repair && !settings.mimicream_blacklist.iter().any(|id| id == item)
    })
}

static SETTINGS: Mutex<Option<(u64, Settings)>> = Mutex::new(None);

fn with_settings<T>(f: impl FnOnce(&Settings) -> T) -> T {
    let generation = moddedmc_api::resources::require().map_or(0, |r| r.generation());
    let mut cached = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
    if cached.as_ref().is_none_or(|(g, _)| *g != generation) {
        let path = moddedmc_api::data_dir().join("settings.json");
        let settings = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                moddedmc_api::warn(&format!("Invalid {}: {error}", path.display()));
                Settings::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => {
                moddedmc_api::warn(&format!("Cannot read {}: {error}", path.display()));
                Settings::default()
            }
        };
        *cached = Some((generation, settings));
    }
    cached
        .as_ref()
        .map_or_else(|| unreachable!(), |(_, settings)| f(settings))
}

pub fn spawn_allowed(kind: &str) -> bool {
    let rolls = with_settings(|s| {
        s.spawn_rolls.get(kind).copied().unwrap_or(match kind {
            // Released AMConfig defaults; the other species in this slice use zero.
            "alexsmobs:roadrunner" => 1,
            super::spectre::KIND => 5,
            super::stradpole::KIND => 3,
            super::dropbear::KIND => 1,
            super::centipede::KIND => 1,
            super::enderiophage::KIND => 2,
            super::catfish::KIND => 2,
            super::murmur::KIND => 1,
            super::skreecher::KIND => 1,
            _ => 0,
        })
    });
    rolls <= 1 || super::random(u64::from(rolls)) == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seasons {
    pub april_fools: bool,
    pub halloween: bool,
}

fn flags(month: u32, day: u32, force: bool) -> Seasons {
    Seasons {
        april_fools: force || (month == 4 && day == 1),
        halloween: force || (month == 10 && (29..=31).contains(&day)),
    }
}

fn month_day(mut days: u64) -> (u32, u32) {
    // The Gregorian calendar repeats every 400 years (146097 days).
    days %= 146097;
    let leap = |year: u32| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970u32;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    for (month, length) in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ]
    .into_iter()
    .enumerate()
    {
        if days < length {
            return (month as u32 + 1, days as u32 + 1);
        }
        days -= length;
    }
    unreachable!("valid Gregorian day")
}

/// Source seasonal ranges, evaluated in UTC rather than the server's local time zone.
pub fn seasons() -> Seasons {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86400);
    let (month, day) = month_day(days);
    flags(month, day, with_settings(|s| s.super_secret_settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toucan_fruit_pairs_use_release_defaults_and_the_latest_configured_match() {
        let defaults = Settings::default();
        assert_eq!(
            configured_toucan_sapling(&defaults, "minecraft:apple"),
            Some("minecraft:oak_sapling")
        );
        assert_eq!(
            configured_toucan_sapling(&defaults, "alexsmobs:banana"),
            Some("minecraft:jungle_sapling")
        );
        assert_eq!(configured_toucan_sapling(&defaults, "minecraft:egg"), None);
        let settings: Settings = serde_json::from_str(
            r#"{"toucanFruitMatches":["minecraft:melon_slice|minecraft:oak_sapling","minecraft:melon_slice|minecraft:birch_sapling"]}"#,
        )
        .unwrap();
        assert_eq!(
            configured_toucan_sapling(&settings, "minecraft:melon_slice"),
            Some("minecraft:birch_sapling")
        );
    }

    #[test]
    fn guster_weather_limit_defaults_to_enabled_and_can_be_disabled() {
        assert!(Settings::default().limit_guster_spawns_to_weather);
        let settings: Settings =
            serde_json::from_str(r#"{"limitGusterSpawnsToWeather":false}"#).unwrap();
        assert!(!settings.limit_guster_spawns_to_weather);
    }

    #[test]
    fn raccoon_chest_theft_defaults_to_enabled_and_can_be_disabled() {
        assert!(Settings::default().raccoon_steal_from_chests);
        let settings: Settings =
            serde_json::from_str(r#"{"raccoonStealFromChests":false}"#).unwrap();
        assert!(!settings.raccoon_steal_from_chests);
    }

    #[test]
    fn seagull_theft_settings_default_to_enabled_and_match_exact_item_ids() {
        let defaults = Settings::default();
        assert!(defaults.seagull_stealing);
        assert!(seagull_item_allowed(&defaults, "minecraft:apple"));
        let settings: Settings = serde_json::from_str(
            r#"{"seagullStealing":false,"seagullStealingBlacklist":["minecraft:apple"]}"#,
        )
        .unwrap();
        assert!(!settings.seagull_stealing);
        assert!(!seagull_item_allowed(&settings, "minecraft:apple"));
        assert!(seagull_item_allowed(&settings, "minecraft:golden_apple"));
    }

    #[test]
    fn wandering_trader_offers_default_to_enabled_and_can_be_disabled() {
        assert!(Settings::default().wandering_trader_offers);
        let settings: Settings =
            serde_json::from_str(r#"{"wanderingTraderOffers":false}"#).unwrap();
        assert!(!settings.wandering_trader_offers);
    }

    #[test]
    fn bunfungus_transformation_defaults_to_enabled_and_can_be_disabled() {
        assert!(Settings::default().bunfungus_transformation);
        let settings: Settings =
            serde_json::from_str(r#"{"bunfungusTransformation":false}"#).unwrap();
        assert!(!settings.bunfungus_transformation);
    }

    #[test]
    fn warped_mosco_transformation_defaults_to_enabled_and_can_be_disabled() {
        assert!(Settings::default().warped_mosco_transformation);
        let settings: Settings =
            serde_json::from_str(r#"{"warpedMoscoTransformation":false}"#).unwrap();
        assert!(!settings.warped_mosco_transformation);
    }

    #[test]
    fn released_seasons_and_force_flag() {
        assert_eq!(month_day(0), (1, 1));
        assert_eq!(month_day(90), (4, 1));
        assert_eq!(month_day(146097 + 90), (4, 1));
        assert!(flags(4, 1, false).april_fools);
        assert!(!flags(4, 2, false).april_fools);
        assert!(!flags(10, 28, false).halloween);
        assert!(flags(10, 29, false).halloween);
        assert!(flags(10, 31, false).halloween);
        assert!(!flags(11, 1, false).halloween);
        assert_eq!(
            flags(1, 1, true),
            Seasons {
                april_fools: true,
                halloween: true
            }
        );
    }

    #[test]
    fn settings_accept_source_flag_and_per_species_rolls() {
        let settings: Settings = serde_json::from_str(
            r#"{"superSecretSettings":true,"spawnRolls":{"alexsmobs:roadrunner":6}}"#,
        )
        .unwrap();
        assert!(settings.super_secret_settings);
        assert_eq!(settings.spawn_rolls["alexsmobs:roadrunner"], 6);
        assert!(
            serde_json::from_str::<Settings>(r#"{"spawnRolls":{"alexsmobs:roadrunner":-1}}"#)
                .is_err()
        );
    }

    #[test]
    fn underminer_settings_match_release_defaults_and_bounds() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert!(defaults.restrict_underminer_spawns);
        assert_eq!(defaults.underminer_disappear_distance, 8.);
        let custom: Settings = serde_json::from_str(
            r#"{"restrictUnderminerSpawns":false,"underminerDisappearDistance":12}"#,
        )
        .unwrap();
        assert!(!custom.restrict_underminer_spawns);
        assert_eq!(custom.underminer_disappear_distance, 12.);
        assert!(serde_json::from_str::<Settings>(r#"{"underminerDisappearDistance":0}"#).is_err());
    }

    #[test]
    fn emu_settings_match_release_defaults_and_bounds() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert!(defaults.emu_target_skeletons);
        assert_eq!(defaults.emu_pants_dodge_chance, 0.45);
        let custom: Settings =
            serde_json::from_str(r#"{"emuTargetSkeletons":false,"emuPantsDodgeChance":0.125}"#)
                .unwrap();
        assert!(!custom.emu_target_skeletons);
        assert_eq!(custom.emu_pants_dodge_chance, 0.125);
        assert!(serde_json::from_str::<Settings>(r#"{"emuPantsDodgeChance":1.01}"#).is_err());
        assert!(serde_json::from_str::<Settings>(r#"{"emuPantsDodgeChance":-0.01}"#).is_err());
    }

    #[test]
    fn void_worm_summon_setting_controls_dimensions_and_health() {
        let parse = |json| serde_json::from_value::<Settings>(json).unwrap();
        let defaults = Settings::default();
        assert_eq!(
            worm_summon_health(&defaults, "minecraft:the_end"),
            Some(160.)
        );
        assert_eq!(worm_summon_health(&defaults, "minecraft:overworld"), None);

        let configured = parse(serde_json::json!({
            "voidWormSpawnDimensions": ["minecraft:overworld"],
            "voidWormMaxHealth": 200,
        }));
        assert_eq!(worm_summon_health(&configured, "minecraft:the_end"), None);
        assert_eq!(
            worm_summon_health(&configured, "minecraft:overworld"),
            Some(200.)
        );

        let disabled = parse(serde_json::json!({"voidWormSummonable": false}));
        assert_eq!(worm_summon_health(&disabled, "minecraft:the_end"), None);
        for value in [-1., 1_000_001.] {
            assert!(
                serde_json::from_value::<Settings>(serde_json::json!({"voidWormMaxHealth": value}))
                    .is_err()
            );
        }
    }

    #[test]
    fn void_worm_damage_modifier_matches_release_range() {
        let parse = |value: f64| {
            serde_json::from_value::<Settings>(serde_json::json!({"voidWormDamageModifier": value}))
        };
        assert!((Settings::default().void_worm_damage_modifier - 1.).abs() < f64::EPSILON);
        for value in [0., 2.5, 100.] {
            assert!((parse(value).unwrap().void_worm_damage_modifier - value).abs() < f64::EPSILON);
        }
        assert!(parse(-0.01).is_err());
        assert!(parse(100.01).is_err());
    }
}
