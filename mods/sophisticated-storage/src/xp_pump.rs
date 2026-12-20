use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos,
    content::{self, ContentEvent, EntitySnapshot, World},
    entities::{self, Entity},
    interaction, multi_entity_cas,
    player_transactions::{self, SlotEdit},
    stacks,
};

use crate::{
    filters,
    inventory::Compound,
    stack_upgrades,
    tanks::{self, MB_PER_POINT},
};

pub(crate) const ID: &str = "sophisticatedstorage:xp_pump_upgrade";
const COOLDOWN: u64 = 5;
const PLAYER_SEARCH_RANGE: f64 = 3.0;
const DEFAULT_LEVEL: i32 = 10;
const MAX_LEVEL: i32 = 10_000;
const MAX_AUTOMATIC_TRANSFER: u32 = 1_000;
const MB_PER_DURABILITY: u32 = MB_PER_POINT / 2;
const STORE: usize = 0;
const STORE_ALL: usize = 1;
const TAKE: usize = 7;
const TAKE_ALL: usize = 8;
const TARGET_DOWN: usize = 11;
const TARGET_UP: usize = 12;
const DIRECTION: usize = 13;
const MEND: usize = 14;
const ENABLED: usize = 15;
const STORE_DOWN: usize = 18;
const STORE_UP: usize = 19;
const TAKE_DOWN: usize = 25;
const TAKE_UP: usize = 26;

static LOADED: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_LOADED: AtomicBool = AtomicBool::new(false);
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);
static MENDING_CONFIG: OnceLock<MendingConfig> = OnceLock::new();

// Older Hosts still run the ordinary Pump and its existing cell-based Mending.
// The optional archive+points path is needed only for a linked Tank.
fn linked_settlement() -> Option<player_transactions::ArchiveLevelTransfers> {
    static API: OnceLock<Option<player_transactions::ArchiveLevelTransfers>> = OnceLock::new();
    *API.get_or_init(|| player_transactions::require_archive_level_transfers().ok())
}

pub(crate) fn linked_available() -> bool {
    linked_settlement().is_some()
}

#[derive(Clone, Copy)]
struct MendingConfig {
    on: bool,
    max_points: u32,
}

impl Default for MendingConfig {
    fn default() -> Self {
        Self {
            on: true,
            max_points: 5,
        }
    }
}

impl MendingConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let fields = json.as_object()?;
        let defaults = Self::default();
        let on = match fields.get("mendingOn") {
            None => defaults.on,
            Some(value) => value.as_bool()?,
        };
        let max_points = match fields.get("maxXpPointsPerMending") {
            None => defaults.max_points,
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
        };
        (1..=20)
            .contains(&max_points)
            .then_some(Self { on, max_points })
    }

    fn allows(self, settings: &Compound) -> bool {
        self.on && mending(settings)
    }
}

fn config() -> MendingConfig {
    MENDING_CONFIG.get().copied().unwrap_or_default()
}

fn configure() {
    MENDING_CONFIG.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("xp-pump.json")) {
            Ok(bytes) => MendingConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid xp-pump.json; using release mending defaults");
                MendingConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => MendingConfig::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read xp-pump.json; using release mending defaults",
                );
                MendingConfig::default()
            }
        }
    });
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    configure();
    interaction::require_player_experience()?;
    interaction::require_player_experience_transaction()?;
    stacks::require_mending()?;
    moddedmc_api::tags::require()?;
    Ok(())
}

fn pump_settings(data: &Compound) -> impl Iterator<Item = &Compound> {
    stack_upgrades::installed(data).iter().filter_map(|entry| {
        let Value::Compound(upgrade) = entry else {
            return None;
        };
        (filters::item_id(upgrade) == Some(ID))
            .then(|| filters::settings(upgrade).unwrap_or(&DEFAULTS))
    })
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let active = active_data(world, pos).is_some_and(|data| pump_settings(&data).next().is_some());
    update_active(world, pos, active);
}

fn active_data(world: World<'_>, pos: Pos) -> Option<Compound> {
    if let Some((view, _, data)) = tanks::upgrade_view(world, pos) {
        return (view.position == pos).then_some(data);
    }
    let (_, _, bank, data) = tanks::menu::linked_upgrades(world, pos)?;
    (bank.is_primary() && linked_available()).then_some(data)
}

pub(crate) fn linked_changed(world: World<'_>, pos: Pos, data: Option<&Compound>) {
    let active =
        data.is_some_and(|owned| pump_settings(owned).next().is_some()) && linked_available();
    update_active(world, pos, active);
}

