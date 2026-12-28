// Generated from original typed scalar component registrations.
// Accessors operate on the caller's existing native custom-data compound.
// Physical stack ownership, defaults and malformed/legacy policy remain caller-owned.
use fastnbt::Value;
use std::collections::HashMap;

/// Release codec profile: non_negative_int. Distinguish absent from malformed native values.
pub(crate) const BACKTANK_AIR: &str = "create:banktank_air";
pub(crate) fn read_backtank_air(data: &HashMap<String, Value>) -> Option<Option<i32>> {
    match data.get(BACKTANK_AIR) {
        None => Some(None),
        Some(Value::Int(value)) => Some(Some(*value)),
        _ => None,
    }
}
pub(crate) fn write_backtank_air(data: &mut HashMap<String, Value>, value: i32) {
    data.insert(BACKTANK_AIR.into(), Value::Int(value));
}

/// Native custom-data write path: existing_only. Item identity and payment remain caller-owned.
pub(crate) fn stack_custom_data_mut_backtank_air(
    stack: &mut HashMap<String, Value>,
) -> Option<&mut HashMap<String, Value>> {
    let Value::Compound(components) = stack.get_mut("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get_mut("minecraft:custom_data")? else {
        return None;
    };
    Some(data)
}

pub(crate) fn write_stack_backtank_air(
    stack: &mut HashMap<String, Value>,
    value: i32,
) -> Option<&mut HashMap<String, Value>> {
    let data = stack_custom_data_mut_backtank_air(stack)?;
    write_backtank_air(data, value);
    Some(data)
}
