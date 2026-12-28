use fastnbt::Value;
use moddedmc_processing_results::enchantment_levels::{
    APPLIED, Format, Levels, MAX_NATIVE_LEVEL, STORED,
};

#[test]
fn retained_values_do_not_replace_strict_machine_validation() {
    let retained = fastnbt::nbt!({
        "levels": {"minecraft:unbreaking": 3i16},
        "show_in_tooltip": 0i8,
    });
    assert_eq!(
        Levels::read(&retained, Format::Retained).and_then(|v| v.level("minecraft:unbreaking")),
        Some(3)
    );
    assert!(
        Levels::read(&retained, Format::Native)
            .and_then(|v| v.positive_native(MAX_NATIVE_LEVEL))
            .is_none()
    );

    let native = fastnbt::nbt!({"minecraft:efficiency": 6i32, "minecraft:unbreaking": 4i32});
    assert_eq!(
        Levels::read(&native, Format::Native).and_then(|v| v.level("minecraft:efficiency")),
        Some(6)
    );
    assert!(
        Levels::read(&native, Format::Native)
            .and_then(|v| v.positive_native(MAX_NATIVE_LEVEL))
            .is_some()
    );
    for malformed in [
        Value::Byte(2),
        Value::Int(0),
        Value::Int(256),
        Value::String("3".into()),
    ] {
        let native =
            fastnbt::nbt!({"minecraft:efficiency": 6i32, "minecraft:unbreaking": (malformed)});
        assert!(
            Levels::read(&native, Format::Native)
                .and_then(|v| v.positive_native(MAX_NATIVE_LEVEL))
                .is_none()
        );
    }
}

#[test]
fn callers_select_applied_or_stored_without_fallback_or_shadowing() {
    let Value::Compound(stack) = fastnbt::nbt!({"components": {
        "minecraft:enchantments": {"minecraft:unbreaking": 4i32},
        "minecraft:stored_enchantments": {"minecraft:mending": 1i32},
    }}) else {
        unreachable!()
    };
    assert_eq!(
        Levels::from_stack(&stack, APPLIED, Format::Native)
            .and_then(|v| v.level("minecraft:mending")),
        None
    );
    assert_eq!(
        Levels::from_stack(&stack, STORED, Format::Native)
            .and_then(|v| v.level("minecraft:mending")),
        Some(1)
    );
    let conflicting = fastnbt::nbt!({
        "levels": {"minecraft:mending": 2i32}, "minecraft:mending": 1i32,
    });
    assert!(Levels::read(&conflicting, Format::Retained).is_none());
    let Value::Compound(stack) = fastnbt::nbt!({"components": {
        "minecraft:enchantments": {"minecraft:unbreaking": 4i32},
        "!minecraft:enchantments": {},
    }}) else {
        unreachable!()
    };
    assert!(Levels::from_stack(&stack, APPLIED, Format::Retained).is_none());
}
