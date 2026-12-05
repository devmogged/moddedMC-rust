//! Fabric CEI 2.5.4 Blaze Forger inventory calculations.
use crate::{effective_enchantments as registry, experience::get_experience_for_total_level};
use fastnbt::Value;
use moddedmc_api::enchantments::Entry;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::{self, ContentEvent, World},
    interaction::{BlockUseResult, UseBlock},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

type Tag = HashMap<String, Value>;
const NORMAL: &str = "create_enchantment_industry:enchanting_template";
const SUPER: &str = "create_enchantment_industry:super_enchanting_template";
const BOOK: &str = "minecraft:book";
const ENCHANTED_BOOK: &str = "minecraft:enchanted_book";
const STORED: &str = "minecraft:stored_enchantments";
const APPLIED: &str = "minecraft:enchantments";
const SLOTS: [&str; 4] = ["Input0", "Input1", "Output0", "Output1"];
const ACTIVE: &str = "ActiveForging";
const TIME: &str = "ProcessingTime";
const MODE: &str = "ForgingMode";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Merge,
    Apply,
    Extract,
}

pub(super) struct Result {
    pub primary: Tag,
    pub secondary: Option<Tag>,
    pub cost: i32,
    conflicting: bool,
    over_cap: bool,
}

fn id(stack: &Tag) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}
fn template(id: &str) -> bool {
    matches!(id, NORMAL | SUPER)
}
fn key(id: &str) -> &str {
    if template(id) || id == ENCHANTED_BOOK {
        STORED
    } else {
        APPLIED
    }
}
fn int(value: Option<&Value>) -> Option<i32> {
    match value? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}
fn components(stack: &Tag) -> Option<&Tag> {
    match stack.get("components")? {
        Value::Compound(c) => Some(c),
        _ => None,
    }
}
fn components_mut(stack: &mut Tag) -> Option<&mut Tag> {
    match stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    {
        Value::Compound(c) => Some(c),
        _ => None,
    }
}
fn enchants(stack: &Tag) -> Option<Tag> {
    let Some(value) = components(stack).and_then(|c| c.get(key(id(stack).unwrap_or("")))) else {
        return Some(Tag::new());
    };
    let Value::Compound(map) = value else {
        return None;
    };
    map.iter()
        .all(|(_, value)| int(Some(value)).is_some_and(|n| (1..=255).contains(&n)))
        .then(|| map.clone())
}
fn set_enchants(stack: &mut Tag, map: Tag) -> Option<()> {
    let item = id(stack)?.to_owned();
    let c = components_mut(stack)?;
    if map.is_empty() {
        c.remove(key(&item));
    } else {
        c.insert(key(&item).into(), Value::Compound(map));
    }
    if template(&item) {
        if c.contains_key(STORED) {
            c.insert(
                "minecraft:enchantment_glint_override".into(),
                Value::Byte(1),
            );
        } else {
            c.remove("minecraft:enchantment_glint_override");
        }
    }
    Some(())
}
fn ordered<'a>(map: &'a Tag, entries: &[Entry]) -> Vec<&'a String> {
    let mut ids: Vec<_> = map.keys().collect();
    // Native component compounds do not preserve the Java map iteration order.
    // Registry order is exact for extraction and deterministic for application.
    ids.sort_by_key(|id| {
        entries
            .iter()
            .position(|entry| &entry.id == *id)
            .unwrap_or(usize::MAX)
    });
    ids
}
fn level_cost(anvil: i32, level: i32, multiplier: f32) -> i32 {
    let raw = (anvil / 2).max(1) * level.max(1);
    ((f64::from(raw as f32 * multiplier) + 0.5).floor() as i32).max(1)
}
fn conflict(a: &Entry, b: &Entry) -> bool {
    a.id != b.id && (a.exclusive.contains(&b.id) || b.exclusive.contains(&a.id))
}
fn repair_penalty(primary: &mut Tag, secondary: Option<&Tag>) -> Option<()> {
    let cost =
        |s: &Tag| int(components(s).and_then(|c| c.get("minecraft:repair_cost"))).unwrap_or(0);
    let penalty = cost(primary)
        .max(secondary.map_or(0, cost))
        .saturating_mul(2)
        .saturating_add(1);
    components_mut(primary)?.insert("minecraft:repair_cost".into(), Value::Int(penalty));
    Some(())
}

