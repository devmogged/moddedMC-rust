//! Automatic alchemy from configured item templates.
use super::*;
use filters::Native;
use moddedmc_api::stacks::PotionEffect;
use player_upgrades::{Condition, LivingState, PotionMatch};
use sophisticated_consumable_data::{ConsumeEffect, first_effect};

const ID: &str = "sophisticatedbackpacks:alchemy_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_alchemy_upgrade";
const CONDITION: u64 = 700;
const LOWER_HEALTH: u64 = 720;
const RAISE_HEALTH: u64 = 740;
const MATCH_ALL: u64 = 184;
const MATCH_DURATION: u64 = 185;
const MATCH_AMPLIFIER: u64 = 186;
const TARGET: u64 = 187;
const MAX_FILTER_SLOTS: usize = 20;
pub(super) const PAGE_SLOTS: usize = 8;
pub(super) const EXTRA_PAGE: u8 = 127;
pub(super) const PREVIOUS: u64 = 760;
pub(super) const NEXT: u64 = 761;
const CHECK_INTERVAL: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Rule {
    condition: Condition,
    health_percent: u8,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            condition: Condition::Never,
            health_percent: 75,
        }
    }
}

impl Rule {
    fn for_potion(effects: &[PotionEffect]) -> Self {
        Self {
            condition: effects
                .first()
                .map_or(Condition::Never, |effect| Condition::for_effect(&effect.id)),
            ..Self::default()
        }
    }

    fn matches(self, state: LivingState) -> bool {
        let value = if self.condition == Condition::Hurt {
            f32::from(self.health_percent) / 100.0
        } else {
            self.condition.default_value()
        };
        self.condition.matches(state, value)
    }

    fn cycle(&mut self) {
        self.condition = match self.condition {
            Condition::Never => Condition::Always,
            Condition::Always => Condition::UnderWater,
            Condition::UnderWater => Condition::OnFire,
            Condition::OnFire => Condition::Falling,
            Condition::Falling => Condition::Mining,
            Condition::Mining => Condition::Sprinting,
            Condition::Sprinting => Condition::Hurt,
            Condition::Hurt => Condition::NegativeEffect,
            Condition::NegativeEffect => Condition::Never,
        };
        self.health_percent = Self::default().health_percent;
    }

