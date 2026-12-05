//! Direct enchanting and template processing using the released
//! active-operation snapshot and completion-only XP debit.
use crate::{effective_enchantments, enchanting, modern_registry};
use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::{self, ContentEvent, EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

type Tag = HashMap<String, Value>;
const HELD: &str = "HeldItem";
const ACTIVE: &str = "ActiveEnchanting";
const TIME: &str = "ProcessingTime";
const TEMPLATE: &str = "EnchantingTemplate";
const LEVEL: &str = "EnchantingLevel";
const NORMAL_TEMPLATE: &str = "create_enchantment_industry:enchanting_template";
const SUPER_TEMPLATE: &str = "create_enchantment_industry:super_enchanting_template";
const STORED: &str = "minecraft:stored_enchantments";
const APPLIED: &str = "minecraft:enchantments";

fn compound(v: Option<&Value>) -> Option<&Tag> {
    if let Some(Value::Compound(tag)) = v {
        Some(tag)
    } else {
        None
    }
}
fn id(stack: &Tag) -> Option<&str> {
    if let Some(Value::String(id)) = stack.get("id") {
        Some(id)
    } else {
        None
    }
}
pub(super) fn award_completion(world: World<'_>, data: &Tag, special: bool) {
    let Some(stack) = compound(data.get(HELD)) else {
        return;
    };
    let criterion = if matches!(id(stack), Some(NORMAL_TEMPLATE | SUPER_TEMPLATE)) {
        crate::advancements::SIGIL
    } else {
        crate::advancements::ENCHANT
    };
    crate::advancements::fire_owner(world, data, criterion);
    if special && has_treasure(stack) {
        crate::advancements::fire_owner(world, data, crate::advancements::PROBABILITY);
    }
}

fn has_treasure(stack: &Tag) -> bool {
    let Some(entries) = effective_enchantments::entries() else {
        return false;
    };
    has_treasure_in(stack, &entries)
}

fn has_treasure_in(stack: &Tag, entries: &[moddedmc_api::enchantments::Entry]) -> bool {
    let key = if matches!(
        id(stack),
        Some(NORMAL_TEMPLATE | SUPER_TEMPLATE | "minecraft:enchanted_book")
    ) {
        STORED
    } else {
        APPLIED
    };
    compound(compound(stack.get("components")).and_then(|c| c.get(key))).is_some_and(|map| {
        map.keys().any(|id| {
            effective_enchantments::get(entries, id).is_some_and(|entry| entry.treasure())
        })
    })
}
fn int(data: &Tag, key: &str) -> Option<i32> {
    if let Some(Value::Int(n)) = data.get(key) {
        Some(*n)
    } else {
        None
    }
}
fn has_enchants(stack: &Tag, key: &str) -> bool {
    compound(compound(stack.get("components")).and_then(|c| c.get(key)))
        .is_some_and(|c| !c.is_empty())
}
fn max_level(special: bool) -> i32 {
    crate::processing_config::settings().max_level(special)
}
fn level(data: &Tag) -> i32 {
    int(data, LEVEL).unwrap_or(0).clamp(0, max_level(true))
}
fn blank_enchantability(stack: &Tag) -> Option<i32> {
    if has_enchants(stack, APPLIED) || has_enchants(stack, STORED) {
        return None;
    }
    effective_enchantments::stack_enchantability(stack).filter(|n| *n > 0)
}
fn is_blank(stack: &Tag) -> bool {
    blank_enchantability(stack).is_some()
}
fn template(data: &Tag) -> Option<&Tag> {
    compound(data.get(TEMPLATE)).filter(|s| id(s).is_some())
}
fn candidate_pool(data: &Tag, item: &Tag, special: bool) -> Option<modern_registry::Pool> {
    let target = if let Some(template) = template(data) {
        if id(item)?
            != if special {
                SUPER_TEMPLATE
            } else {
                NORMAL_TEMPLATE
            }
            || has_enchants(item, STORED)
        {
            return None;
        }
        template
    } else {
        item
    };
    modern_registry::for_item(id(target)?, blank_enchantability(target)?)
}
fn next_seed() -> i64 {
    RandomState::new().build_hasher().finish() as i64
}
fn result(data: &Tag, input: &Tag, seed: i64, special: bool, blocked: bool) -> Option<(i32, Tag)> {
    let pool = candidate_pool(data, input, special)?;
    let level = level(data).min(max_level(special));
    let (adjusted, candidates) = pool.available(level, special);
    if candidates.is_empty() {
        return None;
    }
    let selection_level = if template(data).is_some() {
        level
    } else {
        adjusted
    };
    let settings = crate::processing_config::settings();
    let mut rng = enchanting::LegacyRandom::new(seed);
    let mut selected = enchanting::select(
        &mut rng,
        selection_level,
        &candidates,
        special && settings.ignore_compatibility,
        |a, b| pool.compatible(a, b),
    );
    let book = id(input)? == "minecraft:book";
    let template = template(data).is_some();
    if book || template {
        enchanting::remove_book_choice(&mut rng, &mut selected);
    }
    if special && blocked {
        enchanting::apply_penalty_curses(
            &mut rng,
            &mut selected,
            &pool.penalty_curses(),
            settings.curse_chance,
            settings.curse_count,
            settings.ignore_compatibility,
            |a, b| pool.compatible(a, b),
        );
    }
    if selected.is_empty() {
        return None;
    }
    let rules = crate::data_maps::processing_rules()?;
    let cost = enchanting::experience_cost(level, &candidates, &selected, |id| {
        rules.enchanter_multiplier(
            id,
            special,
            template,
            settings.enchanter_multiplier(special, template),
        )
    });
    if cost <= 0 {
        return None;
    }
    let mut output = input.clone();
    if book {
        output.insert(
            "id".into(),
            Value::String("minecraft:enchanted_book".into()),
        );
    }
    let Value::Compound(components) = output
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    let enchantments = selected
        .into_iter()
        .map(|c| (c.id.to_owned(), Value::Int(c.level)))
        .collect();
    components.insert(
        if book || template { STORED } else { APPLIED }.into(),
        Value::Compound(enchantments),
    );
    if template {
        components.insert(
            "minecraft:enchantment_glint_override".into(),
            Value::Byte(1),
        );
    }
    Some((cost, output))
}
fn cancel(data: &mut Tag) {
    data.remove(ACTIVE);
    data.insert(TIME.into(), Value::Int(-1));
}

/// Reserve one eligible item in a private machine snapshot. The caller owns
/// the transport transaction and must debit the source only after commit.
pub(super) fn automation_insert(data: &mut Tag, mut item: Tag, special: bool) -> bool {
    if data.contains_key(HELD) || !int(&item, "count").is_some_and(|n| n > 0) {
        return false;
    }
    item.insert("count".into(), Value::Int(1));
    if !candidate_pool(data, &item, special).is_some_and(|pool| {
        !pool
            .available(level(data).min(max_level(special)), special)
            .1
            .is_empty()
    }) {
        return false;
    }
    data.insert(HELD.into(), Value::Compound(item));
    cancel(data);
    data.entry("Seed".into())
        .or_insert_with(|| Value::Long(next_seed()));
    true
}

/// Fabric's arm can recover an idle item (even before it is processed),
/// but must never remove an item while the active operation owns it.
pub(super) fn automation_extract(data: &mut Tag) -> Option<Tag> {
    if data.contains_key(ACTIVE) || int(data, TIME).unwrap_or(-1) > 0 {
        return None;
    }
    let held = compound(data.get(HELD))?;
    if int(held, "count") != Some(1) || id(held).is_none() {
        return None;
    }
    let held = held.clone();
    data.remove(HELD);
    cancel(data);
    Some(held)
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    let previous = crate::blaze_fuel::kind(event.previous).map(|(machine, _, _)| machine);
    if previous.is_none()
        || previous == Some(crate::blaze_automation::Machine::Forger)
        || crate::blaze_fuel::kind(event.state).map(|(machine, _, _)| machine) == previous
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
    if let Some(bytes) = compound(data.get(HELD))
        .filter(|stack| int(stack, "count").is_some_and(|count| count > 0))
        .and_then(|stack| fastnbt::to_bytes(stack).ok())
    {
        crate::drain_processing::queue_drop(world, event.position, bytes);
    }
}
fn update(world: World<'_>, pos: moddedmc_api::Pos, old: &EntitySnapshot, data: &Tag) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|bytes| world.compare_entity(pos, old, &bytes))
}

// Stock clients use a vanilla dialog in place of Create's hold-to-scroll
// packet. The horizontal value-box center is (8,8,13.5)/16 in the source.
pub(super) fn plate_hit(face: u8, hit: [f32; 3]) -> bool {
    let [x, z] = match face {
        2 => [0., -1.],
        3 => [0., 1.],
        4 => [-1., 0.],
        5 => [1., 0.],
        _ => return false,
    };
    let center = [0.5 + x * 5.5 / 16., 0.5, 0.5 + z * 5.5 / 16.];
    hit.into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < 0.25f32.powi(2)
}
const PREFIX: &str = "create_enchantment_industry:enchanter_settings/";
struct Session {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    state: u32,
    level: i32,
    maximum: u32,
    template: Option<Value>,
    range: Option<u32>,
    expires: u64,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);
fn show(player: &Player<'_>, mut session: Session) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let nonce = session.nonce;
    let button = |label: String, op: &str, value: u32| MenuButton {
        label,
        tooltip: String::new(),
        action: format!("{PREFIX}{nonce}/{op}/{value}"),
    };
    let buttons = match session.range {
        None => {
            let mut buttons = vec![button("Level 0".into(), "value", 0)];
            buttons.extend((0..session.maximum.div_ceil(10)).map(|r| {
                button(
                    format!(
                        "Levels {}-{}",
                        r * 10 + 1,
                        ((r + 1) * 10).min(session.maximum)
                    ),
                    "range",
                    r,
                )
            }));
            buttons.push(button("Clear template".into(), "clear", 0));
            buttons
        }
        Some(r) => (r * 10 + 1..=(r * 10 + 10).min(session.maximum))
            .map(|v| button(format!("Level {v}"), "value", v))
            .collect(),
    };
    let body = format!(
        "Current enchanting level: {}. Click the machine outside the settings plate to insert or retrieve items.",
        session.level
    );
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.expires > moddedmc_api::tick_count());
        sessions.insert(player.name().into(), session);
    }
    player.show_menu(&Menu {
        title: "Blaze Enchanter".into(),
        body,
        buttons,
    });
}
pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op, value)) = action.strip_prefix(PREFIX).and_then(|s| {
        let (nonce, s) = s.split_once('/')?;
        let (op, value) = s.split_once('/')?;
        Some((nonce.parse::<u64>().ok()?, op, value.parse::<u32>().ok()?))
    }) else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|s| {
            s.nonce == nonce
                && s.expires > moddedmc_api::tick_count()
                && match (op, s.range) {
                    ("range", None) => value < s.maximum.div_ceil(10),
                    ("value" | "clear", None) => value == 0,
                    ("value", Some(r)) => {
                        (r * 10 + 1..=(r * 10 + 10).min(s.maximum)).contains(&value)
                    }
                    _ => false,
                }
        }) {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    let valid = player
        .with_entity_context(|world, entity| {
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
                s.state == session.state
                    && s.incarnation == session.incarnation
                    && crate::blaze_fuel::is_state(s.state)
            }) else {
                return false;
            };
            let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
                return false;
            };
            if level(&data) != session.level || data.get(TEMPLATE) != session.template.as_ref() {
                return false;
            }
            match op {
                "range" => true,
                "clear" => {
                    data.remove(TEMPLATE);
                    let committed = update(world, session.pos, &old, &data);
                    if committed {
                        crate::blaze_cues::template_changed(world, session.pos, true);
                    }
                    committed
                }
                "value" => {
                    data.insert(LEVEL.into(), Value::Int(value as i32));
                    update(world, session.pos, &old, &data)
                }
                _ => false,
            }
        })
        .unwrap_or(false);
    if valid && op == "range" {
        session.range = Some(value);
        show(player, session);
    }
}