/// Calculates one result from two immutable single-item inputs. `max_damage`
/// comes from the effective stack component; zero means not damageable.
pub(super) fn calculate(
    first: &Tag,
    second: &Tag,
    mode: Mode,
    special: bool,
    cursed: bool,
    max_damage: i32,
) -> Option<Result> {
    calculate_with_settings(
        first,
        second,
        mode,
        special,
        cursed,
        max_damage,
        crate::processing_config::settings(),
    )
}

fn calculate_with_settings(
    first: &Tag,
    second: &Tag,
    mode: Mode,
    special: bool,
    cursed: bool,
    max_damage: i32,
    settings: crate::processing_config::Settings,
) -> Option<Result> {
    let a = id(first)?;
    let entries = registry::for_item(
        if mode == Mode::Extract || template(a) || a == ENCHANTED_BOOK {
            BOOK
        } else {
            a
        },
    )?;
    calculate_with_registry(
        first, second, mode, special, cursed, max_damage, settings, &entries,
    )
}

#[allow(clippy::too_many_arguments)]
fn calculate_with_registry(
    first: &Tag,
    second: &Tag,
    mode: Mode,
    special: bool,
    cursed: bool,
    max_damage: i32,
    settings: crate::processing_config::Settings,
    entries: &[Entry],
) -> Option<Result> {
    let a = id(first)?;
    let b = id(second)?;
    if [a, b]
        .into_iter()
        .any(|id| template(id) && (id == SUPER) != special)
    {
        return None;
    }
    let mut left = enchants(first)?;
    let right = enchants(second)?;
    if left
        .keys()
        .chain(right.keys())
        .any(|id| registry::get(entries, id).is_none())
    {
        return None;
    }
    let mut primary = first.clone();
    let mut secondary = None;
    let mut levels = 0i32;
    let mut conflicting = false;
    let mut over_cap = false;
    let multiplier = settings.forger_multiplier(special, mode);
    let rules = crate::data_maps::processing_rules()?;
    match mode {
        Mode::Extract => {
            if !template(b) || !right.is_empty() {
                return None;
            }
            let chosen = ordered(&left, entries)
                .into_iter()
                .find(|id| {
                    special || registry::get(entries, id).is_some_and(|entry| !entry.curse())
                })?
                .clone();
            let metadata = registry::get(entries, &chosen)?.metadata;
            let (cap, anvil) = (metadata.max_level, metadata.anvil_cost);
            let level = int(left.remove(&chosen).as_ref())?;
            let extended = if settings.extract_extension {
                rules.extension(&chosen, true, settings.default_extension(true))
            } else {
                0
            };
            let level = if special {
                level
            } else {
                level.min(cap.saturating_add(extended).min(255))
            };
            levels = level_cost(
                anvil,
                level,
                rules.forger_multiplier(&chosen, special, mode, multiplier),
            );
            if a == ENCHANTED_BOOK && left.is_empty() {
                primary = HashMap::from([
                    ("id".into(), Value::String(BOOK.into())),
                    ("count".into(), Value::Int(1)),
                ]);
            } else {
                set_enchants(&mut primary, left)?;
            }
            let mut output = second.clone();
            set_enchants(&mut output, Tag::from([(chosen, Value::Int(level))]))?;
            secondary = Some(output);
        }
        Mode::Merge | Mode::Apply => {
            let mut changed = false;
            let book = mode == Mode::Apply && a == BOOK && template(b);
            if mode == Mode::Merge {
                if a != b || (template(a) && (left.is_empty() || right.is_empty())) {
                    return None;
                }
                if max_damage > 0 {
                    let damage = |s: &Tag| {
                        int(components(s).and_then(|c| c.get("minecraft:damage"))).unwrap_or(0)
                    };
                    let before = damage(first);
                    let repaired =
                        (before - (max_damage - damage(second)) - max_damage * 12 / 100).max(0);
                    if repaired < before {
                        components_mut(&mut primary)?
                            .insert("minecraft:damage".into(), Value::Int(repaired));
                        levels = levels.wrapping_add(settings.repair_cost);
                        changed = true;
                    }
                }
            } else if right.is_empty()
                || template(a)
                || (!template(b) && b != ENCHANTED_BOOK)
                || (a == BOOK && !book)
            {
                return None;
            }
            if book {
                primary = HashMap::from([
                    ("id".into(), Value::String(ENCHANTED_BOOK.into())),
                    ("count".into(), Value::Int(1)),
                ]);
                left.clear();
            }
            for enchant in ordered(&right, entries) {
                let entry = registry::get(entries, enchant)?;
                let (cap, anvil) = (entry.metadata.max_level, entry.metadata.anvil_cost);
                let incoming = int(right.get(enchant))?;
                if !book && !template(a) && a != ENCHANTED_BOOK && !entry.supported() {
                    continue;
                }
                let conflicts = left
                    .keys()
                    .filter(|other| {
                        registry::get(entries, other).is_some_and(|other| conflict(entry, other))
                    })
                    .count() as i32;
                if conflicts > 0 && !(special && settings.ignore_compatibility) {
                    continue;
                }
                conflicting |= conflicts > 0;
                let old = int(left.get(enchant)).unwrap_or(0);
                let extension = if special {
                    rules
                        .extension(enchant, true, settings.default_extension(true))
                        .min((255 - cap).max(0))
                } else {
                    0
                };
                let proposed = if book {
                    incoming
                } else {
                    (if old == incoming {
                        incoming + 1
                    } else {
                        old.max(incoming)
                    })
                    .min(cap + extension)
                };
                if proposed <= old {
                    continue;
                }
                over_cap |= !book && proposed > cap;
                left.insert(enchant.clone(), Value::Int(proposed));
                changed = true;
                levels = levels
                    .wrapping_add(conflicts.wrapping_mul(settings.conflict_cost))
                    .wrapping_add(level_cost(
                        anvil,
                        proposed,
                        rules.forger_multiplier(enchant, special, mode, multiplier),
                    ));
            }
            if !changed {
                return None;
            }
            set_enchants(&mut primary, left)?;
        }
    }
    if cursed {
        repair_penalty(&mut primary, secondary.as_ref())?;
    }
    let cost = get_experience_for_total_level(levels);
    (cost >= 0).then_some(Result {
        primary,
        secondary,
        cost,
        conflicting,
        over_cap,
    })
}

