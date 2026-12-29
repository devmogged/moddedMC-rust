use super::*;

fn input(id: &str, name: &str, value: Value) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(name.into(), value)])),
        ),
    ]))
    .unwrap()
}

#[test]
fn marked_crafting_materials_require_released_plain_items_and_inert_values() {
    let labelled = |id, key: &str, value| {
        input(
            id,
            "minecraft:custom_data",
            Value::Compound(HashMap::from([(key.into(), value)])),
        )
    };
    for id in [
        "alexscaves:pewen_sap",
        "create:andesite_alloy",
        "farmersdelight:straw",
    ] {
        assert!(grid_stack(&labelled(id, "Sample", Value::Int(71))));
        assert!(!grid_stack(&labelled(id, "moddedmc:data", Value::Int(71))));
        assert!(!grid_stack(&labelled(
            id,
            "Nested",
            Value::Compound(HashMap::new())
        )));
    }
    assert!(!grid_stack(&labelled(
        "storagenetwork:master",
        "Sample",
        Value::Int(71)
    )));
    assert!(!grid_stack(&labelled(
        "alexscaves:scrap_metal",
        "Sample",
        Value::Int(71)
    )));
}

#[test]
fn only_the_anvil_inputs_accept_ordinary_metadata() {
    let raw = |key: &str| {
        input(
            "minecraft:feather",
            "minecraft:custom_data",
            Value::Compound(HashMap::from([(key.into(), Value::Int(8))])),
        )
    };
    let marked = raw("camp:note");
    assert!(anvil_input(0, &marked));
    assert!(anvil_input(1, &marked));
    assert!(!anvil_input(2, &marked));
    assert!(!safe_stack(&marked));
    for key in ["moddedmc:data", "pumpkin:portable_block_entity"] {
        assert!(!anvil_input(0, &raw(key)));
    }
}

#[test]
fn alchemy_uses_annotated_vanilla_doses_without_accepting_portable_cargo() {
    let marked = |id, key: &str| {
        input(
            id,
            "minecraft:custom_data",
            Value::Compound(HashMap::from([(key.into(), Value::Int(41))])),
        )
    };
    assert!(consumable_dose(&marked("minecraft:honey_bottle", "Med")));
    assert!(consumable_dose(&marked(
        "minecraft:suspicious_stew",
        "Meal"
    )));
    assert!(!safe_stack(&marked("minecraft:honey_bottle", "Med")));
    for id in [
        "othermod:dose",
        "minecraft:bundle",
        "minecraft:red_shulker_box",
    ] {
        assert!(!consumable_dose(&marked(id, "Med")));
    }
    assert!(!consumable_dose(&marked(
        "minecraft:potion",
        "camp:portable"
    )));
    assert!(!consumable_dose(&input(
        "minecraft:potion",
        "minecraft:container",
        Value::List(vec![])
    )));
}

#[test]
fn a_stored_equipment_input_can_leave_without_its_providing_mod() {
    let boots = input("othermod:boots", "minecraft:damage", Value::Int(12));
    let wrapper = fastnbt::to_bytes(&fastnbt::nbt!({"id": ANVIL_ID, "count": 1i32})).unwrap();
    let saved = Anvil {
        slots: [Some(boots.clone()), None],
        ..Anvil::default()
    }
    .encode(&wrapper)
    .unwrap();
    let mut reopened = Anvil::decode(&saved).unwrap();
    assert_eq!(reopened.slots[0].as_deref(), Some(boots.as_slice()));
    assert!(!anvil_input(0, &boots));
    assert!(reopened.replace_inputs(&[Some(boots), None], &[None, None]));
    assert_eq!(reopened.slots, [None, None]);
}

#[test]
fn native_equipment_results_preserve_all_non_anvil_components() {
    let base = input(
        "othermod:boots",
        "minecraft:lore",
        Value::List(vec![Value::String("Survey".into())]),
    );
    let mut parts = stack_fields(&base).unwrap();
    let Some(Value::Compound(components)) = parts.get_mut("components") else {
        panic!()
    };
    components.insert("minecraft:repair_cost".into(), Value::Int(1));
    let repaired = fastnbt::to_bytes(&parts).unwrap();
    assert!(same_anvil_equipment(&base, &repaired, false));
    let two = with_amount(&base, 2).unwrap();
    assert!(!same_anvil_equipment(&two, &repaired, false));
    assert!(!same_anvil_equipment(&base, &two, false));
    assert!(!same_anvil_equipment(&two, &two, false));
    assert!(!same_anvil_equipment(
        &base,
        &input("othermod:boots", "minecraft:lore", Value::List(vec![])),
        false
    ));
    assert!(!same_anvil_equipment(
        &base,
        &input(
            "minecraft:paper",
            "minecraft:lore",
            Value::List(vec![Value::String("Survey".into())])
        ),
        false
    ));
}

#[test]
fn interactive_crafting_accepts_authored_components_only_on_non_carriers() {
    let named = |id| {
        input(
            id,
            "minecraft:custom_name",
            Value::String("Field filter".into()),
        )
    };
    assert!(grid_stack(&named("sophisticatedbackpacks:filter_upgrade")));
    assert!(!safe_stack(&named("sophisticatedbackpacks:filter_upgrade")));
    assert!(!grid_stack(&named(
        "sophisticatedbackpacks:netherite_backpack"
    )));
    assert!(!grid_stack(&named("sophisticatedstorage:gold_shulker_box")));
    assert!(!grid_stack(&input(
        "sophisticatedbackpacks:filter_upgrade",
        "minecraft:custom_data",
        Value::Compound(HashMap::from([("RawState".into(), Value::Int(7))])),
    )));
}
