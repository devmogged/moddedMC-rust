use std::sync::OnceLock;

use crate::model::Class;

#[derive(Default)]
struct Settings {
    pillagers: crate::pillagers::Rules,
    factions: FactionRules,
    payment: PaymentRules,
    require_arrows: bool,
    disable_cavalry_horses: bool,
    pause_needs_updates: bool,
    starving: bool,
    noble_without_villagers: bool,
    disable_noble_spawns: bool,
    disable_golem_override: bool,
    disable_job_site_release: bool,
    max_village_recruits: Option<u16>,
    profession_block_trades: bool,
    hire_costs: [Option<u16>; 6],
    hire_currency: Option<String>,
    xp_threshold: Option<u32>,
    max_xp_level: Option<u16>,
    food_blacklist: Option<Vec<String>>,
    target_blacklist: Option<Vec<String>>,
    start_equipment: [Option<Vec<[String; 6]>>; 6],
    mount_whitelist: Option<Vec<String>>,
    disable_chunk_loading: bool,
    disable_pillager_friendly_fire: bool,
    disable_arrow_cleaning: bool,
    disable_corpse_compat: bool,
    no_damage_immunity: bool,
    accepted_damage_immunity: Option<Vec<String>>,
    claims: crate::claims::ClaimConfig,
    patrols: crate::patrols::PatrolConfig,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoPaymentAction {
    MoraleLoss,
    Disband,
    DisbandKeepTeam,
    Despawn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaymentRules {
    pub enabled: bool,
    pub interval_ticks: u32,
    pub amount: u16,
    pub action: NoPaymentAction,
}

impl Default for PaymentRules {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_ticks: 15 * 1200,
            amount: 1,
            action: NoPaymentAction::MoraleLoss,
        }
    }
}

pub(crate) fn payment() -> PaymentRules {
    SETTINGS
        .get()
        .map_or_else(PaymentRules::default, |s| s.payment)
}

#[derive(Clone, Copy)]
pub(crate) struct FactionRules {
    pub creation_cost: u32,
    pub max_players: u32,
    pub manage: bool,
    pub edit: bool,
    pub global_team: bool,
    pub friendly_fire: bool,
    pub see_friendly_invisibles: bool,
    pub max_npcs: u32,
    pub max_player_npcs: u32,
}

impl Default for FactionRules {
    fn default() -> Self {
        Self {
            creation_cost: 10,
            max_players: 5,
            manage: true,
            edit: true,
            global_team: true,
            friendly_fire: false,
            see_friendly_invisibles: true,
            max_npcs: 500,
            max_player_npcs: 100,
        }
    }
}

pub(crate) fn faction_rules() -> FactionRules {
    SETTINGS
        .get()
        .map_or_else(FactionRules::default, |settings| settings.factions)
}

const DEFAULT_XP_THRESHOLD: u32 = 250;
const DEFAULT_HIRE_CURRENCY: &str = "minecraft:emerald";
pub(crate) const MAX_XP_THRESHOLD: u32 = 14_530;
const DEFAULT_MAX_XP_LEVEL: u16 = 20;
pub(crate) const MAX_XP_LEVEL: u16 = 1453;

// RecruitsServerConfig.java:93–94,172–178: preserve the release's literal IDs.
const DEFAULT_TARGET_BLACKLIST: [&str; 6] = [
    "minecraft:creeper",
    "minecraft:ghast",
    "minecraft:enderman",
    "minecraft:zombified_piglin",
    "corpse:corpse",
    "minecraft:armorstand",
];

// RecruitsServerConfig.java:95–96,180–186: replaceable, restart-time list.
const DEFAULT_FOOD_BLACKLIST: [&str; 3] = [
    "minecraft:poisonous_potato",
    "minecraft:spider_eye",
    "minecraft:pufferfish",
];

const HIRE_COST_KEYS: [(Class, &str); 6] = [
    (Class::Recruit, "RecruitCost"),
    (Class::Bowman, "BowmanCost"),
    (Class::Crossbowman, "CrossbowmanCost"),
    (Class::Shieldman, "ShieldmanCost"),
    (Class::Horseman, "HorsemanCost"),
    (Class::Nomad, "NomadCost"),
];

