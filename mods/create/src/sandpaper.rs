//! SandPaperItem's timed use with a held material or an item at the ray hit.
use crate::{
    ENTITIES, INTERACTION, ITEMS, STACKS,
    belt_inventory::{count, with_count},
    processing_recipes::{self, Process, item_id},
};
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult},
    items::Item,
    player_transactions::{self, SlotEdit},
    stacks::StacksExtension,
};
use serde::{Deserialize, Serialize};

const SAND_PAPER: &str = "create:sand_paper";
const RED_SAND_PAPER: &str = "create:red_sand_paper";
const USE_TICKS: u16 = 32;

use moddedmc_api::{
    abi,
    services::{self, create_polishing},
};

static POLISHING: create_polishing::Table = create_polishing::Table {
    size: std::mem::size_of::<create_polishing::Table>(),
    item_use: service_use,
};

unsafe extern "C" fn service_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
) -> i32 {
    // SAFETY: the calling service forwards live host handles synchronously.
    unsafe {
        moddedmc_api::interaction::dispatch_item_use(
            world, player, stack, other_hand, context, item_use,
        )
    }
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table with the declared C layout.
    unsafe {
        host.publish(
            registry,
            create_polishing::NAME,
            create_polishing::VERSION,
            (&raw const POLISHING).cast(),
        )
    }
}

#[derive(Deserialize, Serialize)]
struct Polishing {
    item: Value,
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, display_name, carrier, model) in [
        (
            SAND_PAPER,
            "Sand Paper",
            "minecraft:paper",
            "create:item/sand_paper",
        ),
        (
            RED_SAND_PAPER,
            "Red Sand Paper",
            "minecraft:paper",
            "create:item/red_sand_paper",
        ),
        (
            "create:rose_quartz",
            "Rose Quartz",
            "minecraft:quartz",
            "create:item/rose_quartz",
        ),
        (
            "create:polished_rose_quartz",
            "Polished Rose Quartz",
            "minecraft:quartz",
            "create:item/polished_rose_quartz",
        ),
        (
            "create:electron_tube",
            "Electron Tube",
            "minecraft:iron_nugget",
            "create:item/electron_tube",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id,
                display_name,
                carrier,
                model,
            },
        )?;
    }
    let interaction = INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for (id, uses) in [
        (SAND_PAPER, crate::release_tool_properties::SAND_PAPER),
        (
            RED_SAND_PAPER,
            crate::release_tool_properties::RED_SAND_PAPER,
        ),
    ] {
        items.item_durability(registry, id, uses)?;
        interaction.item_use_animation(registry, id, USE_TICKS)?;
    }
    Ok(())
}

pub(crate) fn is_sandpaper(id: &str) -> bool {
    matches!(
        id,
        SAND_PAPER | RED_SAND_PAPER | "createaddition:diamond_grit_sandpaper"
    )
}

/// Use the actual registered item defaults (including addon configuration)
/// for both handheld and automated polishing, not a fixed addon constant.
pub(crate) fn wear(stack: &[u8]) -> Option<Vec<u8>> {
    let bytes = STACKS.get()?.component(stack, "minecraft:max_damage")?;
    let value: std::collections::HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    match value.get("value") {
        Some(Value::Int(max)) if *max > 0 => STACKS.get()?.damage(stack, 1),
        _ => None,
    }
}

pub(crate) fn item_use(context: &mut ItemUse<'_>) -> ItemUseResult {
    if !is_sandpaper(context.item) {
        return ItemUseResult::Pass;
    }
    let saved = context
        .stack
        .data()
        .and_then(|bytes| fastnbt::from_bytes::<Polishing>(&bytes).ok());
    match context.phase {
        ItemUsePhase::Start => {
            if saved.is_some() || select(context) {
                ItemUseResult::Start(USE_TICKS)
            } else {
                ItemUseResult::Handled
            }
        }
        ItemUsePhase::Finish | ItemUsePhase::Release => {
            if let Some(saved) = saved {
                complete(context, saved);
            }
            ItemUseResult::Handled
        }
    }
}

