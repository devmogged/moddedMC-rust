// Generated from original typed scalar component registrations.
// Accessors operate on the caller's existing native custom-data compound.
// Physical stack ownership, defaults and malformed/legacy policy remain caller-owned.
use fastnbt::Value;
use std::collections::HashMap;

/// Release codec profile: bool. Distinguish absent from malformed native values.
pub(crate) const FLAT_TOP: &str = "sophisticatedstorage:flat_top";
pub(crate) fn read_flat_top(data: &HashMap<String, Value>) -> Option<Option<bool>> {
    match data.get(FLAT_TOP) {
        None => Some(None),
        Some(Value::Byte(0)) => Some(Some(false)),
        Some(Value::Byte(1)) => Some(Some(true)),
        _ => None,
    }
}
pub(crate) fn write_flat_top(data: &mut HashMap<String, Value>, value: bool) {
    data.insert(FLAT_TOP.into(), Value::Byte(if value { 1 } else { 0 }));
}
