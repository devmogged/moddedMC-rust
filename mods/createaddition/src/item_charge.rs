//! Pure item capability proposals shared by Tesla and the amulet.
use fastnbt::Value;
use moddedmc_api::services::item_energy;
use std::collections::HashMap;

type Tag = HashMap<String, Value>;

fn identity(stack: &Tag) -> Option<(&str, i32)> {
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let count = match stack.get("count") {
        Some(Value::Int(n)) => *n,
        Some(Value::Byte(n)) => i32::from(*n),
        Some(Value::Short(n)) => i32::from(*n),
        None => 1,
        _ => return None,
    };
    (count > 0).then_some((id.as_str(), count))
}

/// Propose a charge of the complete stack, preserving its identity and count.
/// The caller must guard the item preimage and commit the actual accepted FE.
pub fn charge(bytes: &[u8], amount: i32) -> Option<(i32, Vec<u8>)> {
    if amount <= 0 {
        return None;
    }
    let mut stack: Tag = fastnbt::from_bytes(bytes).ok()?;
    let (id, _) = identity(&stack)?;
    if id == crate::capacitor::ID {
        // Our own store is available directly without a registry lookup.
        if crate::capacitor::transfer(&mut stack, 1, true, true) != 1 {
            return None;
        }
        let accepted = crate::capacitor::transfer(&mut stack, amount, true, false);
        if accepted <= 0 {
            return None;
        }
        return Some((accepted, fastnbt::to_bytes(&stack).ok()?));
    }
    let provider = item_energy::for_item(id)?;
    if provider.transfer(bytes, 1, true, true) != Some((1, None)) {
        return None;
    }
    let (accepted, replacement) = provider.transfer(bytes, amount, true, false)?;
    validate_replacement(&stack, accepted, amount, replacement?)
}

fn validate_replacement(
    before: &Tag,
    accepted: i32,
    requested: i32,
    replacement: Vec<u8>,
) -> Option<(i32, Vec<u8>)> {
    let after: Tag = fastnbt::from_bytes(&replacement).ok()?;
    (accepted > 0 && accepted <= requested && identity(before)? == identity(&after)?)
        .then_some((accepted, replacement))
}