/// Use the ordinary selected main hand only when the current host can compare
/// both pending hand copies and the complete real player inventory.
fn ordinary_player<'a>(
    context: &ItemUse<'a>,
) -> Option<(moddedmc_api::entities::Entity<'a>, player_transactions::Transactions)> {
    if !matches!(context.item, SAND_PAPER | RED_SAND_PAPER)
        || !context.main_hand
        || context.creative
        || context.stack.count() != 1
    {
        return None;
    }
    let player = context.player.filter(|player| player.may_build())?;
    if player.is_crouching() != Some(false) {
        return None;
    }
    let transactions = player_transactions::require().ok()?;
    transactions.require_item_use().ok()?;
    Some((player, transactions))
}

struct OrdinaryInventory {
    selected: usize,
    slots: Vec<Vec<u8>>,
}

/// The archive snapshot API deliberately rejects staged item use. Take only
/// the actual main and offhand slot images here; the subsequent 37-entry
/// compare validates the complete observed set under the native owner locks.
fn ordinary_snapshot(
    context: &ItemUse<'_>,
    player: moddedmc_api::entities::Entity<'_>,
) -> Option<OrdinaryInventory> {
    let main = usize::try_from(player.player_selected_slot()?).ok()?;
    if main >= 9 {
        return None;
    }
    let mut slots = vec![Vec::new(); 41];
    for slot in (0..36).chain(std::iter::once(40)) {
        slots[slot as usize] = match player.player_inventory_stack(slot) {
            Some(bytes) => bytes,
            None if player.player_inventory_item(slot).is_none() => Vec::new(),
            None => return None,
        };
    }
    if context.stack.read()? != slots[main]
        || context.other_hand.read().unwrap_or_default() != slots[40]
    {
        return None;
    }
    Some(OrdinaryInventory {
        selected: main,
        slots,
    })
}

fn ordinary_commit(
    context: &ItemUse<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    transactions: player_transactions::Transactions,
    before: &OrdinaryInventory,
    after: &[Vec<u8>],
) -> bool {
    let edits: Vec<_> = (0..36)
        .chain(std::iter::once(40))
        .map(|slot| SlotEdit {
            slot,
            expected: &before.slots[slot as usize],
            replacement: &after[slot as usize],
        })
        .collect();
    transactions.compare_item_use(context.world, player, &edits)
}

fn ordinary_product(input: &Value) -> Option<Value> {
    if item_id(input) != Some("create:rose_quartz") || count(input) != 1 {
        return None;
    }
    let book = processing_recipes::current()?;
    let result = book
        .find(Process::Polishing, input)?
        .guaranteed_single_output()?;
    let plain = fastnbt::nbt!({
        "id": "create:polished_rose_quartz", "count": 1_i32
    });
    let raw = fastnbt::to_bytes(result).ok()?;
    crate::manual_machine_pickup::same_saved_stack(&plain, &raw).then_some(result.clone())
}

/// The native decoder and zero-wear encoder must retain the whole value.
fn canonical_stack(item: &Value) -> Option<Vec<u8>> {
    if !crate::manual_machine_pickup::stack_shape(item) {
        return None;
    }
    let raw = fastnbt::to_bytes(item).ok()?;
    let stacks = STACKS.get()?;
    let info = stacks.info(&raw)?;
    if u32::try_from(count(item)).ok()? != info.count
        || info.count == 0
        || info.count > info.max_count
    {
        return None;
    }
    let native = stacks.damage(&raw, 0)?;
    crate::manual_machine_pickup::same_saved_stack(item, &native).then_some(native)
}

fn no_remainder(input: &Value) -> Option<Vec<u8>> {
    let bytes = canonical_stack(input)?;
    let stacks = STACKS.get()?;
    stacks
        .require_extension(StacksExtension::CraftingRemainder)
        .ok()?;
    stacks.crafting_remainder(&bytes).is_none().then_some(bytes)
}

