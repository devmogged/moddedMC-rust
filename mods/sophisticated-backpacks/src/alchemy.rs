//! Automatic alchemy from configured item templates.
use super::*;
use filters::Native;
use moddedmc_api::stacks::PotionEffect;
use player_upgrades::{Condition, LivingState, PotionMatch};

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

pub(super) fn set_template(
    filter: &mut filters::Filter,
    slot: usize,
    raw: &[u8],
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
                Kind::Effects => {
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
    Held(Owner),
    Placed([i32; 3]),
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
type Schedules = HashMap<ScheduleKey, Schedule>;
static SCHEDULE: LazyLock<Mutex<Schedules>> = LazyLock::new(|| Mutex::new(HashMap::new()));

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
}

impl Kind {
    fn of(raw: &[u8]) -> Option<Self> {
        if !processing::safe_stack(raw) {
            return None;
        }
        match item_id(raw)?.as_str() {
            "minecraft:potion" => Some(Self::Potion),
            "minecraft:ominous_bottle" => Some(Self::Ominous),
            "minecraft:milk_bucket" => Some(Self::Milk),
            "minecraft:splash_potion" => Some(Self::Splash),
            "minecraft:lingering_potion" => None,
            _ => Some(Self::Effects),
        }
    }
}

enum ConsumableFilter {
    Apply(Vec<PotionEffect>),
    Remove(Vec<String>),
    RemoveTag(String),
    Clear,
    WorldAction,
}

impl ConsumableFilter {
    fn condition(&self) -> Condition {
        match self {
            Self::Apply(effects) => Rule::for_potion(effects).condition,
            Self::Remove(_) | Self::RemoveTag(_) | Self::Clear => Condition::NegativeEffect,
            Self::WorldAction => Condition::Never,
        }
    }

    fn applies(&self, host: &Host, entity: Entity<'_>, matching: PotionMatch) -> Option<bool> {
        match self {
            Self::Apply(effects) => {
                Some(matching.should_apply(effects, &active_effects(host, entity, effects)?))
            }
            Self::Clear | Self::WorldAction => Some(true),
            Self::RemoveTag(tag) => Some(host.effects.active_effects(entity)?.iter().any(
                |(_, effect)| host.effects.status_effect_in_tag(entity, effect, tag) == Some(true),
            )),
            Self::Remove(ids) => {
                let active = host.effects.active_effects(entity)?;
                let present = |id: &String| active.iter().any(|(_, effect)| effect == id);
                Some(if matching.all {
                    ids.iter().all(present)
                } else {
                    ids.iter().any(present)
                })
            }
        }
    }
}

fn consumable_filter(host: &Host, stack: &[u8]) -> Option<ConsumableFilter> {
    let raw = host.stacks.component(stack, "minecraft:consumable")?;
    let nbt: HashMap<String, Value> = fastnbt::from_bytes(&raw).ok()?;
    let Value::Compound(value) = nbt.get("value")? else {
        return None;
    };
    let Value::List(effects) = value.get("on_consume_effects")? else {
        return None;
    };
    for effect in effects {
        let Value::Compound(effect) = effect else {
            continue;
        };
        let Some(Value::String(kind)) = effect.get("type") else {
            continue;
        };
        match kind.trim_start_matches("minecraft:") {
            "clear_all_effects" => return Some(ConsumableFilter::Clear),
            "teleport_randomly" => return Some(ConsumableFilter::WorldAction),
            "remove_effects" => {
                let ids = match effect.get("effects")? {
                    Value::String(id) => {
                        if let Some(tag) = id.strip_prefix('#') {
                            return Some(ConsumableFilter::RemoveTag(tag.to_owned()));
                        }
                        vec![id.clone()]
                    }
                    Value::List(entries) => entries
                        .iter()
                        .filter_map(|id| match id {
                            Value::String(id) => Some(id.clone()),
                            _ => None,
                        })
                        .collect(),
                    _ => return None,
                };
                return Some(ConsumableFilter::Remove(ids));
            }
            "apply_effects" => {
                let Value::List(entries) = effect.get("effects")? else {
                    return None;
                };
                let effects = entries
                    .iter()
                    .filter_map(|entry| {
                        let Value::Compound(effect) = entry else {
                            return None;
                        };
                        let Value::String(id) = effect.get("id")? else {
                            return None;
                        };
                        let amplifier = match effect.get("amplifier") {
                            Some(Value::Int(value)) => u8::try_from(*value).ok()?,
                            Some(Value::Byte(value)) => *value as u8,
                            _ => 0,
                        };
                        Some(PotionEffect {
                            id: id.clone(),
                            amplifier,
                            duration: 0,
                        })
                    })
                    .collect();
                return Some(ConsumableFilter::Apply(effects));
            }
            _ => {}
        }
    }
    None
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
    let activity = entity.player_activity().unwrap_or_default();
    Some(LivingState {
        health,
        max_health,
        underwater: entity.water_contact().is_some_and(|(_, eyes, _)| eyes),
        fall_distance: host.effects.fall_distance(entity).unwrap_or_default(),
        on_fire: activity.burning,
        mining: activity.mining,
        sprinting: activity.sprinting,
        // shortcut: non-player burning and sprinting need a generic entity query.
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
                    || matches!(kind, Kind::Milk | Kind::Effects) && !player && !cures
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
                    Kind::Effects => consumable_filter(host, template)?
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
                        Kind::Milk | Kind::Effects => {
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
    if closed_root(host, entity, id) != Some(true) {
        return;
    }
    let Some(owner) = Owner::capture(entity) else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(store) = read(world) else { return };
    if store.root_lockout(id, tier).is_some() || !store.idle_upgrade_root(id) {
        return;
    }
    let Some(snapshot) = host.transfers.snapshot(entity) else {
        return;
    };
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return;
    }
    let members = inception::held_members(&store, id, &snapshot);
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
                    Carrier::Held(owner),
                    upgrade,
                ),
            );
        }
    }
}