fn update_active(world: World<'_>, pos: Pos, active: bool) {
    if let Ok(mut loaded) = LOADED.lock() {
        if active {
            loaded.entry(world.id()).or_default().insert(pos);
            HAS_LOADED.store(true, Ordering::Release);
        } else if let Some(positions) = loaded.get_mut(&world.id())
            && positions.remove(&pos)
        {
            HAS_LOADED.store(
                loaded.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
    }
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if !(tanks::is_state(event.state) || tanks::is_state(event.previous)) {
            continue;
        }
        if event.reason == content::UNLOADED {
            if HAS_LOADED.load(Ordering::Acquire)
                && let Ok(mut loaded) = LOADED.lock()
            {
                if let Some(positions) = loaded.get_mut(&world.id()) {
                    positions.remove(&event.position);
                }
                HAS_LOADED.store(
                    loaded.values().any(|positions| !positions.is_empty()),
                    Ordering::Release,
                );
            }
        } else {
            changed(world, event.position);
        }
    }
    if !now.is_multiple_of(COOLDOWN) || !HAS_LOADED.load(Ordering::Acquire) {
        return;
    }
    let positions = LOADED
        .lock()
        .ok()
        .and_then(|loaded| loaded.get(&world.id()).cloned())
        .unwrap_or_default();
    if positions.is_empty() {
        return;
    }
    let Ok(entities) = entities::require() else {
        return;
    };
    let players = entities.players(world);
    let mending_config = config();
    for pos in positions {
        let Some(data) = active_data(world, pos) else {
            continue;
        };
        for settings in pump_settings(&data).filter(|settings| enabled(settings)) {
            let site = PumpSite {
                world,
                pos,
                settings,
                automatic: true,
            };
            for &id in &players {
                entities.with_entity(world, id, |entity| {
                    let Some(player) = entity.as_player() else {
                        return;
                    };
                    let loc = player.position();
                    if [loc.x, loc.y, loc.z]
                        .into_iter()
                        .zip([pos.x, pos.y, pos.z])
                        .all(|(p, block)| {
                            let block = f64::from(block);
                            p >= block - PLAYER_SEARCH_RANGE
                                && p < block + 1.0 + PLAYER_SEARCH_RANGE
                        })
                    {
                        let target = points_for_level(setting(settings, "level", DEFAULT_LEVEL, 0));
                        if let Some(points) = balance(&player) {
                            let direction = filters::string(settings, "direction", "input");
                            if points > target && matches!(direction, "input" | "keep")
                                || points < target && matches!(direction, "output" | "keep")
                            {
                                exchange(site, entity, points, target, MAX_AUTOMATIC_TRANSFER);
                            }
                        }
                        if mending_config.allows(settings) {
                            mend(site, entity, mending_config.max_points);
                        }
                    }
                });
            }
        }
    }
}

fn balance(player: &Player<'_>) -> Option<i32> {
    interaction::require_player_experience()
        .ok()?
        .balance(player)
}

#[derive(Clone, Copy)]
struct PumpSite<'a> {
    world: World<'a>,
    pos: Pos,
    settings: &'a Compound,
    automatic: bool,
}

struct BankMove {
    bank: crate::linked_storage::FluidView,
    cell: EntitySnapshot,
    after: Vec<u8>,
}

enum Charge {
    Local(tanks::PumpMove),
    Shared(Box<BankMove>),
}

impl PumpSite<'_> {
    fn plan(
        self,
        actor: Entity<'_>,
        request: u32,
        insert: bool,
        granularity: u32,
    ) -> Option<(Charge, u32)> {
        let cell = self.world.entity_snapshot(self.pos)?;
        if !crate::linked_storage::is_fluid_endpoint(&cell.nbt) {
            return tanks::plan_pump(self.world, self.pos, request, insert, granularity)
                .map(|(plan, n)| (Charge::Local(plan), n));
        }
        if !linked_available()
            || !actor.may_build()
            || moddedmc_api::mobs::require().ok()?.game_mode(actor)? != 0
            || (!self.automatic && !crate::within_storage_reach(&actor.as_player()?, self.pos))
        {
            return None;
        }
        let mut bank = crate::linked_storage::FluidView::load(self.world, self.pos, &cell.nbt)?;
        if self.automatic && !bank.is_primary() {
            return None;
        }
        let paid: Compound = fastnbt::from_bytes(bank.data()).ok()?;
        if !pump_settings(&paid).any(|installed| installed == self.settings) {
            return None;
        }
        let (next, n) = tanks::plan_bank_pump(bank.data(), request, insert, granularity)?;
        let after = bank.stage(next)?;
        Some((Charge::Shared(Box::new(BankMove { bank, cell, after })), n))
    }
}

