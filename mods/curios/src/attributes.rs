//! CurioAttributeModifiers and the server's equipped-slot part of CuriosCommonEvents.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    content::{ContentEvent, World},
    entities::{self, Entities, Entity},
    mobs::{self, AttributeModifiers, AttributeOperation},
    player_transactions::{self, DurableOverflowGive},
    stacks::{self, ItemStacks, StacksExtension},
};
use serde::Deserialize;

use super::{
    Archive, Layer, RUNTIME, Runtime, SlotType, UUID_BYTES, archive, bytes_u8, hex, menu,
    player_slots, slots,
};

#[derive(Clone, Copy)]
pub(super) struct Effects {
    entities: Entities,
    stacks: ItemStacks,
    attributes: AttributeModifiers,
    returns: DurableOverflowGive,
}

impl Effects {
    pub(super) fn require() -> Result<Self, InterfaceUnavailable> {
        let stacks = stacks::require()?;
        stacks.require_extension(StacksExtension::Component)?;
        Ok(Self {
            stacks,
            entities: entities::require()?,
            attributes: mobs::require_attribute_modifiers()?,
            returns: player_transactions::require_durable_overflow_give()?,
        })
    }
}

type Compound = HashMap<String, Value>;
type Key = (String, String);
type Modifiers = BTreeMap<Key, (f64, AttributeOperation)>;
type Applied = BTreeMap<i32, BTreeSet<Key>>;
static APPLIED: Mutex<BTreeMap<usize, Applied>> = Mutex::new(BTreeMap::new());

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    attribute: String,
    id: String,
    amount: f64,
    operation: Operation,
    slot: Option<Value>,
}

#[derive(Deserialize)]
enum Operation {
    #[serde(rename = "add_value")]
    Value,
    #[serde(rename = "add_multiplied_base")]
    MultipliedBase,
    #[serde(rename = "add_multiplied_total")]
    MultipliedTotal,
}

fn ids_match(ids: &Value, id: &str) -> bool {
    match ids {
        Value::String(name) => name == id,
        // SlotTypePredicate.matches checks each supplied id against the same slot.
        Value::List(names) => names
            .iter()
            .all(|name| matches!(name, Value::String(s) if s == id)),
        _ => false,
    }
}

fn matches(predicate: &Value, slot: &SlotType) -> bool {
    let Value::Compound(fields) = predicate else {
        return ids_match(predicate, &slot.id);
    };
    fields
        .iter()
        .all(|(key, value)| match (key.as_str(), value) {
            ("id", ids) => ids_match(ids, &slot.id),
            ("size", Value::Int(n)) => u32::try_from(*n) == Ok(slot.size),
            ("size", Value::Compound(range)) => {
                range.iter().all(|(bound, n)| match (bound.as_str(), n) {
                    ("min", Value::Int(n)) => i64::from(slot.size) >= i64::from(*n),
                    ("max", Value::Int(n)) => i64::from(slot.size) <= i64::from(*n),
                    _ => false,
                })
            }
            ("drop_rule", Value::String(rule)) => slots::drop_rule(rule) == Some(slot.drop_rule),
            ("add_cosmetic", Value::Byte(value)) => slot.add_cosmetic == (*value != 0),
            ("render_toggle", Value::Byte(value)) => slot.render_toggle == (*value != 0),
            _ => false,
        })
}

const COMPONENT: &str = "curios:attribute_modifiers";
const MAX_GRANT_PASSES: usize = 64;

fn entries(raw: &[u8]) -> Option<Vec<Entry>> {
    let stack: Compound = fastnbt::from_bytes(raw).ok()?;
    let direct = match stack.get("components") {
        Some(Value::Compound(components)) => components.get(COMPONENT),
        _ => None,
    };
    // Saved stacks only contain patches. Resolve the effective custom data so
    // registered defaults apply unless the item explicitly replaced or removed them.
    let resolved: Compound;
    let component = if let Some(direct) = direct {
        direct
    } else {
        let stacks = RUNTIME.get()?.attributes.stacks;
        let bytes = stacks.component(raw, "minecraft:custom_data")?;
        resolved = fastnbt::from_bytes(&bytes).ok()?;
        let Value::Compound(custom) = resolved.get("value")? else {
            return None;
        };
        custom.get(COMPONENT)?
    };
    let list = match component {
        Value::Compound(full) => full.get("modifiers")?,
        shorthand => shorthand,
    };
    fastnbt::from_value(list).ok()
}

fn modifiers(
    current: &Archive,
    player: &[u8; UUID_BYTES],
    base: &[SlotType],
    active: &[SlotType],
) -> Modifiers {
    let mut result = BTreeMap::new();
    for (slot, live) in base.iter().zip(active) {
        let Some(stacks) = current.stacks(player, &slot.id, Layer::Equipped) else {
            continue;
        };
        for (index, raw) in stacks.iter().take(live.size as usize).enumerate() {
            if raw.is_empty() {
                continue;
            }
            let Some(entries) = entries(&bytes_u8(raw)) else {
                continue;
            };
            for entry in entries {
                if !entry.amount.is_finite()
                    || entry.id.is_empty()
                    || entry.id.ends_with(':')
                    || entry.slot.is_some_and(|p| !matches(&p, slot))
                {
                    continue;
                }
                let op = match entry.operation {
                    Operation::Value => AttributeOperation::AddValue,
                    Operation::MultipliedBase => AttributeOperation::AddMultipliedBase,
                    Operation::MultipliedTotal => AttributeOperation::AddMultipliedTotal,
                };
                let namespace = if entry.id.contains(':') {
                    ""
                } else {
                    "minecraft:"
                };
                let id = format!("{namespace}{}/{}/{index}", entry.id, slot.id);
                result.insert((entry.attribute, id), (entry.amount, op));
            }
        }
    }
    result
}