fn compound(value: Option<&Value>) -> Option<&Tag> {
    match value? {
        Value::Compound(tag) => Some(tag),
        _ => None,
    }
}
fn mode(data: &Tag) -> Mode {
    match int(data.get(MODE)) {
        Some(1) => Mode::Apply,
        Some(2) => Mode::Extract,
        _ => Mode::Merge,
    }
}
pub(super) fn completion_flags(data: &Tag) -> (bool, bool) {
    let Some(active) = compound(data.get(ACTIVE)) else {
        return (false, false);
    };
    let special = active.get("Special") == Some(&Value::Byte(1));
    (
        special && active.get("Conflicting") == Some(&Value::Byte(1)),
        special && active.get("OverCap") == Some(&Value::Byte(1)),
    )
}
pub(super) fn award_completion(world: World<'_>, data: &Tag, flags: (bool, bool)) {
    let criterion = match mode(data) {
        Mode::Merge => crate::advancements::FUSION,
        Mode::Apply => crate::advancements::CASTING,
        Mode::Extract => crate::advancements::UNBINDING,
    };
    crate::advancements::fire_owner(world, data, criterion);
    if flags.0 {
        crate::advancements::fire_owner(world, data, crate::advancements::PARADOX);
    }
    if flags.1 {
        crate::advancements::fire_owner(world, data, crate::advancements::TRANSCENDENT);
    }
}
fn cancel(data: &mut Tag) {
    data.remove(ACTIVE);
    data.insert(TIME.into(), Value::Int(-1));
}
fn inputs_ready(data: &Tag) -> bool {
    SLOTS[..2]
        .iter()
        .all(|key| compound(data.get(*key)).is_some())
        && SLOTS[2..].iter().all(|key| !data.contains_key(*key))
}

fn matching_template(item: &Tag, special: bool) -> bool {
    id(item) == Some(if special { SUPER } else { NORMAL })
}

fn has_enchantments(item: &Tag) -> bool {
    components(item)
        .and_then(|c| compound(c.get(key(id(item).unwrap_or("")))))
        .is_some_and(|map| !map.is_empty())
}

fn blank_template(item: &Tag) -> bool {
    id(item).is_some_and(template) && !has_enchantments(item)
}

