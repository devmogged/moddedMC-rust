//! Native item FE storage for the 1.7.2 CapacitorItem. Charging is per
//! stack's custom data, not multiplied by its count. The host-side item
//! component override represents the source's dynamic getMaxStackSize.
use fastnbt::Value;
use std::collections::HashMap;
pub const ID: &str = "createaddition:capacitor";
pub const CAPACITY: i32 = 5000;
pub const CHARGE_RATE: i32 = 500;
type Tag = HashMap<String, Value>;
pub fn energy(stack: &Tag) -> Option<i32> {
    if !matches!(stack.get("id"),Some(Value::String(id)) if id==ID) {
        return None;
    }
    match stack.get("components") {
        None => Some(0),
        Some(Value::Compound(components)) => match components.get("minecraft:custom_data") {
            None => Some(0),
            Some(Value::Compound(data)) => match data.get("energy") {
                None => Some(0),
                Some(Value::Int(n)) => Some(*n),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}
pub fn set_energy(stack: &mut Tag, requested: i32) -> Option<()> {
    energy(stack)?;
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    if requested <= 0 {
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data") {
            data.remove("energy");
            if data.is_empty() {
                components.remove("minecraft:custom_data");
            }
        }
        components.remove("minecraft:max_stack_size");
        if components.is_empty() {
            stack.remove("components");
        }
    } else {
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Tag::new()))
        else {
            return None;
        };
        data.insert("energy".into(), Value::Int(requested.min(CAPACITY)));
        components.insert("minecraft:max_stack_size".into(), Value::Int(1));
    }
    Some(())
}
pub fn transfer(stack: &mut Tag, requested: i32, receive: bool, simulate: bool) -> i32 {
    let Some(stored) = energy(stack) else {
        return 0;
    };
    let available = if receive {
        CAPACITY.wrapping_sub(stored)
    } else {
        stored
    };
    let amount = requested.min(CHARGE_RATE).min(available).max(0);
    if !simulate
        && amount > 0
        && set_energy(
            stack,
            if receive {
                stored + amount
            } else {
                stored - amount
            },
        )
        .is_none()
    {
        return 0;
    }
    amount
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_charge_rate_capacity_and_metadata_roundtrip() {
        let mut stack = Tag::from([
            ("id".into(), Value::String(ID.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("sentinel".into(), Value::Long(9))])),
                )])),
            ),
        ]);
        let original = stack.clone();
        assert_eq!(transfer(&mut stack, 9000, true, true), 500);
        assert_eq!(stack, original);
        for _ in 0..10 {
            assert_eq!(transfer(&mut stack, 9000, true, false), 500);
        }
        assert_eq!(energy(&stack), Some(5000));
        assert_eq!(transfer(&mut stack, 1, true, false), 0);
        let Value::Compound(components) = &stack["components"] else {
            panic!()
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        let bytes = fastnbt::to_bytes(&stack).unwrap();
        let mut stack: Tag = fastnbt::from_bytes(&bytes).unwrap();
        for _ in 0..10 {
            assert_eq!(transfer(&mut stack, 999, false, false), 500);
        }
        assert_eq!(stack, original);
    }
    #[test]
    fn empty_capacitor_removes_only_charge_components() {
        let mut stack = Tag::from([("id".into(), Value::String(ID.into()))]);
        let original = stack.clone();
        set_energy(&mut stack, 6000).unwrap();
        assert_eq!(energy(&stack), Some(5000));
        set_energy(&mut stack, 0).unwrap();
        assert_eq!(stack, original);
    }
}