// CurioStacksHandler.update uses the original base for multiplied-base and
// multiplies by the raw factor for multiplied-total, unlike entity attributes.
fn resized(base: u32, changes: &[(f64, AttributeOperation)]) -> u32 {
    let mut size = f64::from(base);
    for &(amount, op) in changes {
        if op == AttributeOperation::AddValue {
            size += amount;
        }
    }
    for &(amount, op) in changes {
        if op == AttributeOperation::AddMultipliedBase {
            size += f64::from(base) * amount;
        }
    }
    for &(amount, op) in changes {
        if op == AttributeOperation::AddMultipliedTotal {
            size *= amount;
        }
    }
    (size as i32).max(0) as u32
}

#[test]
fn slot_multipliers_use_the_unmodified_base_and_raw_total_factor() {
    use AttributeOperation::{AddMultipliedBase, AddMultipliedTotal, AddValue};
    // (4 + 2 + 4 * 0.5) * 1.25 = 10. The regular attribute formula gives 20.25.
    assert_eq!(
        resized(
            4,
            &[
                (1.25, AddMultipliedTotal),
                (0.5, AddMultipliedBase),
                (2.0, AddValue)
            ]
        ),
        10
    );
    assert_eq!(resized(1, &[(-2.0, AddValue)]), 0);
}

pub(super) struct Worn {
    pub slots: Vec<SlotType>,
    effects: Modifiers,
}

pub(super) fn worn(current: &Archive, player: &[u8; UUID_BYTES], base: &[SlotType]) -> Worn {
    let owner = super::hex(player);
    let permanent = current.command_slots.get(&owner);
    // A permanent command grant is available before following equipment chains.
    // It does not change the original base used by multiplied-base modifiers.
    let mut initial = base.to_vec();
    if let Some(permanent) = permanent {
        for slot in &mut initial {
            if let Some(amount) = permanent.get(&slot.id) {
                slot.size = resized(slot.size, &[(*amount as f64, AttributeOperation::AddValue)]);
            }
        }
    }
    let mut slots = initial.clone();
    // A granted cell can itself supply modifiers. Rebuild from the permanent
    // slots so an unrooted chain cannot hold itself open after its provider leaves.
    for _ in 0..MAX_GRANT_PASSES {
        let mut effects = modifiers(current, player, base, &slots);
        let mut changes = BTreeMap::<String, Vec<_>>::new();
        effects.retain(|(name, _), value| {
            if let Some(id) = name.strip_prefix("curios:") {
                changes.entry(id.to_owned()).or_default().push(*value);
                return false;
            }
            true
        });
        if let Some(permanent) = permanent {
            for (slot, amount) in permanent {
                changes
                    .entry(slot.clone())
                    .or_default()
                    .push((*amount as f64, AttributeOperation::AddValue));
            }
        }
        let mut changed = false;
        for (slot, original) in slots.iter_mut().zip(base) {
            let size = changes
                .get(&slot.id)
                .map_or(original.size, |mods| resized(original.size, mods));
            changed |= slot.size != size;
            slot.size = size;
        }
        if !changed {
            return Worn { slots, effects };
        }
    }
    // Refuse cyclic or excessively deep grants without losing stored items.
    let mut effects = modifiers(current, player, base, &initial);
    effects.retain(|(name, _), _| !name.starts_with("curios:"));
    Worn {
        slots: initial,
        effects,
    }
}

fn return_stacks(
    runtime: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    owner: &str,
) -> Option<()> {
    let mut expected = runtime.saved.read(&world, runtime.key)?;
    let mut current: Archive = fastnbt::from_bytes(&expected).ok()?;
    while let Some(queue) = current.returns.get_mut(owner) {
        let raw = queue.pop()?;
        if queue.is_empty() {
            current.returns.remove(owner);
        }
        let after = fastnbt::to_bytes(&current).ok()?;
        if !runtime.attributes.returns.give_archive(
            world,
            entity,
            &bytes_u8(&raw),
            runtime.key,
            &expected,
            &after,
        ) {
            // An intervening menu edit or busy player leaves this stack queued.
            return None;
        }
        expected = after;
    }
    Some(())
}

pub(super) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let Some(runtime) = RUNTIME.get().copied() else {
        return;
    };
    let Effects {
        entities,
        attributes,
        ..
    } = runtime.attributes;
    let players = entities.players(world);
    let mut previous = APPLIED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
        .unwrap_or_default();
    if players.is_empty() {
        return;
    }
    let slots = player_slots(runtime);
    let mut next = Applied::new();
    // Release the archive lock before touching entity attributes or publishing updates.
    let Some(current) = archive(runtime, world, std::mem::take) else {
        APPLIED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(world.id(), previous);
        return;
    };
    for id in players {
        let mut applied = previous.remove(&id).unwrap_or_default();
        entities.with_entity(world, id, |player| {
            let Some(uuid) = runtime.mobs.uuid(player) else {
                return;
            };
            let desired = worn(&current, &uuid, &slots).effects;
            let owner = hex(&uuid);
            if current.returns.contains_key(&owner) {
                return_stacks(runtime, world, player, &owner);
            }
            menu::refresh(runtime, world, player, uuid);
            for key in &applied {
                if !desired.contains_key(key) {
                    attributes.remove(player, &key.0, &key.1);
                }
            }
            applied.clear();
            for ((attribute, key), (amount, op)) in desired {
                if attributes.set(player, &attribute, &key, amount, op, false) {
                    applied.insert((attribute, key));
                }
            }
        });
        if !applied.is_empty() {
            next.insert(id, applied);
        }
    }
    if !next.is_empty() {
        APPLIED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(world.id(), next);
    }
}