fn expected_input(mode: Mode, slot: usize, item: &Tag, special: bool) -> bool {
    let Some(item_id) = id(item) else {
        return false;
    };
    if !int(item.get("count")).is_some_and(|n| n > 0) {
        return false;
    }
    match (mode, slot) {
        (Mode::Merge, 0 | 1) => !blank_template(item),
        (Mode::Apply, 0) => !template(item_id) && item_id != ENCHANTED_BOOK,
        (Mode::Apply, 1) => {
            (matching_template(item, special) || item_id == ENCHANTED_BOOK)
                && has_enchantments(item)
        }
        (Mode::Extract, 0) => !blank_template(item) && has_enchantments(item),
        (Mode::Extract, 1) => matching_template(item, special) && !has_enchantments(item),
        _ => false,
    }
}

/// Idle wrong-slot items and complete invalid pairs are recoverable. An
/// incomplete valid pair or a valid pair waiting for XP is not recoverable.
fn recoverable(data: &Tag, slot: usize, special: bool) -> bool {
    if data.contains_key(ACTIVE)
        || int(data.get(TIME)).unwrap_or(-1) >= 0
        || SLOTS[2..].iter().any(|key| data.contains_key(*key))
    {
        return false;
    }
    let Some(item) = compound(data.get(SLOTS[slot])) else {
        return false;
    };
    let mode = mode(data);
    if !expected_input(mode, slot, item, special) {
        return true;
    }
    let (Some(first), Some(second)) = (compound(data.get(SLOTS[0])), compound(data.get(SLOTS[1])))
    else {
        return false;
    };
    let max_damage = if mode == Mode::Merge {
        effective_max_damage(first)
    } else {
        0
    };
    calculate(first, second, mode, special, false, max_damage).is_none()
}

pub(super) fn automation_insert(data: &mut Tag, mut item: Tag, special: bool) -> bool {
    if id(&item).is_none()
        || !int(item.get("count")).is_some_and(|n| n > 0)
        || data.contains_key(ACTIVE)
        || SLOTS[2..].iter().any(|key| data.contains_key(*key))
        || (0..2).any(|slot| recoverable(data, slot, special))
    {
        return false;
    }
    let slot = match mode(data) {
        // The release accepts any item in the first empty merge slot;
        // a wrong/blank template is subsequently recoverable.
        Mode::Merge => (0..2).find(|&slot| !data.contains_key(SLOTS[slot])),
        mode => [1, 0]
            .into_iter()
            .find(|&slot| expected_input(mode, slot, &item, special))
            .filter(|&slot| !data.contains_key(SLOTS[slot])),
    };
    let Some(slot) = slot else {
        return false;
    };
    item.insert("count".into(), Value::Int(1));
    data.insert(SLOTS[slot].into(), Value::Compound(item));
    cancel(data);
    true
}

/// Fabric arm transaction extraction visits secondary output, primary
/// output, then recoverable secondary and primary input, in that order.
pub(super) fn automation_extract(data: &mut Tag, special: bool) -> Option<Tag> {
    let slot = [3, 2, 1, 0].into_iter().find(|&slot| {
        compound(data.get(SLOTS[slot]))
            .is_some_and(|item| int(item.get("count")) == Some(1) && id(item).is_some())
            && (slot >= 2 || recoverable(data, slot, special))
    })?;
    let item = compound(data.get(SLOTS[slot]))?.clone();
    data.remove(SLOTS[slot]);
    if slot < 2 {
        cancel(data);
    }
    Some(item)
}
pub(super) fn needs_lightning_check(data: &Tag) -> bool {
    inputs_ready(data) && !data.contains_key(ACTIVE)
}

fn effective_max_damage(stack: &Tag) -> i32 {
    let value = (|| {
        let bytes = fastnbt::to_bytes(stack).ok()?;
        let data = moddedmc_api::stacks::require()
            .ok()?
            .component(&bytes, "minecraft:max_damage")?;
        let value: Tag = fastnbt::from_bytes(&data).ok()?;
        int(value.get("value"))
    })();
    value.unwrap_or(0).max(0)
}

