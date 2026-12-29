//! A placed Alchemy upgrade pays one exact consumable for the selected living target.
use fastnbt::Value;
use moddedmc_api::{
    Pos, abi,
    content::World,
    effects,
    entities::{self, Entity},
    interaction, mobs,
    stacks::{self, PotionEffect},
};
use sophisticated_consumable_data::{ConsumeEffect, first_effect};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    compression,
    consumable::{self, Remainder},
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, decode_stack},
    stack_upgrades,
};

const CHECK: u64 = 5;
const RANGE: f64 = 3.0;
const BASIC: &str = "sophisticatedstorage:alchemy_upgrade";
const ADVANCED: &str = "sophisticatedstorage:advanced_alchemy_upgrade";
const MILK: &str = "minecraft:milk_bucket";
const LOWER_HEALTH: usize = 18;
const RAISE_HEALTH: usize = 27;
const MATCH_TARGET: usize = 43;

struct Pending {
    target: i32,
    target_uuid: [u8; 16],
    source: crate::double_chests::PlacedSource,
    compressed: bool,
    upgrade_slot: usize,
    upgrade: Compound,
    source_slot: usize,
    source_count: u32,
    bottle: Compound,
    due: u64,
}

#[derive(Default)]
struct Entry {
    next: u64,
    pending: Option<Pending>,
}

type Positions = HashMap<Pos, Entry>;
static RUNNING: LazyLock<Mutex<HashMap<usize, Positions>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn slots(id: &str) -> Option<usize> {
    match id {
        BASIC => Some(4),
        ADVANCED => Some(8),
        _ => None,
    }
}

pub(crate) fn label(id: &str) -> Option<&'static str> {
    match id {
        BASIC => Some("Alchemy Upgrade"),
        ADVANCED => Some("Advanced Alchemy Upgrade"),
        _ => None,
    }
}

// Only canonical milk's built-in clearing effect is admitted here. Cosmetic
// markers may distinguish samples but cannot replace its use or remainder.
fn is_milk(item: &Compound) -> bool {
    filters::item_id(item) == Some(MILK)
        && item.get("components").is_none_or(|parts| match parts {
            Value::Compound(parts) => parts.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "minecraft:custom_data" | "minecraft:custom_name" | "minecraft:item_name"
                )
            }),
            _ => false,
        })
}

