//! Stack images proposed to a physical native inventory plan, not its preimage.
//! An omitted patch and an empty patch describe the same default stack. The
//! native saved-stack form makes the patch explicit; digital keys may omit it.
//! Ownership, accepted quantities and writes remain with the runtime caller.

use super::{Compound, Value};

/// Ensure a native component compound without overwriting meaningful data or
/// turning an invalid non-compound patch into a default one.
pub fn ensure_native_patch(fields: &mut Compound) -> Option<()> {
    let Value::Compound(_) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(())
}

/// Use the concise digital identity only when the actual patch is empty.
pub fn omit_empty_patch(fields: &mut Compound) {
    if matches!(fields.get("components"), Some(Value::Compound(parts)) if parts.is_empty()) {
        fields.remove("components");
    }
}

/// Encode an offered postimage. Keep other fields intact and never use this
/// to rewrite the raw snapshot supplied by the inventory owner for comparison.
pub fn native_image(mut fields: Compound) -> Option<Vec<u8>> {
    ensure_native_patch(&mut fields)?;
    fastnbt::to_bytes(&fields).ok()
}

/// Decode an offered image before applying the same native boundary conversion.
pub fn native_image_from_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    native_image(fastnbt::from_bytes(raw).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_plain_stack_survives_digital_and_physical_directions() {
        let offered = Compound::from([
            ("id".into(), Value::String("minecraft:cobblestone".into())),
            ("count".into(), Value::Int(17)),
        ]);
        let raw = native_image(offered.clone()).unwrap();
        let mut normalized: Compound = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!(normalized["components"], Value::Compound(Compound::new()));
        omit_empty_patch(&mut normalized);
        assert_eq!(normalized, offered);
    }

    #[test]
    fn a_present_wrong_shape_is_not_treated_as_missing() {
        let mut invalid = Compound::from([("components".into(), Value::Byte(0))]);
        omit_empty_patch(&mut invalid);
        assert_eq!(invalid["components"], Value::Byte(0));
        let raw = fastnbt::to_bytes(&invalid).unwrap();
        assert!(native_image_from_bytes(&raw).is_none());
    }
}