pub(super) fn tick(
    data: &mut Tag,
    amounts: &mut [u32; 2],
    heat: usize,
    creative: bool,
    blocked: bool,
) -> crate::blaze_cues::TickOutcome {
    use crate::blaze_cues::TickOutcome::*;
    if let Some(active) = compound(data.get(ACTIVE)).cloned() {
        if !inputs_ready(data)
            || SLOTS[..2]
                .iter()
                .any(|key| data.get(*key) != active.get(*key))
        {
            cancel(data);
            return Changed;
        }
        let tank = match active.get("Special") {
            Some(Value::Byte(0)) => 0,
            Some(Value::Byte(1)) => 1,
            _ => return Idle,
        };
        let strike = match active.get("StrikeLightning") {
            // Pre-lightning Forger snapshots only supported covered operations.
            // Preserve their completion after upgrading the mod.
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return Idle,
        };
        let Some(cost) = int(active.get("Cost")).and_then(|n| u32::try_from(n).ok()) else {
            return Idle;
        };
        let unlimited = creative
            && if tank == 1 {
                heat == 3
            } else {
                heat == 2 || (heat == 3 && data.get("CreativeNormal") == Some(&Value::Byte(1)))
            };
        if !unlimited && amounts[tank] < cost {
            return Idle;
        }
        let time = int(data.get(TIME)).unwrap_or(-1);
        if time > 0 {
            data.insert(TIME.into(), Value::Int(time - 1));
            return Changed;
        }
        let Some(primary) = active
            .get(SLOTS[2])
            .cloned()
            .filter(|v| matches!(v, Value::Compound(_)))
        else {
            return Idle;
        };
        if !unlimited {
            amounts[tank] -= cost;
        }
        data.remove(SLOTS[0]);
        data.remove(SLOTS[1]);
        data.insert(SLOTS[2].into(), primary);
        if let Some(secondary) = active.get(SLOTS[3]).cloned() {
            data.insert(SLOTS[3].into(), secondary);
        }
        cancel(data);
        return if strike { Strike } else { Completed };
    }
    if !inputs_ready(data) {
        return Idle;
    }
    let special = heat == 3;
    let first = compound(data.get(SLOTS[0])).unwrap();
    let second = compound(data.get(SLOTS[1])).unwrap();
    let mode = mode(data);
    let max_damage = if mode == Mode::Merge {
        effective_max_damage(first)
    } else {
        0
    };
    let Some(result) = calculate(first, second, mode, special, special && blocked, max_damage)
    else {
        return Idle;
    };
    if !(creative && (heat == 2 || special)) && amounts[usize::from(special)] < result.cost as u32 {
        return Idle;
    }
    let mut active = Tag::from([
        (SLOTS[0].into(), Value::Compound(first.clone())),
        (SLOTS[1].into(), Value::Compound(second.clone())),
        (SLOTS[2].into(), Value::Compound(result.primary)),
        ("Cost".into(), Value::Int(result.cost)),
        ("Special".into(), Value::Byte(i8::from(special))),
        (
            "Conflicting".into(),
            Value::Byte(i8::from(result.conflicting)),
        ),
        ("OverCap".into(), Value::Byte(i8::from(result.over_cap))),
        (
            "StrikeLightning".into(),
            Value::Byte(i8::from(special && !blocked)),
        ),
    ]);
    if let Some(secondary) = result.secondary {
        active.insert(SLOTS[3].into(), Value::Compound(secondary));
    }
    data.insert(ACTIVE.into(), Value::Compound(active));
    data.insert(TIME.into(), Value::Int(200));
    Changed
}

const PREFIX: &str = "create_enchantment_industry:forger_mode/";
struct Session {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    mode: Mode,
    expires: u64,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, value)) = action
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('/'))
        .and_then(|(n, v)| Some((n.parse::<u64>().ok()?, v.parse::<i32>().ok()?)))
    else {
        return;
    };
    if !(0..=2).contains(&value) {
        return;
    }
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    let _ = player.with_entity_context(|world, entity| {
        if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
            return false;
        }
        let p = player.position();
        if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
            + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
            + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
            > 64.
        {
            return false;
        }
        let Some(old) = world.entity_snapshot(session.pos).filter(|s| {
            s.incarnation == session.incarnation && crate::blaze_fuel::is_forger(s.state)
        }) else {
            return false;
        };
        let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
            return false;
        };
        if mode(&data) != session.mode {
            return false;
        }
        if int(data.get(MODE)).unwrap_or(0) == value {
            return true;
        }
        data.insert(MODE.into(), Value::Int(value));
        cancel(&mut data);
        fastnbt::to_bytes(&data).is_ok_and(|bytes| world.compare_entity(session.pos, &old, &bytes))
    });
}