fn loaded(world: World<'_>, position: [i32; 3]) -> bool {
    let [x, y, z] = position;
    let mut state = [content::UNLOADED_STATE];
    world.read(&[moddedmc_api::abi::Pos { x, y, z }], &mut state)
        && state[0] != content::UNLOADED_STATE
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
    let Some(store) = read(world) else { return };
    for (&id, placement) in &store.placed {
        if placement.dimension != dimension || !store.idle_upgrade_root(id) {
            continue;
        }
        let Some((_, tier)) = single_bag(&placement.stack) else {
            continue;
        };
        if !loaded(world, placement.position) {
            continue;
        }
        let members = inception::members(&store, id);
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
                                    Carrier::Placed(placement.position),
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

fn unique_held(world: World<'_>, host: &Host, id: u64) -> bool {
    let mut count = 0;
    for player in host.entities.players(world) {
        count += host
            .entities
            .with_entity(world, player, |entity| {
                (0..=40)
                    .filter(|&slot| {
                        entity
                            .player_inventory_item(slot)
                            .as_deref()
                            .and_then(tier)
                            .is_some()
                            && entity
                                .player_inventory_stack(slot)
                                .as_deref()
                                .and_then(stack_bag)
                                .is_some_and(|(bag, _)| bag == id)
                    })
                    .count()
            })
            .unwrap_or_default();
        if count > 1 {
            return false;
        }
    }
    count == 1
}

fn finish(world: World<'_>, host: &Host, id: u64, upgrade_slot: usize, drink: Drink) {
    if matches!(drink.carrier, Carrier::Held(_)) && !unique_held(world, host, drink.root) {
        return;
    }
    let Ok(finish) = interaction::require_durable_consumable() else {
        return;
    };
    host.entities.with_entity(world, drink.target, |entity| {
        if host.mobs.uuid(entity) != Some(drink.uuid) || living_state(host, entity).is_none() {
            return;
        }
        if let Carrier::Held(owner) = drink.carrier
            && (!owner.matches(entity)
                || !has_bag(entity, drink.root, drink.tier)
                || !nerfs::active_carrier(entity, drink.root, drink.tier)
                || closed_root(host, entity, drink.root) != Some(true))
        {
            return;
        }
        let Ok(_lock) = STORE_LOCK.try_lock() else {
            return;
        };
        let Some(&key) = KEY.get() else { return };
        let Some(Some(before)) = host.transfers.read(world, key) else {
            return;
        };
        let Some(mut store) = Store::decode(&before) else {
            return;
        };
        if !store.idle_upgrade_root(drink.root)
            || store.group_view(drink.root, drink.tier) != drink.link
        {
            return;
        }
        let members = match drink.carrier {
            Carrier::Held(_) => {
                if store.root_lockout(drink.root, drink.tier).is_some() {
                    return;
                }
                let Some(snapshot) = host.transfers.snapshot(entity) else {
                    return;
                };
                if !unique_carrier(snapshot.slots.iter().cloned(), drink.root, drink.tier)
                    || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == drink.root)
                {
                    return;
                }
                inception::held_members(&store, drink.root, &snapshot)
            }
            Carrier::Placed(position) => {
                if !no_foreign_carrier(world, None, drink.root)
                    || !store.placed.get(&drink.root).is_some_and(|p| {
                        p.position == position
                            && world.dimension_id() == Some(p.dimension.as_str())
                            && single_bag(&p.stack) == Some((drink.root, drink.tier))
                    })
                    || placed_transfer::live_carrier_snapshot(
                        world, &store, drink.root, drink.tier, position,
                    )
                    .is_none()
                {
                    return;
                }
                inception::members(&store, drink.root)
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
        finish.finish(
            world,
            entity,
            &consumed,
            creative,
            moddedmc_api::block_output::ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &after,
            },
        );
    });
}

// Completion runs every tick, independent of the five-tick candidate scan.
pub(super) fn finish_due(world: World<'_>, now: u64) {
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

#[cfg(test)]
mod tests {
    use super::*;
    fn effect(id: &str, amplifier: u8) -> PotionEffect {
        PotionEffect {
            id: format!("minecraft:{id}"),
            duration: 100,
            amplifier,
        }
    }
    #[test]
    fn configured_rules_and_missing_or_weaker_effects() {
        let state = LivingState {
            health: 14.9,
            max_health: 20.,
            underwater: true,
            on_fire: true,
            ..Default::default()
        };
        let regen = effect("regeneration", 0);
        let rule = Rule::for_potion(std::slice::from_ref(&regen));
        assert!(rule.matches(state));
        assert!(!rule.matches(LivingState {
            health: 15.0,
            ..state
        }));
        let matching = PotionMatch::default();
        assert!(matching.should_apply(std::slice::from_ref(&regen), &[]));
        assert!(!matching.should_apply(std::slice::from_ref(&regen), std::slice::from_ref(&regen)));
        assert!(matching.should_apply(&[effect("regeneration", 1)], &[regen]));
        assert!(Rule::for_potion(&[effect("water_breathing", 0)]).matches(state));
        assert!(Rule::for_potion(&[effect("fire_resistance", 0)]).matches(state));
        assert!(!Rule::for_potion(&[effect("water_breathing", 0)]).matches(LivingState::default()));
        assert!(!Rule::default().matches(state));
    }
    struct Exact;
    impl filters::Native for Exact {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(same_stack(&Some(a.to_vec()), &Some(b.to_vec())))
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
    }
    #[test]
    fn alchemy_upgrades_and_bottle_remainder_are_supported() {
        let mut bag = Bag::new(3);
        bag.upgrades[0] = marker(ADVANCED);
        bag.upgrades[1] = marker(ID);
        bag.upgrades[2] = marker(ADVANCED);
        assert_eq!(
            installed(&bag).map(|(slot, _)| slot).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        bag.items.fill(marker("minecraft:stone"));
        bag.items[0] = marker("minecraft:potion");
        let bottle = marker("minecraft:glass_bottle").unwrap();
        let trial = exchange(&bag, 0, &bottle, 64, &Exact).unwrap();
        assert_eq!(
            item_id(trial.items[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:glass_bottle")
        );
        let mut stacked = stack_fields(bag.items[0].as_deref().unwrap()).unwrap();
        stacked.insert("count".into(), Value::Int(2));
        bag.items[0] = fastnbt::to_bytes(&stacked).ok();
        assert!(exchange(&bag, 0, &bottle, 64, &Exact).is_none());
        bag.items[1] = None;
        let trial = exchange(&bag, 0, &bottle, 64, &Exact).unwrap();
        assert_eq!(stack_count(trial.items[0].as_deref().unwrap()), Some(1));
        assert_eq!(
            item_id(trial.items[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:glass_bottle")
        );
        assert_eq!(stack_count(bag.items[0].as_deref().unwrap()), Some(2));
    }
    fn potion(kind: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:potion",
            "count": (count),
            "components": {
                "minecraft:potion_contents": {"potion": (format!("minecraft:{kind}"))}
            }
        }))
        .unwrap()
    }

    #[test]
    fn advanced_alchemy_toggle_persists_and_skips_disabled_upgrades() {
        let raw = marker(ADVANCED).unwrap();
        let mut filter = filters::Filter::read(&raw).unwrap();
        let mut bag = Bag::new(3);
        bag.upgrades[1] = marker(ID);
        for enabled in [false, true] {
            assert!(edit(&mut filter, FILTER_ENABLED, false, true));
            bag.upgrades[0] = filter.write(&raw);
            let saved = filters::Filter::read(bag.upgrades[0].as_deref().unwrap()).unwrap();
            assert_eq!(saved.enabled, enabled);
            assert!(
                controls(&saved, true, true, 0)
                    .iter()
                    .any(|(_, tag, item, _)| {
                        *tag == FILTER_ENABLED
                            && *item
                                == if enabled {
                                    "minecraft:lime_dye"
                                } else {
                                    "minecraft:gray_dye"
                                }
                    })
            );
            let slots = installed(&bag).map(|(slot, _)| slot).collect::<Vec<_>>();
            assert_eq!(slots, if enabled { vec![0, 1] } else { vec![1] });
        }
    }

    #[test]
    fn advanced_edits_persist_and_clearing_resets_the_rule() {
        let raw = marker(ADVANCED).unwrap();
        let mut filter = filters::Filter::read(&raw).unwrap();
        assert_eq!(filter.templates.len(), 8);
        assert!(!edit(&mut filter, CONDITION + 7, true, true));
        let regen = potion("regeneration", 3);
        assert!(set_template(&mut filter, 7, &regen, |_| Some(vec![
            effect("regeneration", 0)
        ])));
        assert_eq!(
            filter.alchemy.rules[7],
            Rule::for_potion(&[effect("regeneration", 0)])
        );
        assert_eq!(
            stack_count(filter.templates[7].as_deref().unwrap()),
            Some(1)
        );
        assert!(!set_template(&mut filter, 0, &regen, |_| Some(vec![
            effect("regeneration", 0)
        ])));
        assert!(!set_template(
            &mut filter,
            0,
            &marker("minecraft:lingering_potion").unwrap(),
            |_| Some(vec![])
        ));
        assert!(edit(&mut filter, LOWER_HEALTH + 7, true, true));
        assert!(edit(&mut filter, MATCH_DURATION, true, true));
        assert!(!edit(&mut filter, TARGET, false, true));
        assert!(
            !controls(&filter, false, true, 0)
                .iter()
                .any(|(_, tag, _, _)| *tag == TARGET)
        );
        assert!(
            controls(&filter, true, true, 0)
                .iter()
                .any(|(_, tag, _, _)| *tag == TARGET)
        );
        assert!(edit(&mut filter, TARGET, true, true));
        let mut loaded = filters::Filter::read(&filter.write(&raw).unwrap()).unwrap();
        assert_eq!(loaded, filter);
        assert_eq!(loaded.alchemy.rules[7].health_percent, 70);
        assert!(!loaded.alchemy.matching.duration);
        assert!(!loaded.alchemy.target.accepts(true));
        assert!(loaded.alchemy.target.accepts(false));

        let strength = potion("strength", 1);
        assert!(set_template(&mut loaded, 7, &strength, |_| Some(vec![
            effect("strength", 0)
        ])));
        assert_eq!(loaded.alchemy.rules[7].condition, Condition::Hurt);
        assert_eq!(loaded.alchemy.rules[7].health_percent, 70);
        assert!(set_template(&mut loaded, 7, &[], |_| unreachable!()));
        assert_eq!(loaded.alchemy.rules[7], Rule::default());
        assert!(loaded.templates[7].is_none());
    }

    #[test]
    fn advanced_rules_gate_at_the_configured_threshold_and_use_harmful_effect_state() {
        let mut filter = filters::Filter::read(&marker(ADVANCED).unwrap()).unwrap();
        assert!(set_template(&mut filter, 0, &potion("healing", 1), |_| {
            Some(vec![effect("instant_health", 0)])
        }));
        assert!(edit(&mut filter, LOWER_HEALTH, true, true));
        let mut state = LivingState {
            health: 14.0,
            max_health: 20.0,
            ..Default::default()
        };
        assert!(!filter.alchemy.rules[0].matches(state));
        state.health -= 0.01;
        assert!(filter.alchemy.rules[0].matches(state));
        assert!(edit(&mut filter, CONDITION, true, true));
        assert!(!filter.alchemy.rules[0].matches(state));
        state.negative_effect = true;
        assert!(filter.alchemy.rules[0].matches(state));
        assert!(edit(&mut filter, CONDITION, true, true));
        assert!(!filter.alchemy.rules[0].matches(state));
        for id in ["fire_resistance", "speed", "haste"] {
            assert!(!Rule::for_potion(&[effect(id, 0)]).matches(state));
        }
    }

    #[test]
    fn activity_conditions_are_selectable_and_gate_both_alchemy_tiers() {
        let mut rule = Rule::default();
        for condition in [
            Condition::Always,
            Condition::UnderWater,
            Condition::OnFire,
            Condition::Falling,
            Condition::Mining,
            Condition::Sprinting,
            Condition::Hurt,
            Condition::NegativeEffect,
            Condition::Never,
        ] {
            rule.cycle();
            assert_eq!(rule.condition, condition);
        }
        for bits in 0..8 {
            let state = LivingState {
                on_fire: bits & 1 != 0,
                sprinting: bits & 2 != 0,
                mining: bits & 4 != 0,
                ..Default::default()
            };
            for (id, flag) in [
                ("fire_resistance", state.on_fire),
                ("speed", state.sprinting),
                ("haste", state.mining),
            ] {
                let potion = [effect(id, 0)];
                assert_eq!(Rule::for_potion(&potion).matches(state), flag);
            }
        }
    }

    #[test]
    fn configurable_alchemy_pages_preserve_active_rules_for_both_tiers() {
        use filters::{Filter, Kind};
        for (id, advanced, default_count) in [(ID, false, 4), (ADVANCED, true, 8)] {
            let raw = marker(id).unwrap();
            assert_eq!(Filter::read(&raw).unwrap().templates.len(), default_count);
            let mut filter = Filter::read_with_slots(&raw, Kind::Alchemy, advanced, 20).unwrap();
            let regen = potion("regeneration", 1);
            assert!(set_template(&mut filter, 19, &regen, |_| Some(vec![
                effect("regeneration", 0)
            ])));
            assert!(edit(&mut filter, LOWER_HEALTH + 19, false, advanced));
            assert_eq!(filter.alchemy.rules[19].health_percent, 70);
            let layout = controls(&filter, false, advanced, 16);
            assert!(
                layout
                    .iter()
                    .any(|(slot, tag, _, _)| *slot == 12 && *tag == CONDITION + 19)
            );
            assert!(layout.iter().any(|(_, tag, _, _)| *tag == PREVIOUS));
            assert!(!layout.iter().any(|(_, tag, _, _)| *tag == NEXT));
            assert_eq!(extra_filter_slot(filter_page(6, 16)), Some(6));
            assert_eq!(page_start(filter_page(6, 16)), 16);
            assert!(set_template(&mut filter, 0, &potion("healing", 1), |_| {
                Some(vec![effect("instant_health", 0)])
            }));
            let saved = filter.write(&raw).unwrap();
            let reduced =
                Filter::read_with_slots(&saved, Kind::Alchemy, advanced, default_count).unwrap();
            assert_eq!(reduced.alchemy.rules.len(), default_count);
            assert_eq!(reduced.alchemy.rules[0].condition, Condition::Hurt);
            assert!(reduced.templates[0].is_some());
            assert_eq!(edit(&mut filter, MATCH_DURATION, false, advanced), advanced);
        }
    }

    #[test]
    fn advanced_selection_requires_a_matching_potion_and_bottle_space() {
        let template = potion("strength", 1);
        let template_effects = vec![effect("strength", 0)];
        let mut long = effect("strength", 0);
        long.duration += 100;
        let mut store = Store::default();
        let mut bag = Bag::new(0);
        bag.items[0] = Some(potion("poison", 1));
        bag.items[1] = Some(potion("long_strength", 1));
        store.bags.insert(1, bag);
        let inspect = |raw: &[u8]| {
            if same_stack(&Some(raw.to_vec()), &Some(potion("long_strength", 1))) {
                Some(vec![long.clone()])
            } else if same_stack(&Some(raw.to_vec()), &Some(template.clone())) {
                Some(template_effects.clone())
            } else {
                Some(vec![effect("poison", 0)])
            }
        };
        let bottle = marker("minecraft:glass_bottle").unwrap();
        let pick = |store: &Store, matching, creative| {
            candidate(store, &[1], Kind::Potion, |bag, slot, raw| {
                let effects = inspect(raw)?;
                (matches_potion(
                    matching,
                    &Exact,
                    raw,
                    &effects,
                    &template,
                    &template_effects,
                ) && (creative || exchange(bag, slot, &bottle, 64, &Exact).is_some()))
                .then_some(32)
            })
            .map(|(_, slot, _, _)| slot)
        };
        assert_eq!(pick(&store, PotionMatch::default(), false), None);
        let matching = PotionMatch {
            duration: false,
            ..PotionMatch::default()
        };
        assert_eq!(pick(&store, matching, false), Some(1));
        let bag = store.bags.get_mut(&1).unwrap();
        bag.items.fill(marker("minecraft:stone"));
        bag.items[1] = Some(potion("long_strength", 2));
        assert_eq!(pick(&store, matching, false), None);
        assert_eq!(pick(&store, matching, true), Some(1));
        store.bags.get_mut(&1).unwrap().items[2] = Some(template.clone());
        assert_eq!(pick(&store, PotionMatch::default(), false), Some(2));
    }

    #[test]
    fn known_alchemy_drinks_have_release_defaults() {
        let upgrade = marker(ADVANCED).unwrap();
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        assert!(set_template(
            &mut filter,
            0,
            &marker("minecraft:ominous_bottle").unwrap(),
            |_| unreachable!()
        ));
        assert!(set_template(
            &mut filter,
            1,
            &marker("minecraft:milk_bucket").unwrap(),
            |_| unreachable!()
        ));
        assert_eq!(filter.alchemy.rules[0].condition, Condition::Always);
        assert_eq!(filter.alchemy.rules[1].condition, Condition::NegativeEffect);
        assert!(Kind::of(&marker("minecraft:splash_potion").unwrap()) == Some(Kind::Splash));
        assert!(Kind::of(&marker("minecraft:lingering_potion").unwrap()).is_none());
    }

    #[test]
    fn drink_candidate_defers_custom_use_timing_to_native_inspection() {
        let mut fields = stack_fields(&marker("minecraft:potion").unwrap()).unwrap();
        let mut components = HashMap::from([(
            "minecraft:potion_contents".into(),
            fastnbt::nbt!({
                "custom_effects": [{"id": "minecraft:night_vision", "duration": 2400,
                    "show_particles": 0i8, "show_icon": 0i8}]
            }),
        )]);
        fields.insert("components".into(), Value::Compound(components.clone()));
        assert!(Kind::of(&fastnbt::to_bytes(&fields).unwrap()) == Some(Kind::Potion));

        components.insert(
            "minecraft:consumable".into(),
            fastnbt::nbt!({"consume_seconds": 1f32}),
        );
        fields.insert("components".into(), Value::Compound(components));
        assert!(Kind::of(&fastnbt::to_bytes(&fields).unwrap()) == Some(Kind::Potion));
    }
}
