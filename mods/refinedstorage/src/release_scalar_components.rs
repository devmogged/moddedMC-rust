// Generated from original typed scalar component registrations.
// Accessors operate on the caller's existing native custom-data compound.
// Physical stack ownership, defaults and malformed/legacy policy remain caller-owned.
use fastnbt::Value;
use std::collections::HashMap;

/// Release codec profile: long. Distinguish absent from malformed native values.
pub(crate) const ENERGY: &str = "refinedstorage:energy";
pub(crate) fn read_energy(data: &HashMap<String, Value>) -> Option<Option<i64>> {
    match data.get(ENERGY) {
        None => Some(None),
        Some(Value::Long(value)) => Some(Some(*value)),
        _ => None,
    }
}
pub(crate) fn write_energy(data: &mut HashMap<String, Value>, value: i64) {
    data.insert(ENERGY.into(), Value::Long(value));
}

/// Absent compounds are absent data; malformed compounds/values are refused.
pub(crate) fn read_stack_energy(stack: &HashMap<String, Value>) -> Option<Option<i64>> {
    let components = match stack.get("components") {
        None => return Some(None),
        Some(Value::Compound(parts)) => parts,
        _ => return None,
    };
    let data = match components.get("minecraft:custom_data") {
        None => return Some(None),
        Some(Value::Compound(data)) => data,
        _ => return None,
    };
    read_energy(data)
}

/// Native custom-data write path: ensure_preserve. Item identity and payment remain caller-owned.
pub(crate) fn stack_custom_data_mut_energy(
    stack: &mut HashMap<String, Value>,
) -> Option<&mut HashMap<String, Value>> {
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    Some(data)
}

pub(crate) fn write_stack_energy(
    stack: &mut HashMap<String, Value>,
    value: i64,
) -> Option<&mut HashMap<String, Value>> {
    let data = stack_custom_data_mut_energy(stack)?;
    write_energy(data, value);
    Some(data)
}
