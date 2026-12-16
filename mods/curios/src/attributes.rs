//! CurioAttributeModifiers and the server's equipped-slot part of CuriosCommonEvents.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    content::{ContentEvent, World},
    entities::{self, Entities},
    mobs::{self, AttributeModifiers, AttributeOperation},
};
use serde::Deserialize;

use super::{
    Archive, Layer, RUNTIME, SlotType, UUID_BYTES, archive, bytes_u8, player_slots, slots,
};

#[derive(Clone, Copy)]
pub(super) struct Effects {
    entities: Entities,
    attributes: AttributeModifiers,
}

impl Effects {
    pub(super) fn require() -> Result<Self, InterfaceUnavailable> {
        Ok(Self {
            entities: entities::require()?,
            attributes: mobs::require_attribute_modifiers()?,
        })
    }
}

type Compound = HashMap<String, Value>;
type Key = (String, String);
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

fn entries(raw: &[u8]) -> Option<Vec<Entry>> {
    let stack: Compound = fastnbt::from_bytes(raw).ok()?;
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    // The native stack format carries foreign components in minecraft:custom_data.
    let component = components.get(COMPONENT).or_else(|| {
        let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
            return None;
        };
        custom.get(COMPONENT)
    })?;
    let list = match component {
        Value::Compound(full) => full.get("modifiers")?,
        shorthand => shorthand,
    };
    fastnbt::from_value(list).ok()
}

fn modifiers(
    current: &Archive,
    player: &[u8; UUID_BYTES],
    slots: &[SlotType],
) -> BTreeMap<Key, (f64, AttributeOperation)> {
    let mut result = BTreeMap::new();
    for slot in slots {
        let Some(stacks) = current.stacks(player, &slot.id, Layer::Equipped) else {
            continue;
        };
        for (index, raw) in stacks.iter().take(slot.size as usize).enumerate() {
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

pub(super) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let Some(runtime) = RUNTIME.get().copied() else {
        return;
    };
    let Effects {
        entities,
        attributes,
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
            let desired = modifiers(&current, &uuid, &slots);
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