    fn label(self) -> String {
        match self.condition {
            Condition::Never => "Never",
            Condition::Always => "Always",
            Condition::UnderWater => "Underwater",
            Condition::OnFire => "On fire",
            Condition::Falling => "Falling more than 2 blocks",
            Condition::Mining => "Mining",
            Condition::Sprinting => "Sprinting",
            Condition::Hurt => return format!("Health below {}%", self.health_percent),
            Condition::NegativeEffect => "Has a harmful effect",
        }
        .into()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Target {
    Players,
    Mobs,
    #[default]
    Both,
}

impl Target {
    fn accepts(self, player: bool) -> bool {
        match self {
            Self::Players => player,
            Self::Mobs => !player,
            Self::Both => true,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Players => "Placed target: Players",
            Self::Mobs => "Placed target: Mobs",
            Self::Both => "Placed target: Players and mobs",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Settings {
    rules: Vec<Rule>,
    matching: PotionMatch,
    target: Target,
}

impl Settings {
    pub fn is_default(&self) -> bool {
        self.rules.iter().all(|rule| *rule == Rule::default())
            && self.matching == PotionMatch::default()
            && self.target == Target::default()
    }

    pub fn valid(&self) -> bool {
        self.rules.len() <= MAX_FILTER_SLOTS
            && self.rules.iter().all(|rule| rule.health_percent <= 100)
    }

    pub fn resize(&mut self, slots: usize) {
        self.rules.resize(slots, Rule::default());
    }

    pub fn reset_advanced(&mut self) {
        self.matching = PotionMatch::default();
        self.target = Target::default();
    }
}

pub(super) fn page_start(page: u8) -> usize {
    if (EXTRA_PAGE..EXTRA_PAGE + MAX_UPGRADES * 2).contains(&page) {
        (usize::from(page - EXTRA_PAGE) / usize::from(MAX_UPGRADES) + 1) * PAGE_SLOTS
    } else {
        0
    }
}

pub(super) fn extra_filter_slot(page: u8) -> Option<usize> {
    (EXTRA_PAGE..EXTRA_PAGE + MAX_UPGRADES * 2)
        .contains(&page)
        .then(|| usize::from(page - EXTRA_PAGE) % usize::from(MAX_UPGRADES))
}

pub(super) fn filter_page(slot: usize, start: usize) -> u8 {
    if start == 0 {
        FILTER_PAGE + slot as u8
    } else {
        EXTRA_PAGE + ((start / PAGE_SLOTS - 1) * usize::from(MAX_UPGRADES) + slot) as u8
    }
}

/// Page turns keep the same physical upgrade slot; the open path additionally
/// checks the actual installed wrapper and its configured filter count.
pub(super) fn turn_page(page: u8, slot: usize, tag: u64) -> Option<u8> {
    let start = page_start(page);
    let next = match tag {
        PREVIOUS => start.checked_sub(PAGE_SLOTS)?,
        NEXT => start
            .checked_add(PAGE_SLOTS)
            .filter(|v| *v < MAX_FILTER_SLOTS)?,
        _ => return None,
    };
    Some(filter_page(slot, next))
}

pub(super) fn worn_rule_control(page: u8, tag: u64) -> bool {
    if matches!(tag, MATCH_ALL | MATCH_DURATION | MATCH_AMPLIFIER) {
        return true;
    }
    let start = page_start(page) as u64;
    [CONDITION, LOWER_HEALTH, RAISE_HEALTH]
        .into_iter()
        .any(|base| {
            let end = (start + PAGE_SLOTS as u64).min(MAX_FILTER_SLOTS as u64);
            (base + start..base + end).contains(&tag)
        })
}

/// A ghost edit refreshes without closing the screen or returning its cursor.
/// Keep the binding for each possible rule position stable through that edit.
/// Only present controls receive icons; edit() rejects empty rules or a health
/// adjustment on anything but Hurt.
pub(super) fn rule_bindings(count: usize, start: usize) -> impl Iterator<Item = (u8, u64)> {
    (start..count.min(start + PAGE_SLOTS)).flat_map(move |index| {
        let local = (index - start) as u8;
        [
            (9 + local, CONDITION + index as u64),
            (18 + local, LOWER_HEALTH + index as u64),
            (27 + local, RAISE_HEALTH + index as u64),
        ]
    })
}

pub(super) fn set_template(
    filter: &mut filters::Filter,
    slot: usize,
    raw: &[u8],
    allow_vesper: bool,
    inspect: impl FnOnce(&[u8]) -> Option<Vec<PotionEffect>>,
) -> bool {
    let Some(previous) = filter.templates.get(slot) else {
        return false;
    };
    let rule = if raw.is_empty() {
        Rule::default()
    } else {
        let Some(kind) = Kind::of(raw) else {
            return false;
        };
        if kind == Kind::Vesper && !allow_vesper {
            return false;
        }
        if previous.is_none() {
            let condition = match kind {
                Kind::Potion | Kind::Splash => {
                    let Some(effects) = filters::ghost(raw).and_then(|one| inspect(&one)) else {
                        return false;
                    };
                    Rule::for_potion(&effects).condition
                }
                Kind::Ominous => Condition::Always,
                Kind::Milk => Condition::NegativeEffect,
                Kind::Effects | Kind::Vesper => {
                    let Some(effects) = HOST.get().and_then(|host| consumable_filter(host, raw))
                    else {
                        return false;
                    };
                    if item_id(raw).as_deref() == Some("minecraft:golden_apple") {
                        Condition::Always
                    } else {
                        effects.condition()
                    }
                }
            };
            Rule {
                condition,
                ..Rule::default()
            }
        } else {
            filter.alchemy.rules[slot]
        }
    };
    if !filter.set_template(slot, (!raw.is_empty()).then_some(raw)) {
        return false;
    }
    filter.alchemy.rules[slot] = rule;
    true
}

pub(super) fn controls(
    filter: &filters::Filter,
    placed: bool,
    advanced: bool,
    start: usize,
) -> Vec<(u8, u64, &'static str, String)> {
    let settings = &filter.alchemy;
    let matching = settings.matching;
    let mut controls = vec![
        (
            46,
            MATCH_ALL,
            "minecraft:comparator",
            if matching.all {
                "Require every filter effect; drink if any is missing"
            } else {
                "Match first filter effect; drink if all are missing"
            }
            .into(),
        ),
        (
            47,
            MATCH_DURATION,
            "minecraft:clock",
            if matching.duration {
                "Match effect duration"
            } else {
                "Ignore effect duration"
            }
            .into(),
        ),
        (
            48,
            MATCH_AMPLIFIER,
            "minecraft:blaze_powder",
            if matching.amplifier {
                "Match effect amplifier"
            } else {
                "Ignore effect amplifier"
            }
            .into(),
        ),
        (
            50,
            FILTER_ENABLED,
            if filter.enabled {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            if filter.enabled {
                "Alchemy enabled"
            } else {
                "Alchemy disabled"
            }
            .into(),
        ),
    ];
    if !advanced {
        controls.retain(|(_, tag, _, _)| *tag == FILTER_ENABLED);
    }
    if placed && advanced {
        controls.push((
            49,
            TARGET,
            "minecraft:player_head",
            settings.target.label().into(),
        ));
    }
    for (i, rule) in settings
        .rules
        .iter()
        .enumerate()
        .skip(start)
        .take(PAGE_SLOTS)
    {
        if filter.templates[i].is_none() {
            continue;
        }
        let slot = (i - start) as u8;
        let tag = i as u64;
        controls.push((
            9 + slot,
            CONDITION + tag,
            "minecraft:redstone_torch",
            rule.label(),
        ));
        if rule.condition == Condition::Hurt {
            controls.push((
                18 + slot,
                LOWER_HEALTH + tag,
                "minecraft:red_dye",
                "Lower health threshold by 5%".into(),
            ));
            controls.push((
                27 + slot,
                RAISE_HEALTH + tag,
                "minecraft:lime_dye",
                "Raise health threshold by 5%".into(),
            ));
        }
    }
    if start > 0 {
        controls.push((
            52,
            PREVIOUS,
            "minecraft:arrow",
            "Previous potion filters".into(),
        ));
    }
    if start + PAGE_SLOTS < filter.templates.len() {
        controls.push((53, NEXT, "minecraft:arrow", "Next potion filters".into()));
    }
    controls
}

pub(super) fn edit(filter: &mut filters::Filter, tag: u64, placed: bool, advanced: bool) -> bool {
    let settings = &mut filter.alchemy;
    match tag {
        FILTER_ENABLED => filter.enabled = !filter.enabled,
        MATCH_ALL if advanced => settings.matching.all = !settings.matching.all,
        MATCH_DURATION if advanced => settings.matching.duration = !settings.matching.duration,
        MATCH_AMPLIFIER if advanced => settings.matching.amplifier = !settings.matching.amplifier,
        TARGET if placed && advanced => {
            settings.target = match settings.target {
                Target::Players => Target::Both,
                Target::Both => Target::Mobs,
                Target::Mobs => Target::Players,
            }
        }
        tag if (CONDITION..RAISE_HEALTH + MAX_FILTER_SLOTS as u64).contains(&tag) => {
            let slot = (tag - CONDITION) as usize % MAX_FILTER_SLOTS;
            if !filter.templates.get(slot).is_some_and(Option::is_some) {
                return false;
            }
            let rule = &mut settings.rules[slot];
            if tag < LOWER_HEALTH {
                rule.cycle();
            } else if rule.condition != Condition::Hurt {
                return false;
            } else if tag < RAISE_HEALTH {
                rule.health_percent = rule.health_percent.saturating_sub(5);
            } else {
                rule.health_percent = (rule.health_percent + 5).min(100);
            }
        }
        _ => return false,
    }
    true
}

#[derive(Clone, Copy)]
enum Carrier {
    Held { owner: Owner, selected_root: bool },
    Placed(placed_transfer::Session),
}

struct Drink {
    carrier: Carrier,
    root: u64,
    tier: u8,
    source: u64,
    target: i32,
    uuid: [u8; 16],
    slot: usize,
    original: Vec<u8>,
    upgrade: Vec<u8>,
    ticks: u32,
    link: Option<linked::View>,
}

enum Schedule {
    Drinking { due: u64, drink: Drink },
    Cooldown(u64),
}
type ScheduleKey = (usize, u64, usize);
static SCHEDULE: TrackedMap<ScheduleKey, Schedule> = TrackedMap::new();

fn installed(bag: &Bag) -> impl Iterator<Item = (usize, &[u8])> {
    let finite = bag.infinity() == 0;
    bag.upgrades
        .iter()
        .enumerate()
        .filter_map(move |(slot, raw)| {
            let raw = raw.as_deref()?;
            let enabled = match single_item_id(raw).as_deref() {
                Some(ID | ADVANCED) => {
                    filters::Filter::read(raw).is_some_and(|filter| filter.enabled)
                }
                _ => false,
            };
            (finite && enabled).then_some((slot, raw))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Potion,
    Splash,
    Ominous,
    Milk,
    Effects,
    Vesper,
}

impl Kind {
    fn of(raw: &[u8]) -> Option<Self> {
        let id = item_id(raw)?;
        if id == feeding::VESPER_STEW {
            return feeding::plain_vesper(HOST.get()?, raw).then_some(Self::Vesper);
        }
        if !processing::consumable_dose(raw) {
            return None;
        }
        match id.as_str() {
            "minecraft:potion" => Some(Self::Potion),
            "minecraft:ominous_bottle" => Some(Self::Ominous),
            "minecraft:milk_bucket" => Some(Self::Milk),
            "minecraft:splash_potion" => Some(Self::Splash),
            "minecraft:lingering_potion" => None,
            _ => Some(Self::Effects),
        }
    }
}

struct ConsumableFilter(ConsumeEffect);

impl ConsumableFilter {
    fn condition(&self) -> Condition {
        match &self.0 {
            ConsumeEffect::Apply(effects) => Rule::for_potion(effects).condition,
            ConsumeEffect::Remove(_) | ConsumeEffect::RemoveTag(_) | ConsumeEffect::Clear => {
                Condition::NegativeEffect
            }
            ConsumeEffect::WorldAction => Condition::Never,
        }
    }

    fn applies(&self, host: &Host, entity: Entity<'_>, matching: PotionMatch) -> Option<bool> {
        match &self.0 {
            ConsumeEffect::Apply(effects) => {
                Some(matching.should_apply(effects, &active_effects(host, entity, effects)?))
            }
            ConsumeEffect::Clear | ConsumeEffect::WorldAction => Some(true),
            ConsumeEffect::Remove(_) | ConsumeEffect::RemoveTag(_) => {
                sophisticated_consumable_data::removal_applies(&self.0, entity, matching.all)
            }
        }
    }
}

fn consumable_filter(host: &Host, stack: &[u8]) -> Option<ConsumableFilter> {
    let raw = host.stacks.component(stack, "minecraft:consumable")?;
    first_effect(&raw, true).map(ConsumableFilter)
}

/// Exact finite direct root only. A registered sample must not extend
/// the existing placed, guest, linked, nested or equipment routes.
pub(super) fn ordinary_vesper_root(store: &Store, root: (u64, u8)) -> bool {
    store.canonical(root.0) == root.0
        && store.group_view(root.0, root.1).is_none()
        && store.root_lockout(root.0, root.1).is_none()
        && store.bags.get(&root.0).is_some_and(|bag| {
            bag.valid()
                && bag.tier == root.1
                && bag.infinity() == 0
                && !bag.has_inception()
                && !bag.has_children()
        })
}

fn selected_vesper_root(
    snapshot: &player_transactions::InventorySnapshot,
    root: (u64, u8),
) -> bool {
    snapshot
        .slots
        .get(usize::from(snapshot.selected))
        .and_then(|raw| single_bag(raw))
        == Some(root)
}

fn living_state(host: &Host, entity: Entity<'_>) -> Option<LivingState> {
    let (health, max_health) = host.mobs.health(entity)?;
    if !health.is_finite()
        || health <= 0.0
        || !max_health.is_finite()
        || max_health <= 0.0
        || entity.as_player().is_some() && host.mobs.game_mode(entity)? == 3
    {
        return None;
    }
    let activity = sophisticated_consumable_data::living_activity(entity);
    Some(LivingState {
        health,
        max_health,
        underwater: entity.water_contact().is_some_and(|(_, eyes, _)| eyes),
        fall_distance: host.effects.fall_distance(entity).unwrap_or_default(),
        on_fire: activity.burning,
        mining: activity.mining,
        sprinting: activity.sprinting,
        ..Default::default()
    })
}

fn active_effects(
    host: &Host,
    entity: Entity<'_>,
    offered: &[PotionEffect],
) -> Option<Vec<PotionEffect>> {
    let mut active = Vec::new();
    for effect in offered {
        if host.effects.has_effect(entity, &effect.id)? {
            let instance = host.effects.effect_instance(entity, &effect.id)?;
            active.push(PotionEffect {
                id: effect.id.clone(),
                duration: instance.duration,
                amplifier: instance.amplifier,
            });
        }
    }
    Some(active)
}

fn exchange(
    bag: &Bag,
    slot: usize,
    remainder: &[u8],
    limit: u32,
    native: &impl filters::Native,
) -> Option<Bag> {
    if remainder.is_empty() {
        return transfers::deposit_debit(bag, slot, 1);
    }
    if !processing::safe_stack(remainder) {
        return None;
    }
    transfers::tool_swap_plan(bag, slot, remainder, limit, native).map(|(trial, _)| trial)
}

fn candidate<'a>(
    store: &'a Store,
    sources: &[u64],
    kind: Kind,
    mut test: impl FnMut(&Bag, usize, &[u8]) -> Option<u32>,
) -> Option<(u64, usize, &'a [u8], u32)> {
    sources.iter().find_map(|&source| {
        let bag = store.bags.get(&source).filter(|bag| bag.infinity() == 0)?;
        bag.items.iter().enumerate().find_map(|(slot, raw)| {
            let raw = raw.as_deref()?;
            if Kind::of(raw) != Some(kind) {
                return None;
            }
            let one = filters::ghost(raw)?;
            Some((source, slot, raw, test(bag, slot, &one)?))
        })
    })
}

fn matches_potion(
    matching: PotionMatch,
    native: &impl Native,
    candidate: &[u8],
    candidate_effects: &[PotionEffect],
    template: &[u8],
    template_effects: &[PotionEffect],
) -> bool {
    let exact = matching.all && matching.duration && matching.amplifier;
    matching.matches(
        candidate_effects,
        template_effects,
        exact && native.components(template, candidate, true, true) == Some(true),
    )
}

fn ready(key: ScheduleKey, now: u64) -> bool {
    SCHEDULE.lock().is_ok_and(|mut entries| {
        if matches!(entries.get(&key), Some(Schedule::Cooldown(due)) if *due <= now) {
            entries.remove(&key);
        }
        !entries.contains_key(&key)
    })
}

fn schedule(key: ScheduleKey, now: u64, drink: Option<Drink>) {
    if let Ok(mut entries) = SCHEDULE.lock() {
        entries.insert(
            key,
            match drink {
                Some(drink) => Schedule::Drinking {
                    due: now.saturating_add(u64::from(drink.ticks)),
                    drink,
                },
                None => Schedule::Cooldown(now.saturating_add(CHECK_INTERVAL)),
            },
        );
    }
}

fn select_route(
    host: &Host,
    entity: Entity<'_>,
    store: &Store,
    root: (u64, u8),
    sources: &[u64],
    carrier: Carrier,
    upgrade: &[u8],
) -> Option<Drink> {
    let mut state = living_state(host, entity)?;
    let player = entity.as_player().is_some();
    let inspect = moddedmc_api::stacks::require_inspection().ok()?;
    let consumable = interaction::require_durable_consumable().ok()?;
    let filter = filters::Filter::read(upgrade)?;
    let settings = &filter.alchemy;
    if !filter.enabled || matches!(carrier, Carrier::Placed(_)) && !settings.target.accepts(player)
    {
        return None;
    }
    if settings
        .rules
        .iter()
        .any(|rule| rule.condition == Condition::NegativeEffect)
    {
        state.negative_effect = host
            .effects
            .active_effects(entity)
            .is_some_and(|effects| effects.iter().any(|(category, _)| *category == 1));
    }
    let creative = host.mobs.game_mode(entity) == Some(1);
    let vesper_allowed = || {
        matches!(
            carrier,
            Carrier::Held {
                selected_root: true,
                ..
            }
        ) && player
            && host.mobs.game_mode(entity) == Some(0)
            && single_item_id(upgrade).as_deref() == Some(ID)
            && sources == [root.0]
            && ordinary_vesper_root(store, root)
    };
    let (source, slot, raw, ticks) =
        filter
            .templates
            .iter()
            .zip(&settings.rules)
            .find_map(|(template, rule)| {
                let template = template.as_deref()?;
                let kind = Kind::of(template)?;
                let cures = kind == Kind::Effects
                    && item_id(template).as_deref() == Some("minecraft:golden_apple")
                    && entity.type_id() == "minecraft:zombie_villager";
                if !rule.matches(state)
                    || matches!(kind, Kind::Milk | Kind::Effects | Kind::Vesper)
                        && !player
                        && !cures
                    || kind == Kind::Vesper && !vesper_allowed()
                {
                    return None;
                }
                let wanted = match kind {
                    Kind::Potion | Kind::Splash => {
                        let wanted = inspect.potion_effects(template)?;
                        let active = active_effects(host, entity, &wanted)?;
                        if !settings.matching.should_apply(&wanted, &active) {
                            return None;
                        }
                        wanted
                    }
                    Kind::Ominous => host
                        .effects
                        .active_effects(entity)?
                        .iter()
                        .all(|(_, effect)| effect != "minecraft:bad_omen")
                        .then(Vec::new)?,
                    Kind::Milk => Vec::new(),
                    Kind::Effects if cures => host
                        .effects
                        .active_effects(entity)?
                        .iter()
                        .any(|(_, id)| id == "minecraft:weakness")
                        .then(Vec::new)?,
                    Kind::Effects | Kind::Vesper => consumable_filter(host, template)?
                        .applies(host, entity, settings.matching)?
                        .then(Vec::new)?,
                };
                candidate(store, sources, kind, |bag, slot, candidate| {
                    let matched = match kind {
                        Kind::Potion | Kind::Splash => matches_potion(
                            settings.matching,
                            &host.stacks,
                            candidate,
                            &inspect.potion_effects(candidate)?,
                            template,
                            &wanted,
                        ),
                        Kind::Ominous => true,
                        Kind::Milk | Kind::Effects | Kind::Vesper => {
                            host.stacks.components(template, candidate, true, true) == Some(true)
                        }
                    };
                    if !matched {
                        return None;
                    }
                    let use_item = consumable.describe(candidate)?;
                    if !creative {
                        admit_exchange(bag, slot, &use_item.remainder, host)?;
                    }
                    Some(use_item.ticks)
                })
            })?;
    Some(Drink {
        carrier,
        root: root.0,
        tier: root.1,
        source,
        target: entity.id(),
        uuid: host.mobs.uuid(entity)?,
        slot,
        original: raw.to_vec(),
        upgrade: upgrade.to_vec(),
        ticks,
        link: store.group_view(root.0, root.1),
    })
}

fn admit_exchange(bag: &Bag, slot: usize, remainder: &[u8], host: &Host) -> Option<Bag> {
    let limit = if remainder.is_empty() {
        0
    } else {
        host.stacks.info(remainder)?.max_count
    };
    exchange(bag, slot, remainder, limit, &host.stacks)
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Some(owner) = Owner::capture(entity) else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(store) = read_shared(world) else {
        return;
    };
    if store.root_lockout(id, tier).is_some() || store.canonical(id) != id {
        return;
    }
    let Some(snapshot) = host.transfers.snapshot(entity) else {
        return;
    };
    if !worn::unique(world, entity, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return;
    }
    let members = inception::held_passive_members(&store, id, &snapshot, |child| {
        no_foreign_carrier(world, None, child)
    });
    for upgrade_bag in inception::upgrade_bags(&members) {
        let Some(bag) = store.bags.get(&upgrade_bag) else {
            continue;
        };
        for (slot, upgrade) in installed(bag) {
            let key = (world.id(), upgrade_bag, slot);
            if !ready(key, now) {
                continue;
            }
            let sources = inception::ordered(
                &store,
                upgrade_bag,
                &members,
                inception::inventories_enabled(),
            );
            schedule(
                key,
                now,
                select_route(
                    host,
                    entity,
                    &store,
                    (id, tier),
                    &sources,
                    Carrier::Held {
                        owner,
                        selected_root: selected_vesper_root(&snapshot, (id, tier)),
                    },
                    upgrade,
                ),
            );
        }
    }
}

fn bounds(position: [i32; 3]) -> ([f64; 3], [f64; 3]) {
    (
        position.map(|p| f64::from(p) - 3.0),
        position.map(|p| f64::from(p) + 4.0),
    )
}

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(store) = read_shared(world) else {
        return;
    };
    for (&id, placement) in &store.placed {
        if placement.dimension != dimension || store.canonical(id) != id {
            continue;
        }
        let Some((_, tier)) = single_bag(&placement.stack) else {
            continue;
        };
        let Some(observed) =
            placed_transfer::live_carrier_snapshot(world, &store, id, tier, placement.position)
        else {
            continue;
        };
        let cell = placed_transfer::Session {
            position: placement.position,
            state: observed.state,
            incarnation: observed.incarnation,
        };
        let members = inception::placed_passive_members(&store, id, tier, |child| {
            no_foreign_carrier(world, None, child)
        });
        let (min, max) = bounds(placement.position);
        for upgrade_bag in inception::upgrade_bags(&members) {
            let Some(bag) = store.bags.get(&upgrade_bag) else {
                continue;
            };
            for (slot, upgrade) in installed(bag) {
                let key = (world.id(), upgrade_bag, slot);
                if !ready(key, now) {
                    continue;
                }
                let sources = inception::ordered(
                    &store,
                    upgrade_bag,
                    &members,
                    inception::inventories_enabled(),
                );
                let drink = host
                    .entities
                    .entities_matching(
                        world,
                        min,
                        max,
                        0,
                        moddedmc_api::entities::ENTITY_HANGING
                            | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                    )
                    .into_iter()
                    .find_map(|target| {
                        host.entities
                            .with_entity(world, target, |entity| {
                                select_route(
                                    host,
                                    entity,
                                    &store,
                                    (id, tier),
                                    &sources,
                                    Carrier::Placed(cell),
                                    upgrade,
                                )
                            })
                            .flatten()
                    });
                schedule(key, now, drink);
            }
        }
    }
}

fn finish(world: World<'_>, host: &Host, id: u64, upgrade_slot: usize, drink: Drink) {
    let Ok(finish) = interaction::require_durable_consumable() else {
        return;
    };
    host.entities.with_entity(world, drink.target, |entity| {
        if host.mobs.uuid(entity) != Some(drink.uuid) || living_state(host, entity).is_none() {
            return;
        }
        if let Carrier::Held { owner, .. } = drink.carrier
            && (!owner.matches(entity)
                || !has_unique_loaded_carrier(world, entity, drink.root, drink.tier)
                || !nerfs::active_carrier(world, entity, drink.root, drink.tier))
        {
            return;
        }
        let Ok(lock) = STORE_LOCK.try_lock() else {
            return;
        };
        let Some(&key) = KEY.get() else { return };
        let Some(Some(before)) = host.transfers.read(world, key) else {
            return;
        };
        let Some(mut store) = Store::decode(&before) else {
            return;
        };
        if store.canonical(drink.root) != drink.root
            || store.group_view(drink.root, drink.tier) != drink.link
        {
            return;
        }
        let vesper = item_id(&drink.original).as_deref() == Some(feeding::VESPER_STEW);
        if vesper
            && (!matches!(
                drink.carrier,
                Carrier::Held {
                    selected_root: true,
                    ..
                }
            ) || entity.as_player().is_none()
                || host.mobs.game_mode(entity) != Some(0)
                || id != drink.root
                || drink.source != drink.root
                || drink.link.is_some()
                || single_item_id(&drink.upgrade).as_deref() != Some(ID)
                || !ordinary_vesper_root(&store, (drink.root, drink.tier)))
        {
            return;
        }
        let mut placed_snapshot = None;
        let members = match drink.carrier {
            Carrier::Held { .. } => {
                if store.root_lockout(drink.root, drink.tier).is_some() {
                    return;
                }
                let Some(snapshot) = host.transfers.snapshot(entity) else {
                    return;
                };
                if !worn::unique(world, entity, &snapshot.slots, drink.root, drink.tier)
                    || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == drink.root)
                    || vesper && !selected_vesper_root(&snapshot, (drink.root, drink.tier))
                {
                    return;
                }
                inception::held_passive_members(&store, drink.root, &snapshot, |child| {
                    no_foreign_carrier(world, None, child)
                })
            }
            Carrier::Placed(cell) => {
                if !no_foreign_carrier(world, None, drink.root) {
                    return;
                }
                let Some(observed) = placed_transfer::live_carrier_snapshot(
                    world,
                    &store,
                    drink.root,
                    drink.tier,
                    cell.position,
                ) else {
                    return;
                };
                if observed.state != cell.state || observed.incarnation != cell.incarnation {
                    return;
                }
                placed_snapshot = Some((cell.pos(), observed));
                inception::placed_passive_members(&store, drink.root, drink.tier, |child| {
                    no_foreign_carrier(world, None, child)
                })
            }
        };
        if !inception::upgrade_bags(&members).any(|upgrade| upgrade == id)
            || !store.bags.get(&id).is_some_and(|bag| {
                bag.infinity() == 0
                    && bag.upgrades.get(upgrade_slot).and_then(Option::as_deref)
                        == Some(drink.upgrade.as_slice())
            })
            || !inception::ordered(&store, id, &members, inception::inventories_enabled())
                .contains(&drink.source)
        {
            return;
        }
        let Some(bag) = store
            .bags
            .get(&drink.source)
            .filter(|bag| bag.infinity() == 0)
        else {
            return;
        };
        if Kind::of(&drink.original).is_none()
            || !same_stack(
                &bag.items.get(drink.slot).cloned().unwrap_or_default(),
                &Some(drink.original.clone()),
            )
        {
            return;
        }
        let creative = host.mobs.game_mode(entity) == Some(1);
        let Some(consumed) = filters::ghost(&drink.original) else {
            return;
        };
        let Some(use_item) = finish.describe(&consumed) else {
            return;
        };
        let after = if creative {
            before.clone()
        } else {
            let Some(trial) = admit_exchange(bag, drink.slot, &use_item.remainder, host) else {
                return;
            };
            store.bags.insert(drink.source, trial);
            let Some(after) = store.encode() else { return };
            after
        };
        // Menu writes can hold the native player lock while taking STORE_LOCK.
        // The exact archive is still compared at finish; a paid placed use
        // also fences the same physical backpack that started the drink.
        drop(lock);
        let edit = moddedmc_api::block_output::ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &after,
        };
        let committed = if let Some((position, snapshot)) = placed_snapshot
            && !creative
        {
            let Ok(native) = interaction::require_placed_consumable_archive_cells() else {
                return;
            };
            let cells = [moddedmc_api::multi_entity_cas::Participant {
                position,
                expected: &snapshot,
                replacement: &snapshot.nbt,
            }];
            native.finish(world, entity, &consumed, &cells, edit, false)
        } else {
            finish.finish(world, entity, &consumed, creative, edit)
        };
        if committed && !creative {
            queue_cargo_refresh(world, &store, drink.source);
        }
    });
}

// Completion runs every tick, independent of the five-tick candidate scan.
pub(super) fn finish_due(world: World<'_>, now: u64) {
    if !SCHEDULE.has_entries() {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let due = {
        let Ok(mut entries) = SCHEDULE.lock() else {
            return;
        };
        let mut keys: Vec<_> = entries
            .iter()
            .filter_map(|(&key, state)| {
                (key.0 == world.id()
                    && matches!(state, Schedule::Drinking { due, .. } if *due <= now))
                .then_some(key)
            })
            .collect();
        keys.sort_unstable();
        entries.retain(|(w, _, _), state| {
            *w != world.id() || !matches!(state, Schedule::Cooldown(due) if *due <= now)
        });
        keys.into_iter()
            .filter_map(|key| {
                let Schedule::Drinking { drink, .. } =
                    entries.insert(key, Schedule::Cooldown(now.saturating_add(CHECK_INTERVAL)))?
                else {
                    return None;
                };
                Some((key, drink))
            })
            .collect::<Vec<_>>()
    };
    for ((_, id, slot), drink) in due {
        finish(world, host, id, slot, drink);
    }
}