const EQUIPMENT_KEYS: [(Class, &str); 6] = [
    (Class::Recruit, "RecruitStartEquipments"),
    (Class::Bowman, "BowmanStartEquipments"),
    (Class::Crossbowman, "CrossbowmanStartEquipments"),
    (Class::Shieldman, "ShieldmanStartEquipments"),
    (Class::Horseman, "HorsemanStartEquipments"),
    (Class::Nomad, "NomadStartEquipments"),
];

const DEFAULT_MOUNTS: [&str; 14] = [
    "minecraft:camel",
    "minecraft:mule",
    "minecraft:donkey",
    "minecraft:horse",
    "minecraft:llama",
    "minecraft:pig",
    "minecraft:boat",
    "minecraft:minecart",
    "smallships:cog",
    "smallships:brigg",
    "smallships:galley",
    "smallships:drakkar",
    "siegeweapons:catapult",
    "siegeweapons:ballista",
];

fn mount_matches(id: &str, kind: &str) -> bool {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
    id == kind
        || (id == "boat"
            && [
                "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry",
                "pale_oak", "bamboo",
            ]
            .into_iter()
            .any(|wood| {
                kind.strip_prefix(wood)
                    .is_some_and(|suffix| matches!(suffix, "_boat" | "_raft"))
            }))
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

impl Settings {
    fn equipment_set(&self, class: Class, seed: u64) -> Option<&[String; 6]> {
        let class = if class == Class::Noble {
            Class::Shieldman
        } else {
            class
        };
        let index = EQUIPMENT_KEYS
            .iter()
            .position(|(candidate, _)| *candidate == class)?;
        let sets = self.start_equipment[index].as_ref()?;
        if sets.is_empty() {
            return None;
        }
        sets.get((seed % sets.len() as u64) as usize)
    }

    fn mount_allowed(&self, kind: &str) -> bool {
        self.mount_whitelist.as_ref().map_or_else(
            || DEFAULT_MOUNTS.iter().any(|id| mount_matches(id, kind)),
            |list| list.iter().any(|id| mount_matches(id, kind)),
        )
    }

    fn target_blacklisted(&self, id: &str) -> bool {
        let matches_id = |entry: &str| {
            entry == id || (!id.contains(':') && entry.strip_prefix("minecraft:") == Some(id))
        };
        self.target_blacklist.as_ref().map_or_else(
            || DEFAULT_TARGET_BLACKLIST.iter().copied().any(matches_id),
            |list| list.iter().any(|entry| matches_id(entry)),
        )
    }

    fn food_blacklisted(&self, id: &str) -> bool {
        self.food_blacklist.as_ref().map_or_else(
            || DEFAULT_FOOD_BLACKLIST.contains(&id),
            |list| list.iter().any(|entry| entry == id),
        )
    }

    fn hire_cost(&self, class: Class) -> u16 {
        HIRE_COST_KEYS
            .iter()
            .position(|(candidate, _)| *candidate == class)
            .and_then(|index| self.hire_costs[index])
            .unwrap_or_else(|| class.profile().hire_cost)
    }

    // CommandEvents.java:606-611 falls back to emeralds for unknown items.
    fn hire_currency(&self, is_registered: impl FnOnce(&str) -> bool) -> &str {
        self.hire_currency
            .as_deref()
            .filter(|id| is_registered(id))
            .unwrap_or(DEFAULT_HIRE_CURRENCY)
    }
}

// RecruitsServerConfig.java:300-311 defaults to unlimited ammunition.
fn parse(text: &str) -> Option<Settings> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    // Validate the upstream compatibility keys even when their Java implementation
    // does not exist in the native runtime. Never silently treat a malformed value
    // as an enabled native feature.
    for key in [
        "UpdateCheckerServerside",
        "PillagerSpawn",
        "CompatCorpseMod",
        "UseAsyncPathfinding",
        "FogOfWarEnabled",
    ] {
        if let Some(value) = object.get(key) {
            value.as_bool()?;
        }
    }
    if let Some(value) = object.get("MaxAssassinCount") {
        value.as_u64().filter(|n| (1..=64).contains(n))?;
    }
    if let Some(value) = object.get("AsyncPathfindingThreadsCount") {
        value
            .as_u64()
            .filter(|n| *n > 0 && *n <= u64::from(u32::MAX))?;
    }
    let mut settings = Settings {
        pillagers: crate::pillagers::Rules::parse(object)?,
        claims: crate::claims::ClaimConfig::parse(object)?,
        patrols: crate::patrols::PatrolConfig::parse(object)?,
        disable_job_site_release: match object.get("RecruitTablesPOIReleasing") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        require_arrows: match object.get("RangedRecruitsNeedArrowsToShoot") {
            Some(value) => value.as_bool()?,
            None => false,
        },
        disable_cavalry_horses: match object.get("RecruitHorseUnitsHorse") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        // RecruitsServerConfig.java:331-339 enables periodic needs updates by default.
        pause_needs_updates: match object.get("RecruitsUpdateHungerAndMorale") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        // RecruitsServerConfig.java:321–329 defaults to no starvation damage.
        starving: match object.get("RecruitsStarving") {
            Some(value) => value.as_bool()?,
            None => false,
        },
        noble_without_villagers: match object.get("NobleVillagerNeedsVillagers") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        disable_noble_spawns: match object.get("NobleVillagerSpawns") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        disable_golem_override: match object.get("OverrideIronGolemSpawn") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        profession_block_trades: match object.get("ShouldProfessionBlocksTrade") {
            Some(value) => value.as_bool()?,
            None => false,
        },
        disable_chunk_loading: match object.get("RecruitsChunkLoading") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        disable_pillager_friendly_fire: match object.get("PillagerFriendlyFire") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        disable_arrow_cleaning: match object.get("AllowArrowCleaning") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        disable_corpse_compat: match object.get("CompatCorpseMod") {
            Some(value) => !value.as_bool()?,
            None => false,
        },
        no_damage_immunity: match object.get("NoDamageImmunity") {
            Some(value) => value.as_bool()?,
            None => false,
        },
        ..Settings::default()
    };
    for (key, target) in [
        ("FactionCreationCost", &mut settings.factions.creation_cost),
        ("MaxPlayersInFaction", &mut settings.factions.max_players),
        ("MaxNPCsInFaction", &mut settings.factions.max_npcs),
        (
            "MaxRecruitsForPlayer",
            &mut settings.factions.max_player_npcs,
        ),
    ] {
        if let Some(value) = object.get(key) {
            *target = value.as_u64().filter(|n| *n <= 1453)? as u32;
        }
    }
    if let Some(value) = object.get("ShouldFactionManagingBeAllowed") {
        settings.factions.manage = value.as_bool()?;
    }
    if let Some(value) = object.get("MaxSpawnRecruitsInVillage") {
        settings.max_village_recruits =
            Some(value.as_u64().filter(|n| (1..=1453).contains(n))? as u16);
    }
    if settings.factions.max_player_npcs == 0 {
        return None;
    }
    for (key, target) in [
        ("ShouldFactionEditingBeAllowed", &mut settings.factions.edit),
        ("GlobalTeamSetting", &mut settings.factions.global_team),
        (
            "GlobalTeamSeeFriendlyInvisibleSetting",
            &mut settings.factions.see_friendly_invisibles,
        ),
        (
            "GlobalTeamFriendlyFireSetting",
            &mut settings.factions.friendly_fire,
        ),
    ] {
        if let Some(value) = object.get(key) {
            *target = value.as_bool()?;
        }
    }
    if let Some(value) = object.get("RecruitCurrency") {
        let id = value.as_str()?;
        settings.hire_currency = Some(if id.contains(':') {
            id.to_owned()
        } else {
            format!("minecraft:{id}")
        });
    }
    if let Some(value) = object.get("RecruitsPayment") {
        settings.payment.enabled = value.as_bool()?;
    }
    if let Some(value) = object.get("RecruitsPaymentInterval") {
        settings.payment.interval_ticks =
            value.as_u64().filter(|n| (1..=1453).contains(n))? as u32 * 1200;
    }
    if let Some(value) = object.get("RecruitsPaymentAmount") {
        settings.payment.amount = value.as_u64().filter(|n| (1..=1453).contains(n))? as u16;
    }
    if let Some(value) = object.get("RecruitsNoPaymentAction") {
        settings.payment.action = match value.as_str()?.to_ascii_uppercase().as_str() {
            "MORALE_LOSS" => NoPaymentAction::MoraleLoss,
            "DISBAND" => NoPaymentAction::Disband,
            "DISBAND_KEEP_TEAM" => NoPaymentAction::DisbandKeepTeam,
            "DESPAWN" => NoPaymentAction::Despawn,
            _ => return None,
        };
    }
    // RecruitsServerConfig.java:198-244 permits integer prices from 0 to 1453.
    for (index, (_, key)) in HIRE_COST_KEYS.iter().enumerate() {
        if let Some(value) = object.get(*key) {
            settings.hire_costs[index] = Some(value.as_u64().filter(|cost| *cost <= 1453)? as u16);
        }
    }
    for (index, (_, key)) in EQUIPMENT_KEYS.iter().enumerate() {
        if let Some(value) = object.get(*key) {
            let sets = value
                .as_array()?
                .iter()
                .map(|value| {
                    let slots = value.as_array()?;
                    let mut set: [String; 6] = Default::default();
                    for (slot, value) in set.iter_mut().zip(slots) {
                        let id = value.as_str()?;
                        *slot = if id.is_empty() || id.contains(':') {
                            id.to_owned()
                        } else {
                            format!("minecraft:{id}")
                        };
                    }
                    Some(set)
                })
                .collect::<Option<Vec<_>>>()?;
            settings.start_equipment[index] = Some(sets);
        }
    }
    if let Some(value) = object.get("MountWhitelist") {
        settings.mount_whitelist = Some(
            value
                .as_array()?
                .iter()
                .map(|entry| entry.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    // RecruitsServerConfig.java:148-154: restart-time XP threshold, 50..14530.
    if let Some(value) = object.get("RecruitsMaxXpForLevelUp") {
        settings.xp_threshold = Some(
            value
                .as_u64()
                .filter(|xp| (50..=u64::from(MAX_XP_THRESHOLD)).contains(xp))? as u32,
        );
    }
    // RecruitsServerConfig.java:156-162.
    if let Some(value) = object.get("RecruitsMaxXpLevel") {
        settings.max_xp_level = Some(
            value
                .as_u64()
                .filter(|level| (10..=u64::from(MAX_XP_LEVEL)).contains(level))? as u16,
        );
    }
    if let Some(value) = object.get("FoodBlackList") {
        settings.food_blacklist = Some(
            value
                .as_array()?
                .iter()
                .map(|entry| entry.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    if let Some(value) = object.get("TargetBlackList") {
        settings.target_blacklist = Some(
            value
                .as_array()?
                .iter()
                .map(|entry| entry.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    if let Some(value) = object.get("AcceptedDamagesourceImmunity") {
        settings.accepted_damage_immunity = Some(
            value
                .as_array()?
                .iter()
                .map(|entry| entry.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    Some(settings)
}

pub(crate) fn load() {
    let path = moddedmc_api::data_dir().join("server.json");
    let value = match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Some(settings) => {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    for (key, reason) in [
                        (
                            "UpdateCheckerServerside",
                            "NeoForge's update checker is not available for native mods",
                        ),
                        (
                            "UseAsyncPathfinding",
                            "the native host owns path scheduling",
                        ),
                        (
                            "AsyncPathfindingThreadsCount",
                            "the native host owns path workers",
                        ),
                        (
                            "FogOfWarEnabled",
                            "the source setting controls the client world map",
                        ),
                    ] {
                        if value.get(key).is_some() {
                            moddedmc_api::warn(&format!(
                                "Recruits: {key} has no native effect: {reason}"
                            ));
                        }
                    }
                }
                settings
            }
            None => {
                moddedmc_api::warn("Recruits: invalid server.json; using defaults");
                Settings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            moddedmc_api::warn(&format!("Recruits: cannot read server.json: {error}"));
            Settings::default()
        }
    };
    let _ = SETTINGS.set(value);
}

pub(crate) fn claims() -> crate::claims::ClaimConfig {
    SETTINGS
        .get()
        .map_or_else(crate::claims::ClaimConfig::default, |s| s.claims)
}

pub(crate) fn chunk_loading() -> bool {
    SETTINGS.get().is_none_or(|s| !s.disable_chunk_loading)
}

pub(crate) fn pillager_friendly_fire() -> bool {
    SETTINGS
        .get()
        .is_none_or(|s| !s.disable_pillager_friendly_fire)
}

pub(crate) fn pillagers() -> crate::pillagers::Rules {
    SETTINGS
        .get()
        .map_or_else(crate::pillagers::Rules::default, |s| s.pillagers)
}

pub(crate) fn arrow_cleaning() -> bool {
    SETTINGS.get().is_none_or(|s| !s.disable_arrow_cleaning)
}

pub(crate) fn corpse_compat() -> bool {
    SETTINGS.get().is_none_or(|s| !s.disable_corpse_compat)
}

pub(crate) fn release_job_site() -> bool {
    SETTINGS.get().is_none_or(|s| !s.disable_job_site_release)
}

const DEFAULT_IMMUNITY_SOURCES: &[&str] = &[
    "inFire",
    "lava",
    "sweetBerryBush",
    "cactus",
    "lightningBolt",
    "inWall",
    "hotFloor",
    "outOfWorld",
    "drown",
];

impl Settings {
    fn reset_damage_cooldown(&self, message_id: &str) -> bool {
        self.no_damage_immunity
            && !self.accepted_damage_immunity.as_ref().map_or_else(
                || DEFAULT_IMMUNITY_SOURCES.contains(&message_id),
                |sources| sources.iter().any(|source| source == message_id),
            )
    }
}

pub(crate) fn no_damage_immunity() -> bool {
    SETTINGS.get().is_some_and(|s| s.no_damage_immunity)
}

pub(crate) fn reset_damage_cooldown(message_id: &str) -> bool {
    SETTINGS
        .get()
        .is_some_and(|s| s.reset_damage_cooldown(message_id))
}

pub(crate) fn patrols() -> crate::patrols::PatrolConfig {
    SETTINGS
        .get()
        .map_or_else(crate::patrols::PatrolConfig::default, |s| s.patrols)
}

pub(crate) fn require_arrows() -> bool {
    SETTINGS
        .get()
        .is_some_and(|settings| settings.require_arrows)
}

pub(crate) fn cavalry_horses() -> bool {
    !SETTINGS
        .get()
        .is_some_and(|settings| settings.disable_cavalry_horses)
}

pub(crate) fn noble_needs_villagers() -> bool {
    !SETTINGS
        .get()
        .is_some_and(|settings| settings.noble_without_villagers)
}

pub(crate) fn noble_spawns() -> bool {
    !SETTINGS.get().is_some_and(|s| s.disable_noble_spawns)
}

pub(crate) fn golem_override() -> bool {
    !SETTINGS.get().is_some_and(|s| s.disable_golem_override)
}

pub(crate) fn golem_census_full(recruits: usize) -> bool {
    let configured = SETTINGS.get().and_then(|s| s.max_village_recruits);
    golem_census_full_with_limit(recruits, configured)
}

fn golem_census_full_with_limit(recruits: usize, configured: Option<u16>) -> bool {
    // Released VillagerEvents tests list1.size() > 1 at the default census.
    // Preserve the native inclusive cap for explicitly non-default overrides.
    match configured {
        None | Some(1) => recruits > 1,
        Some(maximum) => recruits >= usize::from(maximum),
    }
}

#[test]
fn default_golem_census_allows_one_existing_recruit() -> Result<(), &'static str> {
    let absent = parse("{}").ok_or("missing default configuration")?;
    let explicit = parse(r#"{"MaxSpawnRecruitsInVillage":1}"#).ok_or("explicit default")?;
    assert_eq!(absent.max_village_recruits, None);
    assert_eq!(explicit.max_village_recruits, Some(1));
    for configured in [
        None,
        absent.max_village_recruits,
        explicit.max_village_recruits,
    ] {
        assert!(!golem_census_full_with_limit(0, configured));
        assert!(!golem_census_full_with_limit(1, configured));
        assert!(golem_census_full_with_limit(2, configured));
        assert!(golem_census_full_with_limit(3, configured));
    }
    Ok(())
}

#[test]
fn nondefault_golem_census_preserves_the_native_inclusive_cap() -> Result<(), &'static str> {
    for maximum in [2_u16, 5, 1453] {
        let settings = parse(&format!(r#"{{"MaxSpawnRecruitsInVillage":{maximum}}}"#))
            .ok_or("explicit override")?;
        let configured = settings.max_village_recruits;
        assert_eq!(configured, Some(maximum));
        let maximum = usize::from(maximum);
        assert!(!golem_census_full_with_limit(maximum - 1, configured));
        assert!(golem_census_full_with_limit(maximum, configured));
        assert!(golem_census_full_with_limit(maximum + 1, configured));
    }
    assert!(parse(r#"{"MaxSpawnRecruitsInVillage":0}"#).is_none());
    assert!(parse(r#"{"MaxSpawnRecruitsInVillage":1454}"#).is_none());
    assert!(parse(r#"{"MaxSpawnRecruitsInVillage":"1"}"#).is_none());
    Ok(())
}

pub(crate) fn profession_block_trades() -> bool {
    SETTINGS.get().is_some_and(|s| s.profession_block_trades)
}

pub(crate) fn update_hunger_and_morale() -> bool {
    !SETTINGS
        .get()
        .is_some_and(|settings| settings.pause_needs_updates)
}

pub(crate) fn hire_cost(class: Class) -> u16 {
    SETTINGS.get().map_or_else(
        || class.profile().hire_cost,
        |settings| settings.hire_cost(class),
    )
}

pub(crate) fn starting_equipment(class: Class, seed: u64) -> Option<[Option<Vec<u8>>; 6]> {
    let settings = SETTINGS.get()?;
    let class = if class == Class::Noble {
        Class::Shieldman
    } else {
        class
    };
    let index = EQUIPMENT_KEYS
        .iter()
        .position(|(candidate, _)| *candidate == class)?;
    settings.start_equipment[index].as_ref()?;
    let set = settings.equipment_set(class, seed);
    Some(std::array::from_fn(|index| {
        let id = &set?[index];
        if id.is_empty() || !crate::units::registered_item(id) {
            return None;
        }
        crate::model::stack(id)
    }))
}

pub(crate) fn mount_allowed(kind: &str) -> bool {
    SETTINGS.get().map_or_else(
        || DEFAULT_MOUNTS.iter().any(|id| mount_matches(id, kind)),
        |settings| settings.mount_allowed(kind),
    )
}

pub(crate) fn hire_currency(is_registered: impl FnOnce(&str) -> bool) -> &'static str {
    SETTINGS.get().map_or(DEFAULT_HIRE_CURRENCY, |settings| {
        settings.hire_currency(is_registered)
    })
}

pub(crate) fn xp_threshold() -> u32 {
    SETTINGS
        .get()
        .and_then(|settings| settings.xp_threshold)
        .unwrap_or(DEFAULT_XP_THRESHOLD)
}

pub(crate) fn max_xp_level() -> u16 {
    SETTINGS
        .get()
        .and_then(|settings| settings.max_xp_level)
        .unwrap_or(DEFAULT_MAX_XP_LEVEL)
}

pub(crate) fn starving() -> bool {
    SETTINGS.get().is_some_and(|settings| settings.starving)
}

pub(crate) fn food_blacklisted(id: &str) -> bool {
    SETTINGS.get().map_or_else(
        || DEFAULT_FOOD_BLACKLIST.contains(&id),
        |settings| settings.food_blacklisted(id),
    )
}

pub(crate) fn target_blacklisted(id: &str) -> bool {
    SETTINGS.get().map_or_else(
        || Settings::default().target_blacklisted(id),
        |settings| settings.target_blacklisted(id),
    )
}
