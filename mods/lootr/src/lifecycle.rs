//! Persist absolute game-time deadlines in the same archive as claims.
//! Policy follows Lootr's global, loot-table, namespace and dimension filters.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Default, Deserialize, Serialize)]
pub(crate) struct Schedule {
    #[serde(default)]
    pub refresh_at: Option<i64>,
    #[serde(default)]
    pub decay_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Policy {
    pub all: bool,
    pub ticks: i64,
    pub tables: BTreeSet<String>,
    pub namespaces: BTreeSet<String>,
    pub dimensions: BTreeSet<String>,
    pub perform_while_ticking: bool,
    pub start_while_ticking: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            all: false,
            ticks: 6000,
            tables: BTreeSet::new(),
            namespaces: BTreeSet::new(),
            dimensions: BTreeSet::new(),
            perform_while_ticking: true,
            start_while_ticking: false,
        }
    }
}

impl Policy {
    pub fn matches(&self, table: Option<&str>, dimension: &str) -> bool {
        self.all
            || self.dimensions.contains(dimension)
            || table.is_some_and(|table| {
                self.tables.contains(table)
                    || table
                        .split_once(':')
                        .is_some_and(|(namespace, _)| self.namespaces.contains(namespace))
            })
    }

    pub fn enabled(&self) -> bool {
        self.all
            || !self.tables.is_empty()
            || !self.namespaces.is_empty()
            || !self.dimensions.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    pub save_mode: SaveMode,
    pub refresh: Policy,
    pub decay: Policy,
    pub replace_when_decayed: bool,
    pub disable_conversion: bool,
    pub brushables_self_support: bool,
    pub check_world_border: bool,
    pub convert_structure_item_frames: bool,
    pub convert_elytras_to_item_frames: bool,
    pub convert_elytras_to_chests: bool,
    pub item_frames_self_support: bool,
    pub power_comparators: bool,
    pub custom_trapped: bool,
    pub team_loot: bool,
    pub pinned_team_resolver: Option<String>,
    pub blast_resistance: ResistanceMode,
    pub break_mode: BreakMode,
    pub enable_fake_player_break: bool,
    pub should_drop_player_loot: bool,
    pub break_to_drop_loot: bool,
    pub bypass_spawn_protection: bool,
    pub report_unresolved_tables: bool,
    pub perform_piecewise_check: bool,
    pub disable_message_styles: bool,
    pub disable_notifications: bool,
    pub maximum_notification_delay: i64,
    pub tick_delay: i64,
    pub randomise_seed: Option<bool>,
    pub restrictions: Restrictions,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            save_mode: SaveMode::Smart,
            refresh: Policy::default(),
            decay: Policy::default(),
            replace_when_decayed: false,
            disable_conversion: false,
            brushables_self_support: false,
            check_world_border: true,
            convert_structure_item_frames: true,
            convert_elytras_to_item_frames: true,
            convert_elytras_to_chests: false,
            item_frames_self_support: false,
            power_comparators: true,
            custom_trapped: false,
            team_loot: false,
            pinned_team_resolver: None,
            blast_resistance: ResistanceMode::None,
            break_mode: BreakMode::Default,
            enable_fake_player_break: false,
            should_drop_player_loot: false,
            break_to_drop_loot: false,
            bypass_spawn_protection: true,
            report_unresolved_tables: true,
            perform_piecewise_check: true,
            disable_message_styles: false,
            disable_notifications: false,
            maximum_notification_delay: 600,
            tick_delay: 20,
            randomise_seed: None,
            restrictions: Restrictions::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveMode {
    Always,
    Smart,
    WhenOpened,
}

impl SaveMode {
    pub fn initial_save(self, reduce_files: bool) -> bool {
        self == Self::Always || (self == Self::Smart && !reduce_files)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakMode {
    Default,
    Always,
    Never,
}

impl BreakMode {
    pub fn permits(self, protected: bool, creative: bool, sneaking: bool) -> bool {
        !protected
            || match self {
                Self::Default => sneaking,
                Self::Always => true,
                Self::Never => creative && sneaking,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResistanceMode {
    None,
    Resistant,
    Immune,
}

impl ResistanceMode {
    pub fn strength(self) -> f32 {
        match self {
            Self::None => 2.5,
            Self::Resistant => 16.0,
            Self::Immune => f32::MAX,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Restrictions {
    dimensions_allowed: BTreeSet<String>,
    dimensions_denied: BTreeSet<String>,
    dimension_namespaces_allowed: BTreeSet<String>,
    dimension_namespaces_denied: BTreeSet<String>,
    tables_denied: BTreeSet<String>,
    table_namespaces_denied: BTreeSet<String>,
    tables_forced: BTreeSet<String>,
}

impl Restrictions {
    /// The release evaluates namespace and exact dimension filters independently;
    /// a blacklist always wins, even when the corresponding whitelist matches.
    pub fn dimension_blocked(&self, dimension: &str) -> bool {
        let Some((namespace, _)) = dimension.split_once(':') else {
            return true;
        };
        (!self.dimension_namespaces_allowed.is_empty()
            && !self.dimension_namespaces_allowed.contains(namespace))
            || self.dimension_namespaces_denied.contains(namespace)
            || (!self.dimensions_allowed.is_empty() && !self.dimensions_allowed.contains(dimension))
            || self.dimensions_denied.contains(dimension)
    }

    /// The force whitelist removes exact entries from the explicit and built-in
    /// blacklist, but does not override a namespace blacklist.
    pub fn table_blocked(&self, table: &str) -> bool {
        let Some((namespace, _)) = table.split_once(':') else {
            return true;
        };
        self.table_namespaces_denied.contains(namespace)
            || (!self.tables_forced.contains(table)
                && (self.tables_denied.contains(table)
                    || matches!(
                        table,
                        "twilightforest:structures/stronghold_boss" | "atum:chests/pharaoh"
                    )))
    }
}

impl Config {
    /// Port-specific, strict key/value syntax. Unknown settings are rejected
    /// so administrators cannot unknowingly enable an unsupported behavior.
    pub fn parse(input: &str) -> Option<Self> {
        let mut config = Self::default();
        let mut seen = BTreeSet::new();
        for line in input.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let (key, value) = (key.trim(), value.trim());
            // Keep the existing port syntax while accepting the release IDs.
            let key = match key {
                "perform_refresh_while_ticking" => "refresh_perform_while_ticking",
                "perform_decay_while_ticking" => "decay_perform_while_ticking",
                "start_refresh_while_ticking" => "refresh_start_while_ticking",
                "start_decay_while_ticking" => "decay_start_while_ticking",
                key => key,
            };
            if !seen.insert(key) {
                return None;
            }
            if key == "replace_when_decayed" {
                config.replace_when_decayed = parse_bool(value)?;
                continue;
            }
            if key == "disable" {
                config.disable_conversion = parse_bool(value)?;
                continue;
            }
            if key == "save_mode" {
                config.save_mode = if value.eq_ignore_ascii_case("always") {
                    SaveMode::Always
                } else if value.eq_ignore_ascii_case("when_opened") {
                    SaveMode::WhenOpened
                } else {
                    SaveMode::Smart
                };
                continue;
            }
            if key == "convert_elytras_to_item_frames" {
                config.convert_elytras_to_item_frames = parse_bool(value)?;
                continue;
            }
            if key == "convert_elytras_to_chests" {
                config.convert_elytras_to_chests = parse_bool(value)?;
                continue;
            }
            if key == "item_frames_self_support" {
                config.item_frames_self_support = parse_bool(value)?;
                continue;
            }
            if key == "convert_structure_item_frames" {
                config.convert_structure_item_frames = parse_bool(value)?;
                continue;
            }
            if key == "check_world_border" {
                config.check_world_border = parse_bool(value)?;
                continue;
            }
            if key == "custom_trapped" {
                config.custom_trapped = parse_bool(value)?;
                continue;
            }
            if key == "power_comparators" {
                config.power_comparators = parse_bool(value)?;
                continue;
            }
            if key == "team_loot" {
                config.team_loot = parse_bool(value)?;
                continue;
            }
            if key == "brushables_self_support" {
                config.brushables_self_support = parse_bool(value)?;
                continue;
            }
            if key == "blast_resistance" {
                config.blast_resistance = match value {
                    "none" => ResistanceMode::None,
                    "resistant" => ResistanceMode::Resistant,
                    "immune" => ResistanceMode::Immune,
                    _ => return None,
                };
                continue;
            }
            if key == "enable_fake_player_break" {
                config.enable_fake_player_break = parse_bool(value)?;
                continue;
            }
            if key == "should_drop_player_loot" {
                config.should_drop_player_loot = parse_bool(value)?;
                continue;
            }
            if key == "bypass_spawn_protection" {
                config.bypass_spawn_protection = parse_bool(value)?;
                continue;
            }
            if key == "break_to_drop_loot" {
                config.break_to_drop_loot = parse_bool(value)?;
                continue;
            }
            if key == "break_mode" {
                config.break_mode = match value {
                    "default" => BreakMode::Default,
                    "always" => BreakMode::Always,
                    "never" => BreakMode::Never,
                    _ => return None,
                };
                continue;
            }
            if key == "report_unresolved_tables" {
                config.report_unresolved_tables = parse_bool(value)?;
                continue;
            }
            if key == "perform_piecewise_check" {
                config.perform_piecewise_check = parse_bool(value)?;
                continue;
            }
            if key == "disable_message_styles" {
                config.disable_message_styles = parse_bool(value)?;
                continue;
            }
            if key == "disable_notifications" {
                config.disable_notifications = parse_bool(value)?;
                continue;
            }
            if key == "maximum_notification_delay" {
                let ticks = value.parse::<i64>().ok()?;
                if !(-1..=i64::from(i32::MAX)).contains(&ticks) {
                    return None;
                }
                config.maximum_notification_delay = ticks;
                continue;
            }
            if key == "tick_delay" {
                let ticks = value.parse::<i64>().ok()?;
                if !(0..=i64::from(i32::MAX)).contains(&ticks) {
                    return None;
                }
                config.tick_delay = ticks;
                continue;
            }
            if key == "randomise_seed" {
                config.randomise_seed = Some(parse_bool(value)?);
                continue;
            }
            if key == "pinned_team_resolver" {
                if matches!(value, "" | "lootr:default") {
                    config.pinned_team_resolver = None;
                } else if crate::team::valid_id(value) {
                    config.pinned_team_resolver = Some(value.into());
                } else {
                    return None;
                }
                continue;
            }
            let restrictions = &mut config.restrictions;
            let restriction = match key {
                "dimension_whitelist" => Some((&mut restrictions.dimensions_allowed, true)),
                "dimension_blacklist" => Some((&mut restrictions.dimensions_denied, true)),
                "modid_dimension_whitelist" => {
                    Some((&mut restrictions.dimension_namespaces_allowed, false))
                }
                "modid_dimension_blacklist" => {
                    Some((&mut restrictions.dimension_namespaces_denied, false))
                }
                "loot_table_blacklist" => Some((&mut restrictions.tables_denied, true)),
                "loot_table_modid_blacklist" => {
                    Some((&mut restrictions.table_namespaces_denied, false))
                }
                "loot_table_force_whitelist" => Some((&mut restrictions.tables_forced, true)),
                _ => None,
            };
            if let Some((target, resource)) = restriction {
                *target = list(value, resource)?;
                continue;
            }
            let (prefix, field) = key.split_once('_')?;
            let policy = match prefix {
                "refresh" => &mut config.refresh,
                "decay" => &mut config.decay,
                _ => return None,
            };
            match field {
                "all" => policy.all = parse_bool(value)?,
                "value" => {
                    let ticks = value.parse::<i64>().ok()?;
                    if !(0..=i64::from(i32::MAX)).contains(&ticks) {
                        return None;
                    }
                    policy.ticks = ticks;
                }
                "loot_tables" => policy.tables = list(value, true)?,
                "loot_table_modids" => policy.namespaces = list(value, false)?,
                "dimensions" => policy.dimensions = list(value, true)?,
                "perform_while_ticking" => policy.perform_while_ticking = parse_bool(value)?,
                "start_while_ticking" => policy.start_while_ticking = parse_bool(value)?,
                _ => return None,
            }
        }
        Some(config)
    }

    #[cfg(test)]
    pub fn enabled(&self) -> bool {
        self.refresh.enabled() || self.decay.enabled()
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn list(value: &str, resource: bool) -> Option<BTreeSet<String>> {
    if value.is_empty() {
        return Some(BTreeSet::new());
    }
    let mut entries = BTreeSet::new();
    for item in value.split(',').map(str::trim) {
        let legal = |part: &str, path: bool| {
            !part.is_empty()
                && part.bytes().all(|b| {
                    b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || matches!(b, b'_' | b'-' | b'.')
                        || (path && b == b'/')
                })
        };
        if resource {
            let (namespace, path) = item.split_once(':')?;
            if !legal(namespace, false) || !legal(path, true) {
                return None;
            }
        } else if !legal(item, false) {
            return None;
        }
        entries.insert(item.into());
    }
    Some(entries)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Refresh,
    Decay,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StructureMatches {
    pub refresh: bool,
    pub decay: bool,
}

impl Schedule {
    pub fn valid(&self) -> bool {
        self.refresh_at.is_none_or(|at| at >= 0) && self.decay_at.is_none_or(|at| at >= 0)
    }

    /// Decay has precedence over refresh, as in the Java open and tick paths.
    pub fn due(&self, config: &Config, now: i64, ticking: bool) -> Action {
        if self.decay_at.is_some_and(|at| now >= at)
            && (!ticking || config.decay.perform_while_ticking)
        {
            Action::Decay
        } else if self.refresh_at.is_some_and(|at| now >= at)
            && (!ticking || config.refresh.perform_while_ticking)
        {
            Action::Refresh
        } else {
            Action::None
        }
    }

    /// Start only on open by default. An already-running deadline is never
    /// extended by repeated opens, nor by a restart or a config duration edit.
    pub fn begin(
        &mut self,
        config: &Config,
        now: i64,
        table: Option<&str>,
        dimension: &str,
        ticking: bool,
        structures: StructureMatches,
    ) -> bool {
        let previous = self.clone();
        for (deadline, policy, structure) in [
            (&mut self.decay_at, &config.decay, structures.decay),
            (&mut self.refresh_at, &config.refresh, structures.refresh),
        ] {
            if deadline.is_none()
                && (!ticking || policy.start_while_ticking)
                && (policy.matches(table, dimension) || structure)
            {
                *deadline = now.checked_add(policy.ticks).filter(|at| *at >= 0);
            }
        }
        *self != previous
    }

    /// An already-open native menu must expire only when the source policy
    /// performs refresh/decay while ticking. Open-only deadlines are checked
    /// on the next use, not in a live screen's validity/change callbacks.
    pub fn active_menu_deadline(&self, config: &Config) -> Option<i64> {
        self.refresh_at
            .filter(|_| config.refresh.perform_while_ticking)
            .into_iter()
            .chain(self.decay_at.filter(|_| config.decay.perform_while_ticking))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_storage_obeys_all_save_modes() {
        assert!(Config::default().save_mode.initial_save(false));
        assert!(!Config::default().save_mode.initial_save(true));
        assert!(
            Config::parse("save_mode=ALWAYS")
                .unwrap()
                .save_mode
                .initial_save(true)
        );
        assert!(
            !Config::parse("save_mode=when_opened")
                .unwrap()
                .save_mode
                .initial_save(false)
        );
        assert_eq!(
            Config::parse("save_mode=unknown").unwrap().save_mode,
            SaveMode::Smart
        );
    }

    #[test]
    fn end_ship_and_frame_support_defaults_match_release() {
        let defaults = Config::default();
        assert!(defaults.convert_elytras_to_item_frames);
        assert!(!defaults.convert_elytras_to_chests);
        assert!(!defaults.item_frames_self_support);
        let changed = Config::parse(
            "convert_elytras_to_item_frames=false\nconvert_elytras_to_chests=true\nitem_frames_self_support=true",
        ).unwrap();
        assert!(!changed.convert_elytras_to_item_frames);
        assert!(changed.convert_elytras_to_chests);
        assert!(changed.item_frames_self_support);
    }

    #[test]
    fn brushables_fall_by_default_and_can_self_support() {
        assert!(!Config::default().brushables_self_support);
        assert!(
            Config::parse("brushables_self_support=true")
                .unwrap()
                .brushables_self_support
        );
        assert!(Config::parse("brushables_self_support=yes").is_none());
    }

    #[test]
    fn break_modes_match_release_for_protected_and_ordinary_blocks() {
        assert_eq!(Config::default().break_mode, BreakMode::Default);
        assert!(!Config::default().enable_fake_player_break);
        assert!(
            Config::parse("enable_fake_player_break=true")
                .unwrap()
                .enable_fake_player_break
        );
        assert!(Config::parse("enable_fake_player_break=yes").is_none());
        for (name, mode, allowed) in [
            ("default", BreakMode::Default, [false, true, false, true]),
            ("always", BreakMode::Always, [true, true, true, true]),
            ("never", BreakMode::Never, [false, false, false, true]),
        ] {
            assert_eq!(
                Config::parse(&format!("break_mode={name}"))
                    .unwrap()
                    .break_mode,
                mode
            );
            for ((creative, sneaking), expected) in
                [(false, false), (false, true), (true, false), (true, true)]
                    .into_iter()
                    .zip(allowed)
            {
                assert_eq!(mode.permits(true, creative, sneaking), expected);
                assert!(mode.permits(false, creative, sneaking));
            }
        }
        assert!(Config::parse("break_mode=invalid").is_none());
        assert!(Config::parse("break_mode=always\nbreak_mode=never").is_none());
    }

    #[test]
    fn report_unresolved_tables_defaults_on_and_is_strict() {
        assert!(Config::default().report_unresolved_tables);
        assert!(
            !Config::parse("report_unresolved_tables=false")
                .unwrap()
                .report_unresolved_tables
        );
        assert!(
            Config::parse("report_unresolved_tables=true")
                .unwrap()
                .report_unresolved_tables
        );
        assert!(Config::parse("report_unresolved_tables=0").is_none());
        assert!(
            Config::parse("report_unresolved_tables=true\nreport_unresolved_tables=false")
                .is_none()
        );
    }

    #[test]
    fn resistance_mode_matches_release() {
        assert_eq!(Config::default().blast_resistance, ResistanceMode::None);
        for (name, mode, strength) in [
            ("none", ResistanceMode::None, 2.5),
            ("resistant", ResistanceMode::Resistant, 16.0),
            ("immune", ResistanceMode::Immune, f32::MAX),
        ] {
            let parsed = Config::parse(&format!("blast_resistance={name}")).unwrap();
            assert_eq!(parsed.blast_resistance, mode);
            assert!((parsed.blast_resistance.strength() - strength).abs() < f32::EPSILON);
        }
        assert!(Config::parse("blast_resistance=invalid").is_none());
        assert!(Config::parse("blast_resistance=none\nblast_resistance=immune").is_none());
    }

    #[test]
    fn comparator_setting_defaults_on_and_is_strict() {
        assert!(Config::default().power_comparators);
        assert!(
            Config::parse("power_comparators=true")
                .unwrap()
                .power_comparators
        );
        assert!(
            !Config::parse("power_comparators=false")
                .unwrap()
                .power_comparators
        );
        assert!(Config::parse("power_comparators=0").is_none());
        assert!(Config::parse("power_comparators=true\npower_comparators=false").is_none());
    }

    #[test]
    fn conversion_border_check_defaults_on_and_is_strict() {
        assert!(Config::default().check_world_border);
        assert!(
            Config::parse("check_world_border=true")
                .unwrap()
                .check_world_border
        );
        assert!(
            !Config::parse("check_world_border=false")
                .unwrap()
                .check_world_border
        );
        assert!(Config::parse("check_world_border=yes").is_none());
        assert!(Config::parse("check_world_border=true\ncheck_world_border=false").is_none());
    }

    #[test]
    fn conversion_disable_defaults_off_and_is_strict() {
        assert!(!Config::default().disable_conversion);
        assert!(Config::parse("disable=true").unwrap().disable_conversion);
        assert!(!Config::parse("disable=false").unwrap().disable_conversion);
        assert!(Config::parse("disable=yes").is_none());
        assert!(Config::parse("disable=true\ndisable=false").is_none());
    }

    #[test]
    fn released_notification_and_scheduler_keys_are_strict() {
        let config = Config::parse(
            "disable_message_styles=true\ndisable_notifications=true\nmaximum_notification_delay=-1\ntick_delay=40\nrandomise_seed=false\npinned_team_resolver=minecraft:vanilla_default\nperform_refresh_while_ticking=false\nstart_decay_while_ticking=true",
        ).unwrap();
        assert!(config.disable_message_styles && config.disable_notifications);
        assert_eq!(config.maximum_notification_delay, -1);
        assert_eq!(config.tick_delay, 40);
        assert_eq!(config.randomise_seed, Some(false));
        assert_eq!(
            config.pinned_team_resolver.as_deref(),
            Some("minecraft:vanilla_default")
        );
        assert_eq!(
            Config::parse("pinned_team_resolver=other:resolver")
                .unwrap()
                .pinned_team_resolver
                .as_deref(),
            Some("other:resolver")
        );
        assert!(!config.refresh.perform_while_ticking && config.decay.start_while_ticking);
        for invalid in [
            "maximum_notification_delay=-2",
            "tick_delay=-1",
            "pinned_team_resolver=invalid resolver",
            "perform_refresh_while_ticking=false\nrefresh_perform_while_ticking=true",
        ] {
            assert!(Config::parse(invalid).is_none());
        }
    }

    #[test]
    fn conversion_restrictions_match_release_precedence() {
        let defaults = Config::default().restrictions;
        assert!(!defaults.dimension_blocked("minecraft:overworld"));
        assert!(!defaults.table_blocked("minecraft:chests/simple_dungeon"));
        assert!(defaults.table_blocked("twilightforest:structures/stronghold_boss"));
        assert!(defaults.table_blocked("atum:chests/pharaoh"));
        let restrictions = Config::parse(
            "dimension_whitelist=minecraft:overworld,minecraft:the_nether,other:world\n\
             dimension_blacklist=minecraft:the_nether\n\
             modid_dimension_whitelist=minecraft\n\
             loot_table_blacklist=minecraft:chests/simple_dungeon,lootr:tests/full_chest\n\
             loot_table_force_whitelist=minecraft:chests/simple_dungeon,lootr:tests/full_chest,atum:chests/pharaoh\n\
             loot_table_modid_blacklist=lootr",
        ).unwrap().restrictions;
        assert!(!restrictions.dimension_blocked("minecraft:overworld"));
        assert!(restrictions.dimension_blocked("minecraft:the_nether"));
        assert!(restrictions.dimension_blocked("minecraft:the_end"));
        assert!(restrictions.dimension_blocked("other:world"));
        assert!(!restrictions.table_blocked("minecraft:chests/simple_dungeon"));
        assert!(!restrictions.table_blocked("atum:chests/pharaoh"));
        assert!(restrictions.table_blocked("lootr:tests/full_chest"));
        let denied = Config::parse(
            "modid_dimension_whitelist=minecraft\nmodid_dimension_blacklist=minecraft",
        )
        .unwrap()
        .restrictions;
        assert!(denied.dimension_blocked("minecraft:overworld"));
        assert!(Config::parse("dimension_whitelist=bad").is_none());
        assert!(Config::parse("loot_table_modid_blacklist=bad:namespace").is_none());
        assert!(Config::parse("loot_table_blacklist=\nloot_table_blacklist=").is_none());
    }

    #[test]
    fn deadlines_survive_serialization_and_are_not_extended() {
        let config = Config::parse(
            "refresh_all=true\nrefresh_value=20\ndecay_loot_table_modids=minecraft\ndecay_value=40",
        )
        .unwrap();
        let mut schedule = Schedule::default();
        assert!(schedule.begin(
            &config,
            100,
            Some("minecraft:chests/test"),
            "minecraft:overworld",
            false,
            StructureMatches::default()
        ));
        assert!(!schedule.begin(
            &config,
            110,
            Some("minecraft:chests/test"),
            "minecraft:overworld",
            false,
            StructureMatches::default()
        ));
        let restored: Schedule =
            fastnbt::from_bytes(&fastnbt::to_bytes(&schedule).unwrap()).unwrap();
        assert_eq!(restored.due(&config, 119, true), Action::None);
        assert_eq!(restored.due(&config, 120, true), Action::Refresh);
        assert_eq!(restored.due(&config, 140, false), Action::Decay);
    }

    #[test]
    fn structure_matches_start_only_the_selected_timer() {
        let config = Config::default();
        let mut schedule = Schedule::default();
        assert!(schedule.begin(
            &config,
            100,
            None,
            "minecraft:overworld",
            false,
            StructureMatches {
                refresh: true,
                decay: false
            },
        ));
        assert_eq!(schedule.refresh_at, Some(6100));
        assert_eq!(schedule.decay_at, None);
    }

    #[test]
    fn open_only_refresh_remains_usable_until_next_open_while_tick_decay_still_applies() {
        let mut config = Config::default();
        config.refresh.perform_while_ticking = false;
        config.decay.perform_while_ticking = true;
        let schedule = Schedule {
            refresh_at: Some(110),
            decay_at: Some(150),
        };
        assert_eq!(schedule.active_menu_deadline(&config), Some(150));
        assert_eq!(schedule.due(&config, 120, true), Action::None);
        assert_eq!(schedule.due(&config, 120, false), Action::Refresh);
        assert_eq!(schedule.due(&config, 150, true), Action::Decay);
        config.decay.perform_while_ticking = false;
        assert_eq!(schedule.active_menu_deadline(&config), None);
        assert_eq!(schedule.due(&config, 151, true), Action::None);
        assert_eq!(schedule.due(&config, 151, false), Action::Decay);
        config.refresh.perform_while_ticking = true;
        assert_eq!(schedule.active_menu_deadline(&config), Some(110));
        assert_eq!(schedule.due(&config, 120, true), Action::Refresh);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn zero_duration_deadlines_are_immediately_due_after_reload() {
        let config = Config::parse("refresh_all=true\nrefresh_value=0").unwrap();
        let mut schedule = Schedule::default();
        assert!(schedule.begin(
            &config,
            100,
            None,
            "minecraft:overworld",
            false,
            StructureMatches::default()
        ));
        let restored: Schedule =
            fastnbt::from_bytes(&fastnbt::to_bytes(&schedule).unwrap()).unwrap();
        assert_eq!(restored.active_menu_deadline(&config), Some(100));
        assert_eq!(restored.due(&config, 100, true), Action::Refresh);

        let config = Config::parse("decay_all=true\ndecay_value=0").unwrap();
        let mut schedule = Schedule::default();
        assert!(schedule.begin(
            &config,
            100,
            None,
            "minecraft:overworld",
            false,
            StructureMatches::default()
        ));
        assert_eq!(schedule.due(&config, 100, false), Action::Decay);
        assert!(Config::parse("decay_value=-1").is_none());
    }

    #[test]
    fn defaults_and_filters_match_source_policy() {
        let default = Config::default();
        assert!(!default.enabled());
        let config = Config::parse("refresh_dimensions=minecraft:the_nether\nrefresh_start_while_ticking=true\ndecay_all=true\ndecay_perform_while_ticking=false").unwrap();
        let mut schedule = Schedule::default();
        assert!(schedule.begin(
            &config,
            3,
            None,
            "minecraft:the_nether",
            true,
            StructureMatches::default()
        ));
        assert_eq!(schedule.refresh_at, Some(6003));
        assert_eq!(schedule.decay_at, None);
        assert!(schedule.begin(
            &config,
            5,
            None,
            "minecraft:the_nether",
            false,
            StructureMatches::default()
        ));
        assert_eq!(schedule.due(&config, 6005, true), Action::Refresh);
        assert_eq!(schedule.due(&config, 6005, false), Action::Decay);
        assert!(Config::parse("refresh_value=-1").is_none());
        assert!(Config::parse("refresh_all=true\nrefresh_all=false").is_none());
        assert!(Config::parse("refresh_loot_tables=invalid").is_none());
    }
}
