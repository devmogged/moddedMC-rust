//! Bounded placed-player Alchemy: an unspent timed lease until durable finish.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    effects,
    entities::{self, Entity},
    interaction, mobs, stacks,
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    blocks::storage,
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

struct Pending {
    target: i32,
    player_uuid: [u8; 16],
    incarnation: u64,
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

fn sample_kind(item: &Compound, raw: &[u8]) -> Option<&'static str> {
    if is_milk(item) {
        let native = interaction::require_durable_consumable()
            .ok()?
            .describe(raw)?;
        let remainder = decode_stack(&native.remainder)?;
        return (filters::item_id(&remainder) == Some("minecraft:bucket"))
            .then_some("negative_effect");
    }
    if filters::item_id(item) != Some("minecraft:potion") {
        return None;
    }
    let described = stacks::require_inspection().ok()?.potion_effects(raw)?;
    (!described.is_empty()
        && described.iter().all(|e| {
            e.duration > 1
                && !matches!(
                    e.id.as_str(),
                    "minecraft:instant_damage" | "minecraft:instant_health"
                )
        }))
    .then_some("never")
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
    if !matches!(count, 4 | 8) || slot >= count * 2 {
        return None;
    }
    let mut entries = match settings.get("alchemy_rules") {
        None => Vec::new(),
        Some(Value::List(entries)) if entries.len() <= count => entries.clone(),
        _ => return None,
    };
    entries.resize_with(count, || Value::Compound(Compound::new()));
    let index = slot % count;
    if slot < count {
        if cursor.is_empty() {
            entries[index] = Value::Compound(Compound::new());
        } else {
            let mut bottle = decode_stack(cursor)?;
            let condition = sample_kind(&bottle, cursor)?;
            bottle.insert("count".into(), Value::Int(1));
            // Keep an edited condition when the sample is unchanged. New milk
            // uses the released harmful-effect default; ordinary potions stay opt-in.
            let unchanged = matches!(&entries[index], Value::Compound(old) if old.get("potion") == Some(&Value::Compound(bottle.clone())));
            if !unchanged {
                entries[index] = Value::Compound(Compound::from([
                    ("potion".into(), Value::Compound(bottle)),
                    ("condition".into(), Value::String(condition.into())),
                    ("health_percent".into(), Value::Int(75)),
                ]));
            }
        }
    } else {
        if !cursor.is_empty() {
            return None;
        }
        let Value::Compound(rule) = &mut entries[index] else {
            return None;
        };
        filters::compound(rule, "potion")?;
        let next = match filters::string(rule, "condition", "never") {
            "never" => "always",
            "always" => "hurt",
            "hurt" => "negative_effect",
            _ => "never",
        };
        rule.insert("condition".into(), Value::String(next.into()));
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
            let label = match filters::string(rule, "condition", "never") {
                "always" => "Allow when effect is missing".to_owned(),
                "hurt" => format!(
                    "Health below {}%",
                    match rule.get("health_percent") {
                        Some(Value::Int(n)) => *n,
                        _ => 75,
                    }
                ),
                "negative_effect" => "When a harmful effect is active".to_owned(),
                _ => "Never apply".to_owned(),
            };
            out[index + count] = Some(crate::pages::control_stack("minecraft:clock", &label)?);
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

fn rule_matches(
    rule: &Value,
    bottle: &Compound,
    health: f32,
    max: f32,
    harmful: impl FnOnce() -> bool,
) -> bool {
    let Value::Compound(rule) = rule else {
        return false;
    };
    let Some(raw) = filters::compound(rule, "potion") else {
        return false;
    };
    let mut sample = raw.clone();
    crate::inventory::normalize(&mut sample);
    if &sample != bottle || !health.is_finite() || !max.is_finite() || health <= 0.0 || max <= 0.0 {
        return false;
    }
    match filters::string(rule, "condition", "never") {
        "always" => true,
        "negative_effect" => harmful(),
        "hurt" => {
            let Some(Value::Int(percent @ 1..=100)) = rule.get("health_percent") else {
                return false;
            };
            health / max < *percent as f32 / 100.0
        }
        _ => false,
    }
}

fn eligible(entity: Entity<'_>, pos: Pos) -> Option<([u8; 16], f32, f32)> {
    let player = entity.as_player()?;
    let point = player.position();
    let within = [point.x, point.y, point.z]
        .into_iter()
        .zip([pos.x, pos.y, pos.z])
        .all(|(p, b)| p >= f64::from(b) - RANGE && p < f64::from(b) + 1.0 + RANGE);
    let mobs = mobs::require().ok()?;
    if !within || !matches!(mobs.game_mode(entity)?, 0 | 2) {
        return None;
    }
    let (health, max) = mobs.health(entity)?;
    Some((mobs.uuid(entity)?, health, max))
}

fn should_drink(entity: Entity<'_>, bottle: &Compound, raw: &[u8]) -> Option<()> {
    if is_milk(bottle) {
        return sample_kind(bottle, raw).map(|_| ());
    }
    if filters::item_id(bottle) != Some("minecraft:potion") {
        return None;
    }
    let described = stacks::require_inspection().ok()?.potion_effects(raw)?;
    if described.is_empty()
        || described.iter().any(|e| {
            e.duration <= 1
                || matches!(
                    e.id.as_str(),
                    "minecraft:instant_damage" | "minecraft:instant_health"
                )
        })
    {
        return None;
    }
    let effects = effects::require().ok()?;
    described
        .iter()
        .any(|e| {
            effects
                .effect_instance(entity, &e.id)
                .is_none_or(|current| current.amplifier < e.amplifier)
        })
        .then_some(())
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let owns_upgrade = Container::load(world, pos).is_some_and(|c| {
        c.position == pos
            && c.inventory()
                .and_then(|inv| installed(&c, &inv))
                .is_some_and(|slots| slots.iter().flatten().any(is_alchemy))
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

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if ACTIVE.load(Ordering::Acquire)
                && let Ok(mut run) = RUNNING.lock()
            {
                if let Some(p) = run.get_mut(&world.id()) {
                    p.remove(&event.position);
                }
                ACTIVE.store(run.values().any(|p| !p.is_empty()), Ordering::Release);
            }
        } else if storage(event.state).is_some() || storage(event.previous).is_some() {
            changed(world, event.position);
        }
    }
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
        } else if let Some(prepared) = entities.players(world).into_iter().find_map(|id| {
            entities
                .with_entity(world, id, |entity| plan(world, pos, entity, now))
                .flatten()
        }) && let Ok(mut run) = RUNNING.lock()
            && let Some(entry) = run.get_mut(&world.id()).and_then(|p| p.get_mut(&pos))
        {
            entry.pending = Some(prepared);
        }
    }
}