/// Match the host's set_stack_data update without mutating either staged hand.
/// All other effective components and existing custom_data members stay intact.
fn payload_image(
    mut item: Value,
    expected: Option<&[u8]>,
    replacement: Option<&[u8]>,
) -> Option<Value> {
    const CUSTOM: &str = "minecraft:custom_data";
    const REMOVED: &str = "!minecraft:custom_data";
    let Value::Compound(fields) = &mut item else {
        return None;
    };
    let Value::Compound(components) = fields
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if let Some(removed) = components.get(REMOVED)
        && (!matches!(removed, Value::Compound(fields) if fields.is_empty())
            || components.contains_key(CUSTOM)
            || expected.is_some())
    {
        return None;
    }
    if replacement.is_some() {
        components.remove(REMOVED);
    }
    let Value::Compound(custom) = components
        .entry(CUSTOM.to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    match (custom.get("moddedmc:data"), expected) {
        (None, None) => (),
        (Some(Value::ByteArray(actual)), Some(bytes))
            if actual
                == &fastnbt::ByteArray::new(
                    bytes.iter().map(|byte| i8::from_ne_bytes([*byte])).collect(),
                ) => {}
        _ => return None,
    }
    if let Some(data) = replacement {
        if data.is_empty() || data.len() > abi::MAX_STACK_DATA {
            return None;
        }
        custom.insert(
            "moddedmc:data".to_owned(),
            Value::ByteArray(fastnbt::ByteArray::new(
                data.iter().map(|byte| i8::from_ne_bytes([*byte])).collect(),
            )),
        );
    } else {
        custom.remove("moddedmc:data");
        if custom.is_empty() {
            components.remove(CUSTOM);
            // Native remove_data_component persists the exact negative patch.
            components.insert(REMOVED.to_owned(), Value::Compound(HashMap::new()));
        }
    }
    Some(item)
}

/// One native non-damageable credit, matching the original selected/offhand
/// merge then first-empty-main order. Unknown native component equivalence
/// remains outside this small ordinary route.
fn ordinary_credit(
    slots: &[Vec<u8>],
    main: usize,
    item: &Value,
) -> Option<(usize, Vec<u8>)> {
    if count(item) != 1 || slots.len() != 41 || main >= 9 {
        return None;
    }
    let credit = canonical_stack(item)?;
    let stacks = STACKS.get()?;
    stacks.require_extension(StacksExtension::Component).ok()?;
    stacks.require_extension(StacksExtension::Match).ok()?;
    if stacks.component(&credit, "minecraft:max_damage").is_some() {
        return None;
    }
    let expected = fastnbt::from_bytes::<Value>(&credit).ok()?;
    for slot in std::iter::once(main)
        .chain(std::iter::once(40))
        .chain((0..36).filter(|slot| *slot != main))
    {
        let raw = &slots[slot];
        if raw.is_empty() {
            continue;
        }
        let present = fastnbt::from_bytes::<Value>(raw).ok()?;
        if item_id(&present) != item_id(item) {
            continue;
        }
        let info = stacks.info(raw)?;
        if info.count >= info.max_count || info.max_count <= 1 {
            continue;
        }
        if !stacks.matches_components(raw, &credit, true, true)? {
            continue;
        }
        if with_count(&present, 1) != expected {
            // Do not silently choose a different destination for a native-
            // equivalent but differently encoded effective component patch.
            return None;
        }
        let count = count(&present).checked_add(1)?;
        return Some((slot, canonical_stack(&with_count(&present, count))?));
    }
    slots[..36]
        .iter()
        .position(Vec::is_empty)
        .map(|slot| (slot, credit))
}

fn ordinary_select(context: &ItemUse<'_>, item: &Value, saved: &[u8]) -> Option<bool> {
    let (player, transactions) = ordinary_player(context)?;
    let paid = with_count(item, 1);
    let output = ordinary_product(&paid)?;
    no_remainder(&paid)?;
    let Some(before) = ordinary_snapshot(context, player) else {
        return Some(false);
    };
    let main = before.selected;
    let plan = || {
        let held = fastnbt::from_bytes::<Value>(&before.slots[main]).ok()?;
        let mut next = before.slots.clone();
        next[main] = canonical_stack(&payload_image(held, None, Some(saved))?)?;
        let remaining = count(item).checked_sub(1)?;
        next[40] = if remaining == 0 {
            Vec::new()
        } else {
            canonical_stack(&with_count(item, remaining))?
        };
        Some(next)
    };
    let Some(next) = plan() else {
        return Some(false);
    };
    // Preserve the existing unusual/overflow route rather than inventing
    // new dropped-item semantics for this selected no-overflow scope.
    ordinary_credit(&next, main, &output)?;
    ordinary_credit(&next, main, &paid)?;
    Some(ordinary_commit(context, player, transactions, &before, &next))
}

fn ordinary_complete(context: &ItemUse<'_>, input: &Value) -> Option<()> {
    let (player, transactions) = ordinary_player(context)?;
    if item_id(input) != Some("create:rose_quartz") || count(input) != 1 {
        return None;
    }
    no_remainder(input)?;
    let wear = context.phase == ItemUsePhase::Finish;
    let output = if wear {
        ordinary_product(input)?
    } else {
        input.clone()
    };
    let Some(before) = ordinary_snapshot(context, player) else {
        return Some(());
    };
    let main = before.selected;
    let (slot, credited) = ordinary_credit(&before.slots, main, &output)?;
    if slot == main {
        return None;
    }
    let plan = || {
        let original = context.stack.data()?;
        let held = fastnbt::from_bytes::<Value>(&before.slots[main]).ok()?;
        let cleared = canonical_stack(&payload_image(held, Some(&original), None)?)?;
        let replacement = if wear {
            self::wear(&cleared)?
        } else {
            cleared
        };
        let mut next = before.slots.clone();
        next[main] = replacement;
        next[slot] = credited;
        Some(next)
    };
    if let Some(next) = plan() {
        // A failed selected comparison keeps the input in its exact saved
        // owner. Never fall through to a second give after this decision.
        ordinary_commit(context, player, transactions, &before, &next);
    }
    Some(())
}

fn select(context: &mut ItemUse<'_>) -> bool {
    let Some(recipes) = processing_recipes::current() else {
        return false;
    };
    let select = |bytes: &[u8]| {
        let item = fastnbt::from_bytes::<Value>(bytes).ok()?;
        if count(&item) < 1 || recipes.find(Process::Polishing, &item).is_none() {
            return None;
        }
        let saved = fastnbt::to_bytes(&Polishing {
            item: with_count(&item, 1),
        })
        .ok()?;
        Some((item, saved))
    };

    if let Some((item, saved)) = context.other_hand.read().as_deref().and_then(select) {
        if let Some(committed) = ordinary_select(context, &item, &saved) {
            return committed;
        }
        if !context.stack.set_data(&saved) {
            return false;
        }
        context.other_hand.shrink(1);
        return true;
    }

    let (Some(&entities), Some(&stacks), Some(view)) = (
        ENTITIES.get(),
        STACKS.get(),
        context.player.and_then(|player| player.view()),
    ) else {
        return false;
    };
    let world = context.world;
    let min = context.hit.map(|coordinate| coordinate - 1.0);
    let max = context.hit.map(|coordinate| coordinate + 1.0);
    for id in entities.entities_matching(
        world,
        min,
        max,
        0,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        let changed = entities.with_entity(world, id, |entity| {
            let Some(position) = entity.view().map(|view| view.position) else {
                return false;
            };
            let distance = position
                .iter()
                .zip(view.position)
                .map(|(&a, b)| (a - b) * (a - b))
                .sum::<f64>();
            if distance > 9.0 {
                return false;
            }
            let Some((item, saved)) = stacks.entity_stack(entity).as_deref().and_then(select)
            else {
                return false;
            };
            let remaining = if count(&item) == 1 {
                Vec::new()
            } else {
                let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, count(&item) - 1)) else {
                    return false;
                };
                bytes
            };
            if !context.stack.set_data(&saved) {
                return false;
            }
            if !stacks.set_entity_stack(entity, &remaining) {
                context.stack.set_data(&[]);
                return false;
            }
            true
        });
        if changed == Some(true) {
            return true;
        }
    }
    false
}

