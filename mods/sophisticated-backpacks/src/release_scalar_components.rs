// Generated from original typed scalar component registrations.
// Accessors operate on the caller's existing native custom-data compound.
// Physical stack ownership, defaults and malformed/legacy policy remain caller-owned.
use fastnbt::Value;
use std::collections::HashMap;

/// Release codec profile: int. Distinguish absent from malformed native values.
pub(crate) const SLEEPING_BAG_COLOR: &str = "sophisticatedbackpacks:sleeping_bag_color";
pub(crate) fn read_sleeping_bag_color(data: &HashMap<String, Value>) -> Option<Option<i32>> {
    match data.get(SLEEPING_BAG_COLOR) {
        None => Some(None),
        Some(Value::Int(value)) => Some(Some(*value)),
        _ => None,
    }
}
pub(crate) fn write_sleeping_bag_color(data: &mut HashMap<String, Value>, value: i32) {
    data.insert(SLEEPING_BAG_COLOR.into(), Value::Int(value));
}

/// Native custom-data write path: ensure_revive. Item identity and payment remain caller-owned.
pub(crate) fn stack_custom_data_mut_sleeping_bag_color(
    stack: &mut HashMap<String, Value>,
) -> Option<&mut HashMap<String, Value>> {
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    Some(data)
}

pub(crate) fn write_stack_sleeping_bag_color(
    stack: &mut HashMap<String, Value>,
    value: i32,
) -> Option<&mut HashMap<String, Value>> {
    let data = stack_custom_data_mut_sleeping_bag_color(stack)?;
    write_sleeping_bag_color(data, value);
    Some(data)
}