fn settings(
    ctx: &UseBlock<'_>,
    old: &EntitySnapshot,
    data: &mut Tag,
    special: bool,
) -> Option<BlockUseResult> {
    if ctx.sneaking || !plate_hit(ctx.face, ctx.hit) {
        return None;
    }
    let player = ctx.player?.as_player()?;
    if ctx.stack.count() == 0 {
        show(
            &player,
            Session {
                nonce: 0,
                dimension: ctx.world.dimension_id()?.into(),
                pos: ctx.position,
                incarnation: old.incarnation,
                state: old.state,
                level: level(data),
                maximum: max_level(special) as u32,
                template: data.get(TEMPLATE).cloned(),
                range: None,
                expires: moddedmc_api::tick_count().saturating_add(1200),
            },
        );
        return Some(BlockUseResult::Success);
    }
    let mut sample: Tag = fastnbt::from_bytes(&ctx.stack.read()?).ok()?;
    if matches!(
        id(&sample),
        Some("create:wrench" | "create:mechanical_arm" | "create:clipboard")
    ) {
        return None;
    }
    sample.insert("count".into(), Value::Int(1));
    if !is_blank(&sample) {
        player.action_bar("Cannot use this item as a template.");
        let pos = player.position();
        crate::blaze_cues::template_denied(ctx.world, [pos.x, pos.y, pos.z]);
        return Some(BlockUseResult::Fail);
    }
    data.insert(TEMPLATE.into(), Value::Compound(sample));
    Some(if update(ctx.world, ctx.position, old, data) {
        crate::blaze_cues::template_changed(ctx.world, ctx.position, false);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}
pub(super) fn transfer(
    ctx: &UseBlock<'_>,
    old: &EntitySnapshot,
    data: &Tag,
    slot: u32,
    before: &[u8],
    after: &[u8],
) -> bool {
    let Some(player) = ctx.player else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(data) else {
        return false;
    };
    player_transactions::require().is_ok_and(|tx| {
        tx.compare(
            ctx.world,
            player,
            &[SlotEdit {
                slot,
                expected: before,
                replacement: after,
            }],
            Some(BlockEntityEdit {
                position: ctx.position,
                expected: old,
                replacement: &bytes,
            }),
        )
    })
}
pub(super) fn interact(ctx: &mut UseBlock<'_>, heat: usize) -> BlockUseResult {
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return BlockUseResult::Pass;
    };
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let Some(old) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return BlockUseResult::Fail;
    };
    if let Some(result) = settings(ctx, &old, &mut data, heat == 3) {
        return result;
    }
    let Some(slot) = player.player_selected_slot() else {
        return BlockUseResult::Fail;
    };
    // An empty inventory slot is reported as None; the transaction uses an
    // empty preimage to require that it is still empty at commit time.
    let before = match player.player_inventory_stack(slot) {
        Some(bytes) => bytes,
        None if ctx.stack.count() == 0 => Vec::new(),
        None => return BlockUseResult::Fail,
    };
    if ctx.stack.count() == 0 {
        if !before.is_empty()
            && fastnbt::from_bytes::<Tag>(&before)
                .ok()
                .and_then(|s| int(&s, "count"))
                .is_some_and(|n| n > 0)
        {
            return BlockUseResult::Pass;
        }
        let Some(held) = data.remove(HELD) else {
            return BlockUseResult::Pass;
        };
        let Value::Compound(held) = held else {
            return BlockUseResult::Fail;
        };
        let Ok(bytes) = fastnbt::to_bytes(&held) else {
            return BlockUseResult::Fail;
        };
        cancel(&mut data);
        return if transfer(ctx, &old, &data, slot, &before, &bytes) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    if data.contains_key(HELD) {
        return BlockUseResult::Pass;
    }
    let Ok(mut held) = fastnbt::from_bytes::<Tag>(&before) else {
        return BlockUseResult::Pass;
    };
    let Some(count) = int(&held, "count").filter(|n| *n > 0) else {
        return BlockUseResult::Pass;
    };
    if !automation_insert(&mut data, held.clone(), heat == 3) {
        return BlockUseResult::Pass;
    }
    let after = if count == 1 {
        Vec::new()
    } else {
        held.insert("count".into(), Value::Int(count - 1));
        let Ok(bytes) = fastnbt::to_bytes(&held) else {
            return BlockUseResult::Fail;
        };
        bytes
    };
    if transfer(ctx, &old, &data, slot, &before, &after) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

/// Mutate one preimage; the caller commits item, fuel and heat atomically.
pub(super) fn tick(
    data: &mut Tag,
    amounts: &mut [u32; 2],
    heat: usize,
    creative: bool,
    blocked: bool,
) -> crate::blaze_cues::TickOutcome {
    use crate::blaze_cues::TickOutcome::*;
    let Some(input) = compound(data.get(HELD)).cloned() else {
        return Idle;
    };
    if let Some(active) = compound(data.get(ACTIVE)).cloned() {
        if active.get("Input") != Some(&Value::Compound(input)) {
            cancel(data);
            return Changed;
        }
        let tank = match active.get("Special") {
            Some(Value::Byte(0)) => 0,
            Some(Value::Byte(1)) => 1,
            _ => return Idle,
        };
        let strike = match active.get("StrikeLightning") {
            Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return Idle,
        };
        let Some(cost) = int(&active, "Cost")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
        else {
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
        let time = int(data, TIME).unwrap_or(-1);
        if time > 0 {
            data.insert(TIME.into(), Value::Int(time - 1));
        } else {
            let Some(output) = compound(active.get("Result")).cloned() else {
                return Idle;
            };
            if !unlimited {
                amounts[tank] -= cost;
            }
            data.insert(HELD.into(), Value::Compound(output));
            data.insert("Seed".into(), Value::Long(next_seed()));
            cancel(data);
            return if strike { Strike } else { Completed };
        }
        return Changed;
    }
    let special = heat == 3;
    let seed = match data.get("Seed") {
        Some(Value::Long(seed)) => *seed,
        _ => next_seed(),
    };
    let Some((cost, output)) = result(data, &input, seed, special, blocked) else {
        return Idle;
    };
    if !(creative && (heat == 2 || special)) && amounts[usize::from(special)] < cost as u32 {
        return Idle;
    }
    data.insert("Seed".into(), Value::Long(seed));
    data.insert(ACTIVE.into(),fastnbt::nbt!({"Input":Value::Compound(input),"Result":Value::Compound(output),"Cost":cost,"Special":i8::from(special),"StrikeLightning":i8::from(special && !blocked)}));
    data.insert(TIME.into(), Value::Int(200));
    Changed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probability_spike_checks_treasure_in_the_release_component() {
        let mut entries = effective_enchantments::entries().unwrap().to_vec();
        entries
            .iter_mut()
            .find(|e| e.id == "minecraft:mending")
            .unwrap()
            .metadata
            .flags |= moddedmc_api::abi::ENCHANTMENT_TREASURE;
        let applied = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","components":{
            "minecraft:enchantments":{"minecraft:mending":1}
        }});
        let stored = fastnbt::nbt!({"id":"create_enchantment_industry:super_enchanting_template","components":{
            "minecraft:stored_enchantments":{"minecraft:mending":1}
        }});
        let ordinary = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","components":{
            "minecraft:enchantments":{"minecraft:efficiency":6}
        }});
        let curse_only = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","components":{
            "minecraft:enchantments":{"cei_test:curse":1}
        }});
        assert!(has_treasure_in(compound(Some(&applied)).unwrap(), &entries));
        assert!(has_treasure_in(compound(Some(&stored)).unwrap(), &entries));
        assert!(!has_treasure_in(
            compound(Some(&ordinary)).unwrap(),
            &entries
        ));
        assert!(!has_treasure_in(
            compound(Some(&curse_only)).unwrap(),
            &entries
        ));
    }
    #[test]
    fn blank_stack_uses_its_component_override_and_removal() {
        let ordinary = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","count":1});
        let removed = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","count":1,
            "components":{"!minecraft:enchantable":{}}});
        let boosted = fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","count":1,
            "components":{"minecraft:enchantable":{"value":80}}});
        let ordinary = blank_enchantability(compound(Some(&ordinary)).unwrap()).unwrap();
        assert_eq!(
            blank_enchantability(compound(Some(&removed)).unwrap()),
            None
        );
        let boosted = blank_enchantability(compound(Some(&boosted)).unwrap()).unwrap();
        assert_eq!(boosted, 80);
        assert!(enchanting::adjusted_level(10, ordinary) < 21);
        assert_eq!(enchanting::adjusted_level(10, boosted), 36);
    }
    #[test]
    fn ordinary_enchanting_pauses_and_debits_once() {
        let mut data = Tag::from([
            (LEVEL.into(), Value::Int(30)),
            ("Seed".into(), Value::Long(0)),
            (
                HELD.into(),
                fastnbt::nbt!({"id":"minecraft:book","count":1}),
            ),
        ]);
        let mut amounts = [320, 0];
        assert!(!tick(&mut data, &mut amounts, 1, false, false).changed());
        amounts[0] = 321;
        assert!(tick(&mut data, &mut amounts, 1, false, false).changed());
        assert_eq!(int(&data, TIME), Some(200));
        let active = data[ACTIVE].clone();
        amounts[0] = 320;
        assert!(!tick(&mut data, &mut amounts, 1, false, false).changed());
        assert_eq!(data[ACTIVE], active);
        amounts[0] = 321;
        for _ in 0..200 {
            assert_eq!(
                tick(&mut data, &mut amounts, 1, false, false),
                crate::blaze_cues::TickOutcome::Changed
            );
        }
        assert_eq!(amounts, [321, 0]);
        assert_eq!(
            tick(&mut data, &mut amounts, 1, false, false),
            crate::blaze_cues::TickOutcome::Completed
        );
        assert_eq!(amounts, [0, 0]);
        assert_eq!(
            id(compound(data.get(HELD)).unwrap()),
            Some("minecraft:enchanted_book")
        );
        assert!(!tick(&mut data, &mut amounts, 0, false, false).changed());
    }

    #[test]
    fn blocked_super_enchanting_uses_extended_levels_and_special_tank() {
        let mut data = Tag::from([
            (LEVEL.into(), Value::Int(60)),
            ("Seed".into(), Value::Long(7)),
            (
                HELD.into(),
                fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","count":1}),
            ),
        ]);
        let mut amounts = [4000, 2156];
        assert!(!tick(&mut data, &mut amounts, 3, false, true).changed());
        amounts[1] = 2157;
        assert!(tick(&mut data, &mut amounts, 3, false, true).changed());
        let active = compound(data.get(ACTIVE)).unwrap();
        assert_eq!(int(active, "Cost"), Some(2157));
        let result = compound(active.get("Result")).unwrap();
        let enchants = compound(compound(result.get("components")).unwrap().get(APPLIED)).unwrap();
        assert_eq!(int(enchants, "minecraft:efficiency"), Some(6));
        assert_eq!(int(enchants, "minecraft:vanishing_curse"), Some(1));
        amounts[1] = 2156;
        assert!(!tick(&mut data, &mut amounts, 3, false, true).changed());
        amounts[1] = 2157;
        for _ in 0..200 {
            assert_eq!(
                tick(&mut data, &mut amounts, 3, false, false),
                crate::blaze_cues::TickOutcome::Changed
            );
        }
        assert_eq!(
            tick(&mut data, &mut amounts, 3, false, false),
            crate::blaze_cues::TickOutcome::Completed
        );
        assert_eq!(amounts, [4000, 0]);
        assert!(!data.contains_key(ACTIVE));
    }

    #[test]
    fn exposed_super_enchanting_freezes_strike_without_penalty() {
        let mut data = Tag::from([
            (LEVEL.into(), Value::Int(60)),
            ("Seed".into(), Value::Long(7)),
            (
                HELD.into(),
                fastnbt::nbt!({"id":"minecraft:diamond_pickaxe","count":1}),
            ),
        ]);
        let mut amounts = [3000, 4000];
        assert_eq!(
            tick(&mut data, &mut amounts, 3, false, false),
            crate::blaze_cues::TickOutcome::Changed
        );
        let active = compound(data.get(ACTIVE)).unwrap();
        assert_eq!(active["StrikeLightning"], Value::Byte(1));
        let cost = int(active, "Cost").unwrap() as u32;
        let output = compound(active.get("Result")).unwrap();
        let enchants = compound(compound(output.get("components")).unwrap().get(APPLIED)).unwrap();
        assert_eq!(int(enchants, "minecraft:efficiency"), Some(6));
        assert!(!enchants.contains_key("minecraft:vanishing_curse"));
        data = fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        for _ in 0..200 {
            assert_eq!(
                tick(&mut data, &mut amounts, 3, false, true),
                crate::blaze_cues::TickOutcome::Changed
            );
        }
        assert_eq!(amounts, [3000, 4000]);
        assert_eq!(
            tick(&mut data, &mut amounts, 3, false, true),
            crate::blaze_cues::TickOutcome::Strike
        );
        assert_eq!(amounts, [3000, 4000 - cost]);
        assert!(!data.contains_key(ACTIVE));
    }
}
