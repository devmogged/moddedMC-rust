//! Existing stack NBT and backpack carrier identity helpers.

use super::{INCEPTION, Stack, decode_id, tier};
use fastnbt::Value;
use std::collections::HashMap;

pub(super) fn stack_fields(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    fastnbt::from_bytes(bytes).ok()
}
// The host canonicalizes NBT, while locally initialized carriers may have
// been serialized in a different compound key order.
pub(super) fn same_stack(a: &Stack, b: &Stack) -> bool {
    a == b
        || match (a, b) {
            (Some(a), Some(b)) => stack_fields(a)
                .is_some_and(|fields| stack_fields(b).is_some_and(|other| fields == other)),
            _ => false,
        }
}
pub(super) fn item_id(bytes: &[u8]) -> Option<String> {
    let Value::String(id) = stack_fields(bytes)?.remove("id")? else {
        return None;
    };
    Some(id)
}
pub(super) fn stack_count(bytes: &[u8]) -> Option<i32> {
    match stack_fields(bytes)?.get("count")? {
        Value::Int(n) if *n > 0 => Some(*n),
        _ => None,
    }
}
pub(super) fn stack_bag(bytes: &[u8]) -> Option<(u64, u8)> {
    // Extract references even from invalid carriers, for duplicate detection.
    let tier = tier(&item_id(bytes)?)?;
    let Value::ByteArray(raw) = custom_data(bytes)?.remove("moddedmc:data")? else {
        return None;
    };
    let data: Vec<u8> = raw.iter().map(|v| *v as u8).collect();
    Some((decode_id(&data)?, tier))
}
pub(super) fn single_item_id(bytes: &[u8]) -> Option<String> {
    let mut fields = stack_fields(bytes)?;
    if fields.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let Value::String(id) = fields.remove("id")? else {
        return None;
    };
    Some(id)
}
fn single_bag_tier(bytes: &[u8]) -> Option<u8> {
    tier(&single_item_id(bytes)?)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Identity {
    Fresh,
    Existing(u64),
}
// Absence alone permits initialization. Invalid metadata is not absence.
pub(super) fn carrier(bytes: &[u8]) -> Option<(u8, Identity)> {
    let tier = single_bag_tier(bytes)?;
    let fields = stack_fields(bytes)?;
    let Some(components) = fields.get("components") else {
        return Some((tier, Identity::Fresh));
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let custom = components.get("minecraft:custom_data");
    if let Some(removed) = components.get("!minecraft:custom_data")
        && (custom.is_some() || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    let Some(custom) = custom else {
        return Some((tier, Identity::Fresh));
    };
    let Value::Compound(custom) = custom else {
        return None;
    };
    match custom.get("moddedmc:data") {
        None => Some((tier, Identity::Fresh)),
        Some(Value::ByteArray(raw)) => {
            let data: Vec<u8> = raw.iter().map(|v| *v as u8).collect();
            Some((tier, Identity::Existing(decode_id(&data)?)))
        }
        _ => None,
    }
}
pub(super) fn is_inception(bytes: &[u8]) -> bool {
    single_item_id(bytes).as_deref() == Some(INCEPTION)
}
pub(super) fn single_bag(bytes: &[u8]) -> Option<(u64, u8)> {
    let (tier, Identity::Existing(id)) = carrier(bytes)? else {
        return None;
    };
    Some((id, tier))
}
pub(super) fn custom_data(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    let mut fields = stack_fields(bytes)?;
    let Value::Compound(mut components) = fields.remove("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.remove("minecraft:custom_data")? else {
        return None;
    };
    Some(custom)
}
