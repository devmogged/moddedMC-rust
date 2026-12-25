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
