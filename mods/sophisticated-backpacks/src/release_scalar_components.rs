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