fn plan(world: World<'_>, pos: Pos, entity: Entity<'_>, now: u64) -> Option<Pending> {
    let (player_uuid, health, max) = eligible(entity, pos)?;
    let container = Container::load(world, pos)?;
    if container.position != pos || crate::compression::blocks_fallback(&container.snapshot.nbt) {
        return None;
    }
    let inventory = container.inventory()?;
    let upgrades = installed(&container, &inventory)?;
    let native = interaction::require_durable_consumable().ok()?;
    for (upgrade_slot, upgrade) in upgrades
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| s.map(|s| (i, s)))
    {
        let Some(rules) = rules(&upgrade) else {
            continue;
        };
        for source_slot in inventory.occupied().map(|s| s as usize) {
            let Some((source_count, bottle, raw)) = inventory
                .preview(source_slot)
                .and_then(|(count, raw)| Some((count, decode_stack(&raw)?, raw)))
            else {
                continue;
            };
            if !rules
                .iter()
                .any(|rule| rule_matches(rule, &bottle, health, max, || has_harmful_effect(entity)))
                || should_drink(entity, &bottle, &raw).is_none()
            {
                continue;
            }
            let Some(use_time) = native
                .describe(&raw)
                .map(|use_| use_.ticks)
                .filter(|&ticks| (1..=200).contains(&ticks))
            else {
                continue;
            };
            return Some(Pending {
                target: entity.id(),
                player_uuid,
                incarnation: container.snapshot.incarnation,
                upgrade_slot,
                upgrade,
                source_slot,
                source_count,
                bottle,
                due: now.saturating_add(u64::from(use_time)),
            });
        }
    }
    None
}

fn finish(world: World<'_>, pos: Pos, entity: Entity<'_>, pending: Pending) -> Option<()> {
    let (player_uuid, health, max) = eligible(entity, pos)?;
    if player_uuid != pending.player_uuid {
        return None;
    }
    let container = Container::load(world, pos)?;
    if container.position != pos
        || container.snapshot.incarnation != pending.incarnation
        || crate::compression::blocks_fallback(&container.snapshot.nbt)
    {
        return None;
    }
    let inventory = container.inventory()?;
    let upgrades = installed(&container, &inventory)?;
    if upgrades.get(pending.upgrade_slot)?.as_ref()? != &pending.upgrade {
        return None;
    }
    let (count, raw) = inventory.preview(pending.source_slot)?;
    if count != pending.source_count {
        return None;
    }
    let bottle = decode_stack(&raw)?;
    if bottle != pending.bottle
        || !rules(&pending.upgrade)?
            .iter()
            .any(|rule| rule_matches(rule, &bottle, health, max, || has_harmful_effect(entity)))
    {
        return None;
    }
    should_drink(entity, &bottle, &raw)?;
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
        for expected in ["always", "hurt", "negative_effect", "never"] {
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
        assert!(rule_matches(&rule, &milk, 20.0, 20.0, || true));
        assert!(!rule_matches(&rule, &milk, 20.0, 20.0, || false));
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
        assert!(rule_matches(&rule, &sample, 14.0, 20.0, || false));
        assert!(!rule_matches(&rule, &sample, 15.0, 20.0, || false));
        assert!(!rule_matches(&rule, &sample, f32::NAN, 20.0, || false));
        let mut changed = sample;
        changed.remove("components");
        assert!(!rule_matches(&rule, &changed, 14.0, 20.0, || false));
        assert_eq!(
            [slots(BASIC), slots(ADVANCED), slots("minecraft:potion")],
            [Some(4), Some(8), None]
        );
    }
}