fn complete(context: &mut ItemUse<'_>, saved: Polishing) {
    if ordinary_complete(context, &saved.item).is_some() {
        return;
    }
    let output = (context.phase == ItemUsePhase::Finish)
        .then(|| {
            processing_recipes::current()?
                .find(Process::Polishing, &saved.item)?
                .outputs()
                .into_iter()
                .next()
        })
        .flatten();
    let wear = output.is_some() && !context.creative;
    let Some(original) = context.stack.data() else {
        return;
    };
    let Ok(bytes) = fastnbt::to_bytes(output.as_ref().unwrap_or(&saved.item)) else {
        return;
    };
    if !context.stack.set_data(&[]) {
        return;
    }
    if !context.give(&bytes) {
        context.stack.set_data(&original);
        return;
    }
    if wear && let Some(updated) = context.stack.read().as_deref().and_then(self::wear) {
        context.stack.write(&updated);
    }
}

// The payload mutation is independent of registration and cannot clear a
// different current escrow or erase other marked components.
#[cfg(test)]
mod ordinary_tests {
    use super::*;

    #[test]
    fn unmarked_payload_clear_persists_and_replaces_the_native_tombstone() {
        let plain = fastnbt::nbt!({
            "id": "create:sand_paper", "count": 1_i32,
            "components": {"minecraft:damage": 2_i32}
        });
        let removed = fastnbt::nbt!({
            "id": "create:sand_paper", "count": 1_i32,
            "components": {
                "minecraft:damage": 2_i32,
                "!minecraft:custom_data": {}
            }
        });
        let staged = payload_image(plain, None, Some(&[7])).expect("first payload");
        assert_eq!(
            payload_image(staged, Some(&[7]), None),
            Some(removed.clone())
        );
        let resumed = payload_image(removed.clone(), None, Some(&[8])).expect("new payload");
        assert_eq!(
            payload_image(resumed, Some(&[8]), None),
            Some(removed)
        );
        let malformed = fastnbt::nbt!({
            "id": "create:sand_paper", "count": 1_i32,
            "components": {"!minecraft:custom_data": {"wrong": 1_i32}}
        });
        let both = fastnbt::nbt!({
            "id": "create:sand_paper", "count": 1_i32,
            "components": {"!minecraft:custom_data": {}, "minecraft:custom_data": {}}
        });
        assert!(payload_image(malformed, None, Some(&[1])).is_none());
        assert!(payload_image(both, None, Some(&[1])).is_none());
    }

    #[test]
    fn ordinary_payload_preserves_the_complete_other_component_image() {
        let original = fastnbt::nbt!({
            "id": "create:sand_paper", "count": 1_i32,
            "components": {
                "minecraft:custom_data": {"PaperMark": 31_i32},
                "minecraft:damage": 2_i32
            }
        });
        let staged = payload_image(original.clone(), None, Some(&[0, 128, 255]))
            .expect("one valid payload");
        assert!(payload_image(staged.clone(), None, Some(&[1])).is_none());
        assert!(payload_image(staged.clone(), Some(&[0, 128]), None).is_none());
        assert_eq!(
            payload_image(staged, Some(&[0, 128, 255]), None),
            Some(original)
        );
    }
}