pub(super) fn interact(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(entity) = ctx.player.filter(|p| p.may_build()) else {
        return BlockUseResult::Pass;
    };
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let Some(old) = ctx
        .world
        .entity_snapshot(ctx.position)
        .filter(|s| s.state == ctx.state)
    else {
        return BlockUseResult::Fail;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return BlockUseResult::Fail;
    };
    if ctx.stack.count() == 0
        && !ctx.sneaking
        && crate::blaze_enchanting::plate_hit(ctx.face, ctx.hit)
    {
        let (Some(player), Some(dimension)) = (entity.as_player(), ctx.world.dimension_id()) else {
            return BlockUseResult::Fail;
        };
        let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
        let session = Session {
            nonce,
            dimension: dimension.into(),
            pos: ctx.position,
            incarnation: old.incarnation,
            mode: mode(&data),
            expires: moddedmc_api::tick_count().saturating_add(1200),
        };
        {
            let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
            sessions.retain(|_, s| s.expires > moddedmc_api::tick_count());
            sessions.insert(player.name().into(), session);
        }
        player.show_menu(&Menu {
            title: "Blaze Forger".into(),
            body: "Select the forging mode.".into(),
            buttons: ["Merge", "Apply", "Extract"]
                .into_iter()
                .enumerate()
                .map(|(i, label)| MenuButton {
                    label: label.into(),
                    tooltip: String::new(),
                    action: format!("{PREFIX}{nonce}/{i}"),
                })
                .collect(),
        });
        return BlockUseResult::Success;
    }
    let Some(slot) = entity.player_selected_slot() else {
        return BlockUseResult::Fail;
    };
    let before = match entity.player_inventory_stack(slot) {
        Some(bytes) => bytes,
        None if ctx.stack.count() == 0 => Vec::new(),
        None => return BlockUseResult::Fail,
    };
    let after = if ctx.stack.count() == 0 {
        if !before.is_empty()
            && fastnbt::from_bytes::<Tag>(&before)
                .ok()
                .and_then(|s| int(s.get("count")))
                .is_some_and(|n| n > 0)
        {
            return BlockUseResult::Fail;
        }
        let Some(key) = SLOTS.iter().rev().find(|key| data.contains_key(**key)) else {
            return BlockUseResult::Pass;
        };
        let Some(Value::Compound(item)) = data.remove(*key) else {
            return BlockUseResult::Fail;
        };
        if SLOTS[..2].contains(key) {
            cancel(&mut data);
        }
        let Ok(bytes) = fastnbt::to_bytes(&item) else {
            return BlockUseResult::Fail;
        };
        bytes
    } else {
        if SLOTS[2..].iter().any(|key| data.contains_key(*key)) {
            return BlockUseResult::Pass;
        }
        let Ok(mut item) = fastnbt::from_bytes::<Tag>(&before) else {
            return BlockUseResult::Pass;
        };
        if matches!(
            id(&item),
            Some("create:wrench" | "create:mechanical_arm" | "create:clipboard")
        ) {
            return BlockUseResult::Pass;
        }
        let Some(mut count) = int(item.get("count")).filter(|n| *n > 0) else {
            return BlockUseResult::Pass;
        };
        let mut inserted = false;
        for key in &SLOTS[..2] {
            if count > 0 && !data.contains_key(*key) {
                item.insert("count".into(), Value::Int(1));
                data.insert((*key).into(), Value::Compound(item.clone()));
                count -= 1;
                inserted = true;
            }
        }
        if !inserted {
            return BlockUseResult::Pass;
        }
        cancel(&mut data);
        if count == 0 {
            Vec::new()
        } else {
            item.insert("count".into(), Value::Int(count));
            let Ok(bytes) = fastnbt::to_bytes(&item) else {
                return BlockUseResult::Fail;
            };
            bytes
        }
    };
    if crate::blaze_enchanting::transfer(ctx, &old, &data, slot, &before, &after) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if !crate::blaze_fuel::is_forger(event.previous)
        || crate::blaze_fuel::is_forger(event.state)
        || matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        )
    {
        return;
    }
    let Some(data) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Tag>(&bytes).ok())
    else {
        return;
    };
    for key in SLOTS {
        if let Some(bytes) = compound(data.get(key))
            .filter(|s| int(s.get("count")).is_some_and(|n| n > 0))
            .and_then(|s| fastnbt::to_bytes(s).ok())
        {
            crate::drain_processing::queue_drop(world, event.position, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stack(item: &str, values: &[(&str, i32)]) -> Tag {
        let mut stack = Tag::from([
            ("id".into(), Value::String(item.into())),
            ("count".into(), Value::Int(1)),
        ]);
        set_enchants(
            &mut stack,
            values
                .iter()
                .map(|(k, v)| (format!("minecraft:{k}"), Value::Int(*v)))
                .collect(),
        )
        .unwrap();
        stack
    }
    #[test]
    fn extraction_selects_registry_order_skips_curses_and_caps_ordinary() {
        let input = stack(
            "minecraft:diamond_pickaxe",
            &[("vanishing_curse", 1), ("unbreaking", 3), ("efficiency", 6)],
        );
        let result =
            calculate(&input, &stack(NORMAL, &[]), Mode::Extract, false, false, 0).unwrap();
        assert_eq!(result.cost, 55);
        assert_eq!(
            enchants(&result.secondary.unwrap()).unwrap()["minecraft:efficiency"],
            Value::Int(5)
        );
        assert!(
            !enchants(&result.primary)
                .unwrap()
                .contains_key("minecraft:efficiency")
        );
        assert!(
            calculate(
                &stack(ENCHANTED_BOOK, &[("vanishing_curse", 1)]),
                &stack(NORMAL, &[]),
                Mode::Extract,
                false,
                false,
                0
            )
            .is_none()
        );
    }
    #[test]
    fn apply_merges_equal_levels_and_rejects_conflicts() {
        let input = stack(
            "minecraft:diamond_pickaxe",
            &[("efficiency", 4), ("silk_touch", 1)],
        );
        let result = calculate(
            &input,
            &stack(NORMAL, &[("efficiency", 4), ("fortune", 3)]),
            Mode::Apply,
            false,
            false,
            0,
        )
        .unwrap();
        assert_eq!(result.cost, 55);
        let result = enchants(&result.primary).unwrap();
        assert_eq!(result["minecraft:efficiency"], Value::Int(5));
        assert!(!result.contains_key("minecraft:fortune"));
        assert!(
            calculate(
                &input,
                &stack(SUPER, &[("efficiency", 4)]),
                Mode::Apply,
                false,
                false,
                0
            )
            .is_none()
        );
    }
    #[test]
    fn special_apply_flags_only_new_overcap_and_accepted_conflicts() {
        let input = stack(
            "minecraft:diamond_pickaxe",
            &[("efficiency", 5), ("silk_touch", 1)],
        );
        let result = calculate(
            &input,
            &stack(SUPER, &[("efficiency", 5), ("fortune", 3)]),
            Mode::Apply,
            true,
            false,
            0,
        )
        .unwrap();
        assert!(result.conflicting && result.over_cap);
        let output = enchants(&result.primary).unwrap();
        assert_eq!(output["minecraft:efficiency"], Value::Int(6));
        assert_eq!(output["minecraft:fortune"], Value::Int(3));
        assert_eq!(output["minecraft:silk_touch"], Value::Int(1));
        let ordinary = calculate(
            &input,
            &stack(NORMAL, &[("unbreaking", 2), ("fortune", 3)]),
            Mode::Apply,
            false,
            false,
            0,
        )
        .unwrap();
        assert!(!ordinary.conflicting && !ordinary.over_cap);
        assert!(
            !enchants(&ordinary.primary)
                .unwrap()
                .contains_key("minecraft:fortune")
        );
    }

    #[test]
    fn saved_forger_completion_flags_require_special_operation() {
        let mut active = Tag::from([
            ("Special".into(), Value::Byte(1)),
            ("Conflicting".into(), Value::Byte(1)),
            ("OverCap".into(), Value::Byte(1)),
        ]);
        let frozen = Tag::from([(ACTIVE.into(), Value::Compound(active.clone()))]);
        let persisted: Tag = fastnbt::from_bytes(&fastnbt::to_bytes(&frozen).unwrap()).unwrap();
        assert_eq!(completion_flags(&persisted), (true, true));
        active.insert("Special".into(), Value::Byte(0));
        assert_eq!(
            completion_flags(&Tag::from([(ACTIVE.into(), Value::Compound(active))])),
            (false, false)
        );
        assert_eq!(completion_flags(&Tag::new()), (false, false));
    }

    #[test]
    fn merge_repair_uses_twelve_percent_bonus_and_two_levels() {
        let mut first = stack("minecraft:diamond_pickaxe", &[]);
        let mut second = first.clone();
        components_mut(&mut first)
            .unwrap()
            .insert("minecraft:damage".into(), Value::Int(900));
        components_mut(&mut second)
            .unwrap()
            .insert("minecraft:damage".into(), Value::Int(900));
        let result = calculate(&first, &second, Mode::Merge, false, false, 1000).unwrap();
        assert_eq!(result.cost, 16);
        assert_eq!(
            components(&result.primary).unwrap()["minecraft:damage"],
            Value::Int(680)
        );
    }

    #[test]
    fn pre_lightning_forger_snapshot_completes_with_zero_configured_cost() {
        let first = stack("minecraft:diamond_pickaxe", &[("efficiency", 4)]);
        let second = stack(NORMAL, &[("efficiency", 4)]);
        let output = stack("minecraft:diamond_pickaxe", &[("efficiency", 5)]);
        let active = Tag::from([
            (SLOTS[0].into(), Value::Compound(first.clone())),
            (SLOTS[1].into(), Value::Compound(second.clone())),
            (SLOTS[2].into(), Value::Compound(output.clone())),
            ("Cost".into(), Value::Int(0)),
            ("Special".into(), Value::Byte(0)),
        ]);
        let mut data = Tag::from([
            (SLOTS[0].into(), Value::Compound(first)),
            (SLOTS[1].into(), Value::Compound(second)),
            (ACTIVE.into(), Value::Compound(active)),
            (TIME.into(), Value::Int(0)),
        ]);
        let mut amounts = [100, 0];
        assert_eq!(
            tick(&mut data, &mut amounts, 1, false, false),
            crate::blaze_cues::TickOutcome::Completed
        );
        assert_eq!(data.get(SLOTS[2]), Some(&Value::Compound(output)));
        assert!(!data.contains_key(ACTIVE));
        assert_eq!(amounts, [100, 0]);
    }

    #[test]
    fn effective_registry_drives_curse_support_cap_and_price() {
        use moddedmc_api::abi::{ENCHANTMENT_CURSE, ENCHANTMENT_SUPPORTED};
        let mut entries =
            crate::legacy_enchantments::test_registry("minecraft:diamond_pickaxe").to_vec();
        let custom = entries
            .iter_mut()
            .find(|e| e.id == "minecraft:efficiency")
            .unwrap();
        custom.id = "custom:precision".into();
        custom.metadata.max_level = 3;
        custom.metadata.anvil_cost = 4;
        custom.metadata.flags = ENCHANTMENT_SUPPORTED;
        let mut source = stack("minecraft:diamond_pickaxe", &[]);
        set_enchants(
            &mut source,
            Tag::from([("custom:precision".into(), Value::Int(3))]),
        )
        .unwrap();
        let result = calculate_with_registry(
            &source,
            &stack(NORMAL, &[]),
            Mode::Extract,
            false,
            false,
            0,
            Default::default(),
            &entries,
        )
        .unwrap();
        assert_eq!(result.cost, get_experience_for_total_level(6));
        assert_eq!(
            enchants(&result.secondary.unwrap()).unwrap()["custom:precision"],
            Value::Int(3)
        );
        let custom = entries
            .iter_mut()
            .find(|e| e.id == "custom:precision")
            .unwrap();
        custom.metadata.flags |= ENCHANTMENT_CURSE;
        assert!(
            calculate_with_registry(
                &source,
                &stack(NORMAL, &[]),
                Mode::Extract,
                false,
                false,
                0,
                Default::default(),
                &entries
            )
            .is_none()
        );
        assert!(
            calculate_with_registry(
                &source,
                &stack(SUPER, &[]),
                Mode::Extract,
                true,
                false,
                0,
                Default::default(),
                &entries
            )
            .is_some()
        );
        let mut addition = stack(NORMAL, &[]);
        set_enchants(
            &mut addition,
            Tag::from([("custom:precision".into(), Value::Int(4))]),
        )
        .unwrap();
        let blank = stack("minecraft:diamond_pickaxe", &[]);
        let result = calculate_with_registry(
            &blank,
            &addition,
            Mode::Apply,
            false,
            false,
            0,
            Default::default(),
            &entries,
        )
        .unwrap();
        assert_eq!(
            enchants(&result.primary).unwrap()["custom:precision"],
            Value::Int(3)
        );
        entries
            .iter_mut()
            .find(|e| e.id == "custom:precision")
            .unwrap()
            .metadata
            .flags &= !ENCHANTMENT_SUPPORTED;
        assert!(
            calculate_with_registry(
                &blank,
                &addition,
                Mode::Apply,
                false,
                false,
                0,
                Default::default(),
                &entries
            )
            .is_none()
        );
    }
}