impl Charge {
    fn points(self, site: PumpSite<'_>, actor: Entity<'_>, expected: i32, next: i32) -> Option<()> {
        let world = site.world;
        match self {
            Self::Local(plan) => {
                if interaction::require_player_experience_transaction()
                    .ok()?
                    .compare_with(&actor.as_player()?, expected, next - expected, || {
                        plan.commit(world)
                    })
                {
                    plan.refresh(world);
                }
            }
            Self::Shared(plan) => {
                let bank = plan.bank.edit(&plan.after);
                let archive = player_transactions::ArchiveEdit {
                    key: bank.key,
                    expected: bank.expected,
                    replacement: bank.replacement,
                    slots: &[],
                    selected: None,
                    selected_after: None,
                    cursor: None,
                    item: None,
                };
                let shell = player_transactions::CellEdit {
                    position: site.pos,
                    state: plan.cell.state,
                    incarnation: plan.cell.incarnation,
                    expected: Some(&plan.cell.nbt),
                    replacement_state: plan.cell.state,
                    replacement: Some(&plan.cell.nbt),
                };
                if linked_settlement()?.compare_points(
                    world,
                    actor,
                    archive,
                    Some(shell),
                    expected,
                    next,
                ) {
                    plan.bank.refresh(world);
                }
            }
        }
        Some(())
    }

    fn mend(self, site: PumpSite<'_>, actor: Entity<'_>, slot: SlotEdit<'_>) -> Option<()> {
        let world = site.world;
        match self {
            Self::Local(plan) => {
                if plan.commit_with_slot(world, actor, slot) {
                    plan.refresh(world);
                }
            }
            Self::Shared(plan) => {
                let shell = multi_entity_cas::Participant {
                    position: site.pos,
                    expected: &plan.cell,
                    replacement: &plan.cell.nbt,
                };
                if multi_entity_cas::require_player().ok()?.compare_player(
                    world,
                    actor,
                    &[slot],
                    &[shell],
                    Some(plan.bank.edit(&plan.after)),
                ) {
                    plan.bank.refresh(world);
                }
            }
        }
        Some(())
    }
}

fn exchange(site: PumpSite<'_>, actor: Entity<'_>, points: i32, target: i32, limit: u32) {
    let Some((plan, moved)) = site.plan(
        actor,
        points
            .abs_diff(target)
            .saturating_mul(MB_PER_POINT)
            .min(limit),
        points > target,
        MB_PER_POINT,
    ) else {
        return;
    };
    let delta = (moved / MB_PER_POINT) as i32 * if points > target { -1 } else { 1 };
    let _ = plan.points(site, actor, points, points.saturating_add(delta));
}

fn mend(site: PumpSite<'_>, player: Entity<'_>, max_points: u32) -> Option<()> {
    let mending = stacks::require_mending().ok()?;
    let hand = player.player_selected_slot()?;
    let candidates: Vec<_> = (36..=40)
        .chain([hand])
        .filter_map(|slot| {
            let original = player.player_inventory_stack(slot)?;
            let (damage, _) = mending.repair(&original, (max_points * 2) as i32)?;
            Some((slot, original, damage))
        })
        .collect();
    let index = player.world_random_int(candidates.len() as i32)? as usize;
    let (slot, original, damage) = candidates.get(index)?;
    let (plan, moved) = site.plan(player, damage * MB_PER_DURABILITY, false, MB_PER_DURABILITY)?;
    let (repaired, replacement) = mending.repair(original, (moved / MB_PER_DURABILITY) as i32)?;
    if repaired * MB_PER_DURABILITY == moved {
        plan.mend(
            site,
            player,
            SlotEdit {
                slot: *slot,
                expected: original,
                replacement: &replacement,
            },
        )?;
    }
    Some(())
}

fn points_for_level(level: i32) -> i32 {
    match level {
        0..=15 => level * (6 + level),
        16..=30 => (level - 15) * (69 + (level - 15) * 5) / 2 + 315,
        _ => (level - 30) * (215 + (level - 30) * 9) / 2 + 1395,
    }
}

fn level_for_points(points: i32) -> i32 {
    let (mut lower, mut upper) = (0, MAX_LEVEL);
    while lower < upper {
        let middle = (lower + upper + 1) / 2;
        if points_for_level(middle) <= points {
            lower = middle;
        } else {
            upper = middle - 1;
        }
    }
    lower
}

fn setting(settings: &Compound, field: &str, default: i32, min: i32) -> i32 {
    match settings.get(field) {
        Some(Value::Int(n)) => (*n).clamp(min, MAX_LEVEL),
        _ => default,
    }
}