fn has_harmful_effect(entity: Entity<'_>) -> bool {
    effects::require()
        .ok()
        .and_then(|api| api.active_effects(entity))
        .is_some_and(|effects| effects.iter().any(|(category, _)| *category == 1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Condition {
    Never,
    Always,
    UnderWater,
    OnFire,
    Falling,
    Mining,
    Sprinting,
    Hurt,
    NegativeEffect,
}

impl Condition {
    // The released editor cycles in this order; preserve keys already used in saves.
    const ALL: [(Self, &'static str, &'static str); 9] = [
        (Self::Never, "never", "Never apply"),
        (Self::Always, "always", "Allow when effect is missing"),
        (Self::UnderWater, "under_water", "When underwater"),
        (Self::OnFire, "on_fire", "When on fire"),
        (Self::Falling, "falling", "When falling more than 2 blocks"),
        (Self::Mining, "mining", "When mining"),
        (Self::Sprinting, "sprinting", "When sprinting"),
        (Self::Hurt, "hurt", "When hurt"),
        (
            Self::NegativeEffect,
            "negative_effect",
            "When a harmful effect is active",
        ),
    ];

    fn for_rule(rule: &Compound) -> Self {
        let key = filters::string(rule, "condition", "never");
        Self::ALL
            .iter()
            .find_map(|&(condition, name, _)| (key == name).then_some(condition))
            .unwrap_or(Self::Never)
    }

    fn for_effect(id: &str) -> Self {
        match id {
            "minecraft:water_breathing" => Self::UnderWater,
            "minecraft:instant_health" | "minecraft:regeneration" => Self::Hurt,
            "minecraft:fire_resistance" => Self::OnFire,
            "minecraft:speed" => Self::Sprinting,
            "minecraft:haste" => Self::Mining,
            "minecraft:slow_falling" => Self::Falling,
            _ => Self::Always,
        }
    }

    fn matches(
        self,
        rule: &Compound,
        health: f32,
        max: f32,
        action: impl FnOnce(Self) -> bool,
    ) -> bool {
        if !health.is_finite() || !max.is_finite() || health <= 0.0 || max <= 0.0 {
            return false;
        }
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::Hurt => health < max && health / max < f32::from(health_percent(rule)) / 100.0,
            _ => action(self),
        }
    }

    fn write(self, rule: &mut Compound) {
        rule.insert(
            "condition".into(),
            Value::String(Self::ALL[self as usize].1.into()),
        );
        rule.insert("health_percent".into(), Value::Int(75));
    }

    fn label(self, rule: &Compound) -> String {
        if self == Self::Hurt {
            format!("Health below {}%", health_percent(rule))
        } else {
            Self::ALL[self as usize].2.into()
        }
    }
}

fn health_percent(rule: &Compound) -> u8 {
    match rule.get("health_percent") {
        Some(Value::Int(percent @ 0..=100)) => *percent as u8,
        _ => 75,
    }
}

fn activity(condition: Condition, entity: Entity<'_>) -> bool {
    match condition {
        Condition::UnderWater => entity.water_contact().is_some_and(|(_, eyes, _)| eyes),
        Condition::Falling => effects::require()
            .ok()
            .and_then(|host| host.fall_distance(entity))
            .is_some_and(|distance| distance > 2.0),
        Condition::OnFire | Condition::Sprinting if entity.as_player().is_none() => {
            entity.nonplayer_living_activity().is_some_and(|activity| {
                if condition == Condition::OnFire {
                    activity.burning
                } else {
                    activity.sprinting
                }
            })
        }
        Condition::OnFire | Condition::Mining | Condition::Sprinting => {
            let activity = sophisticated_consumable_data::living_activity(entity);
            match condition {
                Condition::OnFire => activity.burning,
                Condition::Mining => activity.mining,
                Condition::Sprinting => activity.sprinting,
                _ => unreachable!(),
            }
        }
        Condition::NegativeEffect => has_harmful_effect(entity),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlchemyItem {
    Milk,
    Potion,
    Splash,
    Ominous,
    GoldenApple,
    Effects,
}

impl AlchemyItem {
    fn of(item: &Compound) -> Option<Self> {
        match filters::item_id(item)? {
            MILK => is_milk(item).then_some(Self::Milk),
            "minecraft:potion" => Some(Self::Potion),
            "minecraft:splash_potion" => Some(Self::Splash),
            "minecraft:ominous_bottle" => Some(Self::Ominous),
            "minecraft:golden_apple" => Some(Self::GoldenApple),
            _ => Some(Self::Effects),
        }
    }

    fn potion(self) -> bool {
        matches!(self, Self::Potion | Self::Splash)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Targets {
    Players,
    Both,
    Entities,
}

impl Targets {
    const STATES: [(Self, &'static str, &'static str, &'static str); 3] = [
        (Self::Players, "players", "minecraft:player_head", "Players"),
        (
            Self::Both,
            "players_and_entities",
            "minecraft:golden_helmet",
            "Players and Entities",
        ),
        (
            Self::Entities,
            "entities",
            "minecraft:cow_spawn_egg",
            "Entities",
        ),
    ];

    fn selected(settings: &Compound) -> Self {
        let saved = filters::string(settings, "entity_match", "");
        Self::STATES
            .iter()
            .find_map(|&(mode, key, ..)| (saved == key).then_some(mode))
            .unwrap_or(Self::Both)
    }

    fn admits(self, player: bool) -> bool {
        self == Self::Both || (self == Self::Players) == player
    }

    fn advance(self, settings: &mut Compound) {
        let (_, key, ..) = Self::STATES[(self as usize + 1) % Self::STATES.len()];
        settings.insert("entity_match".into(), Value::String(key.into()));
    }
}

const MATCH_OPTIONS: [(usize, &str, &str, &str, &str); 3] = [
    (
        39,
        "match_all_effects",
        "minecraft:blaze_powder",
        "Apply when any sample effect is missing",
        "Apply only when all sample effects are missing",
    ),
    (
        40,
        "match_duration",
        "minecraft:clock",
        "Match potion effect duration",
        "Ignore potion effect duration",
    ),
    (
        42,
        "match_amplifier",
        "minecraft:glowstone_dust",
        "Match potion effect amplifier",
        "Ignore potion effect amplifier",
    ),
];

#[derive(Clone, Copy)]
struct EffectMatch {
    all: bool,
    duration: bool,
    amplifier: bool,
}

impl EffectMatch {
    fn from_settings(settings: &Compound, advanced: bool) -> Self {
        let enabled = |index: usize| {
            !advanced || settings.get(MATCH_OPTIONS[index].1) != Some(&Value::Byte(0))
        };
        Self {
            all: enabled(0),
            duration: enabled(1),
            amplifier: enabled(2),
        }
    }

    fn exact(self) -> bool {
        self.all && self.duration && self.amplifier
    }

    fn selects(self, offered: &[PotionEffect], sample: &[PotionEffect]) -> bool {
        let has = |wanted: &PotionEffect| {
            offered.iter().any(|effect| {
                effect.id == wanted.id
                    && (!self.duration || effect.duration == wanted.duration)
                    && (!self.amplifier || effect.amplifier == wanted.amplifier)
            })
        };
        let Some(first) = sample.first() else {
            return false;
        };
        if self.all {
            sample.iter().all(has)
        } else {
            // The released non-all mode only uses the first sample effect
            // when selecting a bottle from the inventory, not the first match.
            has(first)
        }
    }

    fn should_apply(
        self,
        sample: &[PotionEffect],
        mut active: impl FnMut(&PotionEffect) -> bool,
    ) -> bool {
        !sample.is_empty()
            && if self.all {
                !sample.iter().all(active)
            } else {
                !sample.iter().any(&mut active)
            }
    }
}

fn potion_effects(raw: &[u8]) -> Option<Vec<PotionEffect>> {
    let found = stacks::require_inspection().ok()?.potion_effects(raw)?;
    (!found.is_empty()).then_some(found)
}

fn consumable_effect(raw: &[u8]) -> Option<ConsumeEffect> {
    let component = crate::API
        .get()?
        .stacks
        .component(raw, "minecraft:consumable")?;
    first_effect(&component, false)
}

fn consumable_default(effect: &ConsumeEffect) -> Option<Condition> {
    match effect {
        ConsumeEffect::Apply(list) => Some(
            list.first()
                .map_or(Condition::Never, |effect| Condition::for_effect(&effect.id)),
        ),
        ConsumeEffect::Clear | ConsumeEffect::Remove(_) => Some(Condition::NegativeEffect),
        ConsumeEffect::RemoveTag(tag) => sophisticated_consumable_data::removal_tag_values(tag)
            .is_some_and(|ids| !ids.is_empty())
            .then_some(Condition::NegativeEffect),
        ConsumeEffect::WorldAction => None,
    }
}

fn consumable_target(effect: &ConsumeEffect, entity: Entity<'_>, matching: EffectMatch) -> bool {
    let Ok(host) = effects::require() else {
        return false;
    };
    match effect {
        ConsumeEffect::Apply(list) => matching.should_apply(list, |wanted| {
            host.effect_instance(entity, &wanted.id)
                .is_some_and(|active| !matching.amplifier || active.amplifier >= wanted.amplifier)
        }),
        ConsumeEffect::Clear => true,
        ConsumeEffect::Remove(_) | ConsumeEffect::RemoveTag(_) => {
            sophisticated_consumable_data::removal_applies(effect, entity, matching.all)
                == Some(true)
        }
        ConsumeEffect::WorldAction => false,
    }
}

fn sample_kind(item: &Compound, raw: &[u8]) -> Option<Condition> {
    let native = interaction::require_durable_consumable()
        .ok()?
        .describe(raw)?;
    match AlchemyItem::of(item)? {
        AlchemyItem::Milk => {
            let remainder = decode_stack(&native.remainder)?;
            (filters::item_id(&remainder) == Some("minecraft:bucket"))
                .then_some(Condition::NegativeEffect)
        }
        AlchemyItem::Ominous | AlchemyItem::GoldenApple => Some(Condition::Always),
        AlchemyItem::Potion | AlchemyItem::Splash => {
            Some(Condition::for_effect(&potion_effects(raw)?.first()?.id))
        }
        AlchemyItem::Effects => consumable_default(&consumable_effect(raw)?),
    }
}

fn apple_target(item: &Compound, entity: Entity<'_>, matching: EffectMatch) -> bool {
    if entity.registry_id() == "minecraft:zombie_villager" {
        return entity.flags() & abi::ENTITY_ZOMBIE_CURE_READY != 0;
    }
    entity.as_player().is_some()
        && fastnbt::to_bytes(item)
            .ok()
            .and_then(|raw| consumable_effect(&raw))
            .is_some_and(|effect| consumable_target(&effect, entity, matching))
}

struct Sample {
    kind: AlchemyItem,
    item: Compound,
    effects: Vec<PotionEffect>,
}

impl Sample {
    fn for_target(item: Compound, entity: Entity<'_>, matching: EffectMatch) -> Option<Self> {
        let kind = AlchemyItem::of(&item)?;
        if kind == AlchemyItem::GoldenApple && !apple_target(&item, entity, matching) {
            return None;
        }
        if kind == AlchemyItem::Effects {
            // The released generic definition only admits players. The
            // dedicated potion and cure definitions keep their native targets.
            entity.as_player()?;
            let sample = consumable_effect(&fastnbt::to_bytes(&item).ok()?)?;
            if !consumable_target(&sample, entity, matching) {
                return None;
            }
        }
        let described = if kind.potion() {
            let raw = fastnbt::to_bytes(&item).ok()?;
            let offered = potion_effects(&raw)?;
            let effects = effects::require().ok()?;
            if !matching.should_apply(&offered, |effect| {
                effects
                    .effect_instance(entity, &effect.id)
                    .is_some_and(|active| {
                        !matching.amplifier || active.amplifier >= effect.amplifier
                    })
            }) {
                return None;
            }
            offered
        } else {
            if kind == AlchemyItem::Ominous
                && effects::require()
                    .ok()?
                    .effect_instance(entity, "minecraft:bad_omen")
                    .is_some()
            {
                return None;
            }
            Vec::new()
        };
        Some(Self {
            kind,
            item,
            effects: described,
        })
    }

    fn admits(&self, bottle: &Compound, raw: &[u8], matching: EffectMatch) -> bool {
        if self.kind == AlchemyItem::Effects {
            return bottle == &self.item;
        }
        if AlchemyItem::of(bottle) != Some(self.kind) {
            return false;
        }
        match self.kind {
            AlchemyItem::Ominous => true,
            AlchemyItem::Potion | AlchemyItem::Splash if !matching.exact() => {
                potion_effects(raw).is_some_and(|offered| matching.selects(&offered, &self.effects))
            }
            _ => bottle == &self.item,
        }
    }
}

/// Stock ghost samples are never consumed. Conditions use a second row and
/// can be changed independently from the physical potion or any other rule.
pub(crate) fn edit_rule(
    settings: &mut Compound,
    count: usize,
    slot: usize,
    cursor: &[u8],
) -> Option<()> {
    if slot == 41 {
        if !cursor.is_empty() {
            return None;
        }
        let enabled = settings.get("enabled") != Some(&Value::Byte(0));
        settings.insert("enabled".into(), Value::Byte(i8::from(!enabled)));
        return Some(());
    }
    if !matches!(count, 4 | 8) {
        return None;
    }
    if count == 8 && slot == MATCH_TARGET {
        if !cursor.is_empty() {
            return None;
        }
        Targets::selected(settings).advance(settings);
        return Some(());
    }
    if count == 8
        && let Some((_, key, ..)) = MATCH_OPTIONS.iter().find(|(control, ..)| *control == slot)
    {
        if !cursor.is_empty() {
            return None;
        }
        let enabled = settings.get(*key) != Some(&Value::Byte(0));
        settings.insert((*key).into(), Value::Byte(i8::from(!enabled)));
        return Some(());
    }
    let adjust = if (LOWER_HEALTH..LOWER_HEALTH + count).contains(&slot) {
        Some((slot - LOWER_HEALTH, -5))
    } else if (RAISE_HEALTH..RAISE_HEALTH + count).contains(&slot) {
        Some((slot - RAISE_HEALTH, 5))
    } else {
        None
    };
    if slot >= count * 2 && adjust.is_none() {
        return None;
    }
    let mut entries = match settings.get("alchemy_rules") {
        None => Vec::new(),
        Some(Value::List(entries)) if entries.len() <= count => entries.clone(),
        _ => return None,
    };
    entries.resize_with(count, || Value::Compound(Compound::new()));
    let index = adjust.map_or(slot % count, |(index, _)| index);
    if let Some((_, difference)) = adjust {
        let Value::Compound(rule) = &mut entries[index] else {
            return None;
        };
        if !cursor.is_empty()
            || filters::compound(rule, "potion").is_none()
            || Condition::for_rule(rule) != Condition::Hurt
        {
            return None;
        }
        let percent = (i32::from(health_percent(rule)) + difference).clamp(0, 100);
        rule.insert("health_percent".into(), Value::Int(percent));
    } else if slot < count {
        if cursor.is_empty() {
            entries[index] = Value::Compound(Compound::new());
        } else {
            let mut bottle = decode_stack(cursor)?;
            // Ghost filters quote one item even when the cursor holds a stack.
            // The durable native descriptor deliberately refuses multi-item uses.
            bottle.insert("count".into(), Value::Int(1));
            let raw = fastnbt::to_bytes(&bottle).ok()?;
            let condition = sample_kind(&bottle, &raw)?;
            let Value::Compound(rule) = &mut entries[index] else {
                return None;
            };
            // Only a previously empty slot selects a default. Replacing a sample
            // is independent of the condition the player already set for this slot.
            if filters::compound(rule, "potion").is_none() {
                condition.write(rule);
            }
            rule.insert("potion".into(), Value::Compound(bottle));
        }
    } else {
        if !cursor.is_empty() {
            return None;
        }
        let Value::Compound(rule) = &mut entries[index] else {
            return None;
        };
        filters::compound(rule, "potion")?;
        let current = Condition::for_rule(rule);
        Condition::ALL[(current as usize + 1) % Condition::ALL.len()]
            .0
            .write(rule);
    }
    while matches!(entries.last(), Some(Value::Compound(rule)) if rule.is_empty()) {
        entries.pop();
    }
    settings.insert("alchemy_rules".into(), Value::List(entries));
    Some(())
}

pub(crate) fn render_rules(
    settings: &Compound,
    count: usize,
    out: &mut [Option<Vec<u8>>],
) -> Option<()> {
    if !matches!(count, 4 | 8) {
        return None;
    }
    if let Some(Value::List(entries)) = settings.get("alchemy_rules") {
        for (index, entry) in entries.iter().take(count).enumerate() {
            let Value::Compound(rule) = entry else {
                continue;
            };
            let Some(sample) = filters::compound(rule, "potion") else {
                continue;
            };
            out[index] = Some(fastnbt::to_bytes(sample).ok()?);
            let condition = Condition::for_rule(rule);
            out[index + count] = Some(crate::pages::control_stack(
                "minecraft:clock",
                &condition.label(rule),
            )?);
            if condition == Condition::Hurt {
                out[index + LOWER_HEALTH] = Some(crate::pages::control_stack(
                    "minecraft:redstone",
                    "Lower health threshold by 5%",
                )?);
                out[index + RAISE_HEALTH] = Some(crate::pages::control_stack(
                    "minecraft:glowstone_dust",
                    "Raise health threshold by 5%",
                )?);
            }
        }
    }
    if count == 8 {
        let (_, _, icon, label) = Targets::STATES[Targets::selected(settings) as usize];
        out[MATCH_TARGET] = Some(crate::pages::control_stack(
            icon,
            &format!("Alchemy targets: {label}"),
        )?);
        for (slot, key, icon, enabled, disabled) in MATCH_OPTIONS {
            let label = if settings.get(key) == Some(&Value::Byte(0)) {
                disabled
            } else {
                enabled
            };
            out[slot] = Some(crate::pages::control_stack(icon, label)?);
        }
    }
    out[41] = Some(crate::pages::control_stack(
        "minecraft:redstone",
        if settings.get("enabled") == Some(&Value::Byte(0)) {
            "Alchemy disabled"
        } else {
            "Alchemy enabled"
        },
    )?);
    Some(())
}
fn installed(container: &Container, inv: &Inventory) -> Option<Vec<Option<Compound>>> {
    stack_upgrades::read_slots(
        inv.entity_data(),
        crate::upgrade_slots::count(container.storage, inv.entity_data()),
    )
}

fn is_alchemy(item: &Compound) -> bool {
    filters::item_id(item).and_then(slots).is_some()
}

fn rules(upgrade: &Compound) -> Option<&[Value]> {
    let max = slots(filters::item_id(upgrade)?)?;
    let settings = filters::settings(upgrade)?;
    if settings.get("enabled") == Some(&Value::Byte(0)) {
        return None;
    }
    let Value::List(rules) = settings.get("alchemy_rules")? else {
        return None;
    };
    (!rules.is_empty() && rules.len() <= max).then_some(rules)
}

fn allowed_sample(
    rule: &Value,
    health: f32,
    max: f32,
    action: impl FnOnce(Condition) -> bool,
) -> Option<Compound> {
    let Value::Compound(rule) = rule else {
        return None;
    };
    let condition = Condition::for_rule(rule);
    if !condition.matches(rule, health, max, action) {
        return None;
    }
    let mut sample = filters::compound(rule, "potion")?.clone();
    crate::inventory::normalize(&mut sample);
    Some(sample)
}

fn eligible(entity: Entity<'_>) -> Option<([u8; 16], f32, f32)> {
    let mobs = mobs::require().ok()?;
    if entity.as_player().is_some() && !matches!(mobs.game_mode(entity)?, 0 | 2) {
        return None;
    }
    let (health, max) = mobs.health(entity)?;
    (health.is_finite() && health > 0.0 && max.is_finite() && max > 0.0)
        .then(|| Some((mobs.uuid(entity)?, health, max)))
        .flatten()
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let container = Container::load(world, pos);
    let data = container
        .as_ref()
        .filter(|c| c.is_tick_owner())
        .and_then(|c| fastnbt::from_bytes::<Compound>(c.data()).ok());
    let slots = container.as_ref().zip(data.as_ref()).and_then(|(c, data)| {
        stack_upgrades::read_slots(data, crate::upgrade_slots::count(c.storage, data))
    });
    reconcile_loaded(world, pos, container.as_ref(), slots.as_deref());
}

pub(crate) fn unload(world: World<'_>, pos: Pos) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut run) = RUNNING.lock() {
        if let Some(p) = run.get_mut(&world.id()) {
            p.remove(&pos);
        }
        ACTIVE.store(run.values().any(|p| !p.is_empty()), Ordering::Release);
    }
}

pub(crate) fn reconcile_loaded(
    world: World<'_>,
    pos: Pos,
    container: Option<&Container>,
    slots: Option<&[Option<Compound>]>,
) {
    let owns_upgrade = container.is_some_and(|c| {
        c.position == pos
            && c.is_tick_owner()
            && slots.is_some_and(|slots| slots.iter().flatten().any(is_alchemy))
    });
    if let Ok(mut run) = RUNNING.lock() {
        let positions = run.entry(world.id()).or_default();
        if owns_upgrade {
            positions.entry(pos).or_default();
        } else {
            positions.remove(&pos);
        }
        ACTIVE.store(run.values().any(|p| !p.is_empty()), Ordering::Release);
    }
}

pub(crate) fn tick_scheduled(world: World<'_>, now: u64) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let due = RUNNING
        .lock()
        .ok()
        .and_then(|mut run| {
            Some(
                run.get_mut(&world.id())?
                    .iter_mut()
                    .filter_map(|(&pos, entry)| {
                        if entry.pending.as_ref().is_some_and(|lease| lease.due <= now) {
                            entry.next = now.saturating_add(CHECK);
                            return Some((pos, entry.pending.take()));
                        }
                        if entry.pending.is_none() && entry.next <= now {
                            entry.next = now.saturating_add(CHECK);
                            return Some((pos, None));
                        }
                        None
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    let Ok(entities) = entities::require() else {
        return;
    };
    for (pos, pending) in due {
        if let Some(pending) = pending {
            entities.with_entity(world, pending.target, |entity| {
                finish(world, pos, entity, pending)
            });
        } else if let Some(prepared) = plan(world, pos, now)
            && let Ok(mut run) = RUNNING.lock()
            && let Some(entry) = run.get_mut(&world.id()).and_then(|p| p.get_mut(&pos))
        {
            entry.pending = Some(prepared);
        }
    }
}

fn plan(world: World<'_>, pos: Pos, now: u64) -> Option<Pending> {
    let native = interaction::require_durable_consumable().ok()?;
    let entities = entities::require().ok()?;
    let min = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) - RANGE);
    let max = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 1.0 + RANGE);
    let candidates = entities.entities_matching(world, min, max, -1, abi::ENTITY_NON_LIVING);
    if candidates.is_empty() {
        return None;
    }
    let container = Container::load(world, pos)?;
    if container.position != pos || !container.is_tick_owner() {
        return None;
    }
    let inventory = container.inventory()?;
    let compressed = compression::blocks_fallback(container.data())
        || compression::has_mode(inventory.entity_data());
    if compressed && !compression::admits_ordinary_alchemy(&container, &inventory) {
        return None;
    }
    let upgrades = installed(&container, &inventory)?;
    let entries = upgrades
        .iter()
        .enumerate()
        .filter_map(|(index, upgrade)| {
            let upgrade = upgrade.as_ref()?;
            let entries = rules(upgrade)?;
            let settings = filters::settings(upgrade)?;
            let advanced = slots(filters::item_id(upgrade)?) == Some(8);
            let targets = if advanced {
                Targets::selected(settings)
            } else {
                Targets::Both
            };
            Some((
                index,
                upgrade,
                entries,
                targets,
                EffectMatch::from_settings(settings, advanced),
            ))
        })
        .collect::<Vec<_>>();
    if entries.is_empty() || inventory.occupied().next().is_none() {
        return None;
    }
    candidates.into_iter().find_map(|id| {
        entities
            .with_entity(world, id, |entity| {
                let (target_uuid, health, max) = eligible(entity)?;
                let player = entity.as_player().is_some();
                for &(upgrade_slot, upgrade, rules, targets, matching) in &entries {
                    if !targets.admits(player) {
                        continue;
                    }
                    for rule in rules {
                        let Some(sample) = allowed_sample(rule, health, max, |condition| {
                            activity(condition, entity)
                        })
                        .and_then(|sample| Sample::for_target(sample, entity, matching)) else {
                            continue;
                        };
                        for source_slot in inventory.occupied().map(|s| s as usize) {
                            if compressed && compression::protected(&inventory, source_slot) {
                                continue;
                            }
                            let Some((source_count, bottle, raw)) = inventory
                                .preview(source_slot)
                                .and_then(|(count, raw)| Some((count, decode_stack(&raw)?, raw)))
                            else {
                                continue;
                            };
                            if !sample.admits(&bottle, &raw, matching) {
                                continue;
                            }
                            let Some(use_info) = native.describe(&raw) else {
                                continue;
                            };
                            if !(1..=200).contains(&use_info.ticks)
                                || compressed
                                    && (source_count != 1
                                        || !consumable::compressed_alchemy_dose(
                                            &raw,
                                            &use_info.remainder,
                                        ))
                            {
                                continue;
                            }
                            return Some(Pending {
                                target: entity.id(),
                                target_uuid,
                                source: container.placed_source(),
                                compressed,
                                upgrade_slot,
                                upgrade: upgrade.clone(),
                                source_slot,
                                source_count,
                                bottle,
                                due: now.saturating_add(u64::from(use_info.ticks)),
                            });
                        }
                    }
                }
                None
            })
            .flatten()
    })
}

fn finish(world: World<'_>, pos: Pos, entity: Entity<'_>, pending: Pending) -> Option<()> {
    let (target_uuid, _, _) = eligible(entity)?;
    if target_uuid != pending.target_uuid {
        return None;
    }
    let container = Container::load(world, pos)?;
    if container.position != pos
        || !container.is_tick_owner()
        || container.placed_source() != pending.source
    {
        return None;
    }
    let inventory = container.inventory()?;
    let compressed = compression::blocks_fallback(container.data())
        || compression::has_mode(inventory.entity_data());
    if compressed != pending.compressed
        || compressed
            && (!compression::admits_ordinary_alchemy(&container, &inventory)
                || compression::protected(&inventory, pending.source_slot)
                || pending.source_count != 1)
    {
        return None;
    }
    let upgrades = installed(&container, &inventory)?;
    if upgrades.get(pending.upgrade_slot)?.as_ref()? != &pending.upgrade {
        return None;
    }
    let (count, raw) = inventory.preview(pending.source_slot)?;
    if count != pending.source_count {
        return None;
    }
    let bottle = decode_stack(&raw)?;
    // The release chooses the rule when use begins, not after its duration.
    // Keep the exact live target, upgrade, source and item. A target that
    // surfaced, landed or walked out of range still finishes the started use.
    if bottle != pending.bottle {
        return None;
    }
    consumable::settle(
        world,
        &container,
        &inventory,
        pending.source_slot,
        entity,
        &raw,
        Remainder::RequireStorage,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advanced_effect_filters_preserve_released_first_effect_and_active_rules() {
        let effect = |id: &str, duration, amplifier| PotionEffect {
            id: id.into(),
            duration,
            amplifier,
        };
        let sample = [effect("speed", 800, 1), effect("haste", 1_200, 0)];
        let short = [effect("speed", 400, 1)];
        let weak = [effect("speed", 400, 0)];
        let unrelated = [effect("haste", 1_200, 0)];
        let mut matching = EffectMatch {
            all: false,
            duration: true,
            amplifier: true,
        };
        assert!(matching.selects(&sample[..1], &sample));
        assert!(!matching.selects(&unrelated, &sample));
        assert!(!matching.selects(&short, &sample));
        assert!(!matching.should_apply(&sample, |entry| entry.id == "haste"));
        matching.duration = false;
        assert!(matching.selects(&short, &sample));
        assert!(!matching.selects(&weak, &sample));
        matching.amplifier = false;
        assert!(matching.selects(&weak, &sample));
        matching.all = true;
        assert!(!matching.selects(&weak, &sample));
        assert!(matching.should_apply(&sample, |entry| entry.id == "haste"));
    }

    #[test]
    fn advanced_effect_matching_toggles_are_saved_independently() {
        let mut basic = Compound::new();
        assert!(edit_rule(&mut basic, 4, 39, &[]).is_none());
        assert!(basic.is_empty());
        let mut advanced = Compound::new();
        for (slot, key) in [
            (39, "match_all_effects"),
            (40, "match_duration"),
            (42, "match_amplifier"),
        ] {
            assert!(edit_rule(&mut advanced, 8, slot, &[0]).is_none());
            edit_rule(&mut advanced, 8, slot, &[]).unwrap();
            assert_eq!(advanced.get(key), Some(&Value::Byte(0)));
            edit_rule(&mut advanced, 8, slot, &[]).unwrap();
            assert_eq!(advanced.get(key), Some(&Value::Byte(1)));
        }
    }

    #[test]
    fn ghost_editor_cycles_only_the_selected_rule() {
        let potion = Value::Compound(Compound::from([(
            "id".into(),
            Value::String("minecraft:potion".into()),
        )]));
        let rule = Value::Compound(Compound::from([("potion".into(), potion)]));
        let mut settings = Compound::from([(
            "alchemy_rules".into(),
            Value::List(vec![rule.clone(), rule.clone()]),
        )]);
        assert!(edit_rule(&mut settings, 4, 5, b"not an empty cursor").is_none());
        for expected in [
            "always",
            "under_water",
            "on_fire",
            "falling",
            "mining",
            "sprinting",
            "hurt",
            "negative_effect",
            "never",
        ] {
            edit_rule(&mut settings, 4, 5, &[]).unwrap();
            let Value::List(entries) = settings.get("alchemy_rules").unwrap() else {
                panic!("rules")
            };
            assert_eq!(entries[0], rule);
            let Value::Compound(second) = &entries[1] else {
                panic!("second rule")
            };
            assert_eq!(filters::string(second, "condition", "never"), expected);
        }
        edit_rule(&mut settings, 4, 1, &[]).unwrap();
        assert_eq!(
            settings.get("alchemy_rules"),
            Some(&Value::List(vec![rule]))
        );
    }

    #[test]
    fn health_adjustment_only_updates_an_active_hurt_rule_and_stays_bounded() {
        let potion = Value::Compound(Compound::from([(
            "id".into(),
            Value::String("minecraft:potion".into()),
        )]));
        let rule = Value::Compound(Compound::from([
            ("potion".into(), potion),
            ("condition".into(), Value::String("hurt".into())),
            ("health_percent".into(), Value::Int(75)),
        ]));
        let mut settings = Compound::from([(
            "alchemy_rules".into(),
            Value::List(vec![rule.clone(), rule.clone()]),
        )]);
        assert!(edit_rule(&mut settings, 4, RAISE_HEALTH + 2, &[]).is_none());
        assert!(edit_rule(&mut settings, 4, RAISE_HEALTH + 1, b"cursor").is_none());
        for _ in 0..7 {
            edit_rule(&mut settings, 4, RAISE_HEALTH + 1, &[]).unwrap();
        }
        let Some(Value::List(entries)) = settings.get("alchemy_rules") else {
            panic!("rules")
        };
        let Value::Compound(raised) = &entries[1] else {
            panic!("second rule")
        };
        assert_eq!(entries[0], rule);
        assert_eq!(health_percent(raised), 100);
        assert!(!Condition::Hurt.matches(raised, 20.0, 20.0, |_| true));
        for _ in 0..21 {
            edit_rule(&mut settings, 4, LOWER_HEALTH + 1, &[]).unwrap();
        }
        let Some(Value::List(entries)) = settings.get("alchemy_rules") else {
            panic!("rules")
        };
        let Value::Compound(lowered) = &entries[1] else {
            panic!("second rule")
        };
        assert_eq!(entries[0], rule);
        assert_eq!(health_percent(lowered), 0);
        assert!(!Condition::Hurt.matches(lowered, 1.0, 20.0, |_| true));
    }

    #[test]
    fn supported_potions_default_to_the_first_effects_released_trigger() {
        use Condition::*;
        for (id, default) in [
            ("minecraft:water_breathing", UnderWater),
            ("minecraft:fire_resistance", OnFire),
            ("minecraft:slow_falling", Falling),
            ("minecraft:haste", Mining),
            ("minecraft:speed", Sprinting),
            ("minecraft:regeneration", Hurt),
            ("minecraft:night_vision", Always),
        ] {
            assert_eq!(Condition::for_effect(id), default);
        }
    }

    #[test]
    fn milk_samples_cannot_change_use_components_and_negative_rule_needs_a_harmful_effect() {
        let mut milk = Compound::from([
            ("id".into(), Value::String(MILK.into())),
            ("count".into(), Value::Int(1)),
        ]);
        let rule = Value::Compound(Compound::from([
            ("potion".into(), Value::Compound(milk.clone())),
            ("condition".into(), Value::String("negative_effect".into())),
        ]));
        assert!(is_milk(&milk));
        assert_eq!(
            allowed_sample(&rule, 20.0, 20.0, |condition| condition
                == Condition::NegativeEffect),
            Some(milk.clone())
        );
        assert!(allowed_sample(&rule, 20.0, 20.0, |_| false).is_none());
        milk.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:consumable".into(),
                Value::Compound(Compound::new()),
            )])),
        );
        assert!(!is_milk(&milk));
    }

    #[test]
    fn configured_samples_use_exact_components_and_strict_health_threshold() {
        let sample = Compound::from([
            ("id".into(), Value::String("minecraft:potion".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(Compound::from([(
                        "potion".into(),
                        Value::String("minecraft:swiftness".into()),
                    )])),
                )])),
            ),
        ]);
        let rule = Value::Compound(Compound::from([
            ("potion".into(), Value::Compound(sample.clone())),
            ("condition".into(), Value::String("hurt".into())),
            ("health_percent".into(), Value::Int(75)),
        ]));
        assert_eq!(
            allowed_sample(&rule, 14.0, 20.0, |_| false),
            Some(sample.clone())
        );
        assert!(allowed_sample(&rule, 15.0, 20.0, |_| false).is_none());
        assert!(allowed_sample(&rule, f32::NAN, 20.0, |_| false).is_none());
        let mut changed = sample;
        changed.remove("components");
        assert_ne!(allowed_sample(&rule, 14.0, 20.0, |_| false), Some(changed));
        assert_eq!(
            [slots(BASIC), slots(ADVANCED), slots("minecraft:potion")],
            [Some(4), Some(8), None]
        );
    }
}