fn enabled(settings: &Compound) -> bool {
    settings.get("enabled") != Some(&Value::Byte(0))
}

fn mending(settings: &Compound) -> bool {
    settings.get("mend_items") != Some(&Value::Byte(0))
}

pub(crate) fn controls(settings: &Compound) -> impl Iterator<Item = (usize, &'static str, String)> {
    let level = setting(settings, "level", DEFAULT_LEVEL, 0);
    let store = setting(settings, "store_levels", 1, 1);
    let take = setting(settings, "take_levels", 1, 1);
    [
        (
            STORE,
            "minecraft:honey_bottle",
            format!("Store {store} level(s)"),
        ),
        (STORE_ALL, "minecraft:barrel", "Store All Experience".into()),
        (
            TAKE,
            "minecraft:experience_bottle",
            format!("Take {take} level(s)"),
        ),
        (TAKE_ALL, "minecraft:emerald", "Take All Experience".into()),
        (
            TARGET_DOWN,
            "minecraft:arrow",
            format!("Decrease target level ({level})"),
        ),
        (
            TARGET_UP,
            "minecraft:arrow",
            format!("Increase target level ({level})"),
        ),
        (
            DIRECTION,
            "minecraft:hopper",
            format!(
                "Automation: {}",
                filters::string(settings, "direction", "input")
            ),
        ),
        (
            MEND,
            "minecraft:anvil",
            format!(
                "Mend equipment: {}",
                if mending(settings) { "On" } else { "Off" }
            ),
        ),
        (
            ENABLED,
            "minecraft:redstone",
            if enabled(settings) {
                "Enabled"
            } else {
                "Disabled"
            }
            .into(),
        ),
        (
            STORE_DOWN,
            "minecraft:arrow",
            "Decrease levels to store".into(),
        ),
        (
            STORE_UP,
            "minecraft:arrow",
            "Increase levels to store".into(),
        ),
        (
            TAKE_DOWN,
            "minecraft:arrow",
            "Decrease levels to take".into(),
        ),
        (TAKE_UP, "minecraft:arrow", "Increase levels to take".into()),
    ]
    .into_iter()
    .filter(|(slot, _, _)| *slot != MEND || config().on)
}

pub(crate) fn manual(
    world: World<'_>,
    pos: Pos,
    actor: Entity<'_>,
    settings: &Compound,
    slot: usize,
) -> Option<()> {
    let points = balance(&actor.as_player()?)?;
    let level = level_for_points(points);
    let target = match slot {
        STORE => level
            .saturating_sub(setting(settings, "store_levels", 1, 1))
            .max(0),
        STORE_ALL => 0,
        TAKE => (level + setting(settings, "take_levels", 1, 1)).min(MAX_LEVEL),
        TAKE_ALL => MAX_LEVEL,
        _ => return None,
    };
    let target = points_for_level(target);
    if matches!(slot, STORE | STORE_ALL) == (points > target) {
        exchange(
            PumpSite {
                world,
                pos,
                settings,
                automatic: false,
            },
            actor,
            points,
            target,
            u32::MAX,
        );
    }
    Some(())
}

pub(crate) fn change(settings: &mut Compound, slot: usize) -> Option<()> {
    let (field, change) = match slot {
        TARGET_DOWN | TARGET_UP => (
            "level",
            (setting(settings, "level", DEFAULT_LEVEL, 0) + if slot == TARGET_UP { 1 } else { -1 })
                .clamp(0, MAX_LEVEL),
        ),
        STORE_DOWN | STORE_UP => (
            "store_levels",
            (setting(settings, "store_levels", 1, 1) + if slot == STORE_UP { 1 } else { -1 })
                .clamp(1, MAX_LEVEL),
        ),
        TAKE_DOWN | TAKE_UP => (
            "take_levels",
            (setting(settings, "take_levels", 1, 1) + if slot == TAKE_UP { 1 } else { -1 })
                .clamp(1, MAX_LEVEL),
        ),
        DIRECTION => {
            let direction = match filters::string(settings, "direction", "input") {
                "input" => "output",
                "output" => "keep",
                "keep" => "off",
                _ => "input",
            };
            settings.insert("direction".into(), Value::String(direction.into()));
            return Some(());
        }
        MEND | ENABLED => {
            if slot == MEND && !config().on {
                return None;
            }
            let (key, on) = if slot == MEND {
                ("mend_items", mending(settings))
            } else {
                ("enabled", enabled(settings))
            };
            settings.insert(key.into(), Value::Byte(i8::from(!on)));
            return Some(());
        }
        _ => return None,
    };
    settings.insert(field.into(), Value::Int(change));
    Some(())
}
