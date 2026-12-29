use super::*;

const OWNER: [u8; 16] = [7; 16];

fn stack(name: &str, count: i32) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String(name.to_owned())),
        ("count".to_owned(), Value::Int(count)),
    ]))
    .unwrap()
}

fn placed(slot: usize, return_slot: Option<PickupReturn>) -> (Store, u64, Vec<Vec<u8>>) {
    let mut store = Store::default();
    let (id, raw) = store
        .bind_fresh(&stack("sophisticatedbackpacks:backpack", 1), 0)
        .unwrap();
    store.bags.get_mut(&id).unwrap().items[0] = Some(stack("minecraft:diamond", 3));
    let mut slots = vec![Vec::new(); 41];
    slots[slot] = raw.clone();
    let carrier = PlacedCarrier {
        dimension: "minecraft:overworld".into(),
        position: [3, 60, 3],
        facing: HorizontalFacing::North,
        waterlogged: false,
        stack: raw,
        pickup_return: return_slot,
    };
    let (placed_id, after) = store.plan_placement(carrier, &slots, slot, &[]).unwrap();
    assert_eq!(placed_id, id);
    assert!(after.iter().all(Vec::is_empty));
    (store, id, after)
}

#[test]
fn exact_return_slot_survives_archive_roundtrip_without_copying_the_bag() {
    // All admitted ordinary carrier locations use the same archive plan.
    for slot in [0u8, 20, 38, 40] {
        let source = PickupReturn { owner: OWNER, slot };
        let (before, id, slots) = placed(usize::from(slot), Some(source));
        let mut restored = Store::decode(&before.encode().unwrap()).unwrap();
        let carrier = restored.placed.get(&id).unwrap().clone();
        assert_eq!(carrier.pickup_return, Some(source));
        let after = restored
            .plan_pickup(
                &carrier,
                &slots,
                3,
                &[],
                false,
                Some(PickupRecipient {
                    uuid: OWNER,
                    chest_equippable: slot == 38,
                }),
            )
            .unwrap();
        assert_eq!(after[usize::from(slot)], carrier.stack);
        assert!(after[3].is_empty());
        assert_eq!(after.iter().filter(|raw| !raw.is_empty()).count(), 1);
        assert!(!restored.placed.contains_key(&id));
        assert_eq!(restored.bags.len(), 1);
        assert_eq!(restored.bags[&id].items, before.bags[&id].items);
        assert!(Store::decode(&restored.encode().unwrap()).is_some());
    }
}

#[test]
fn occupied_foreign_missing_and_legacy_return_use_normal_empty_hand() {
    let source = PickupReturn {
        owner: OWNER,
        slot: 20,
    };
    let (before, id, slots) = placed(20, Some(source));
    let encoded = before.encode().unwrap();
    let carrier = before.placed.get(&id).unwrap().clone();
    let blocker = stack("minecraft:paper", 1);
    for (picker, occupied) in [(Some(OWNER), true), (Some([8; 16]), false), (None, false)] {
        let mut restored = Store::decode(&encoded).unwrap();
        let mut actual = slots.clone();
        if occupied {
            actual[20] = blocker.clone();
        }
        let after = restored
            .plan_pickup(
                &carrier,
                &actual,
                3,
                &[],
                false,
                picker.map(|uuid| PickupRecipient {
                    uuid,
                    chest_equippable: false,
                }),
            )
            .unwrap();
        assert_eq!(after[3], carrier.stack);
        assert_eq!(after[20], actual[20]);
        assert!(!restored.placed.contains_key(&id));
    }
    let (manual, id, slots) = placed(0, None);
    let raw = manual.encode().unwrap();
    // The new optional field is absent in legacy/manual placement saves.
    assert!(!std::str::from_utf8(&raw).unwrap().contains("pickup_return"));
    let mut restored = Store::decode(&raw).unwrap();
    let carrier = restored.placed.get(&id).unwrap().clone();
    assert_eq!(carrier.pickup_return, None);
    let after = restored
        .plan_pickup(
            &carrier,
            &slots,
            3,
            &[],
            false,
            Some(PickupRecipient {
                uuid: OWNER,
                chest_equippable: false,
            }),
        )
        .unwrap();
    assert_eq!(after[3], carrier.stack);
    assert!(after[0].is_empty());
}

#[test]
fn effective_chest_return_rejects_missing_wrong_and_restricted_components() {
    use placed_transfer::chest_return_allowed;

    let component = |slot: &str, allowed: Option<Value>| {
        let mut fields = HashMap::from([("slot".to_owned(), Value::String(slot.to_owned()))]);
        if let Some(allowed) = allowed {
            fields.insert("allowed_entities".into(), allowed);
        }
        fastnbt::to_bytes(&HashMap::from([(
            "value".to_owned(),
            Value::Compound(fields),
        )]))
        .unwrap()
    };
    assert!(chest_return_allowed(&component("chest", None)));
    assert!(chest_return_allowed(&component(
        "chest",
        Some(Value::List(vec![Value::String("minecraft:player".into())])),
    )));
    assert!(!chest_return_allowed(&component("head", None)));
    assert!(!chest_return_allowed(&component(
        "chest",
        Some(Value::List(vec![Value::String("minecraft:cat".into())])),
    )));
    assert!(!chest_return_allowed(&component(
        "chest",
        Some(Value::String("#example:unknown".into())),
    )));
    assert!(!chest_return_allowed(&[]));
}

#[test]
fn remembered_slot_does_not_bypass_pickup_or_placement_admission() {
    let source = PickupReturn {
        owner: OWNER,
        slot: 20,
    };
    let (mut store, id, slots) = placed(20, Some(source));
    let carrier = store.placed.get(&id).unwrap().clone();
    let before = store.encode().unwrap();
    let recipient = Some(PickupRecipient {
        uuid: OWNER,
        chest_equippable: false,
    });
    let mut occupied_hand = slots.clone();
    occupied_hand[3] = stack("minecraft:paper", 1);
    assert!(
        store
            .plan_pickup(&carrier, &occupied_hand, 3, &[], false, recipient)
            .is_none()
    );
    let mut duplicate = slots.clone();
    duplicate[7] = carrier.stack.clone();
    assert!(
        store
            .plan_pickup(&carrier, &duplicate, 3, &[], false, recipient)
            .is_none()
    );
    assert!(
        store
            .plan_pickup(&carrier, &slots, 3, &carrier.stack, false, recipient)
            .is_none()
    );
    assert_eq!(store.encode().unwrap(), before);

    let mut invalid = Store::decode(&before).unwrap();
    invalid.placed.get_mut(&id).unwrap().pickup_return = Some(PickupReturn {
        owner: OWNER,
        slot: 41,
    });
    let malformed = serde_json::to_vec(&invalid).unwrap();
    assert!(Store::decode(&malformed).is_none());
    let raw = store.plan_break(&carrier).unwrap();
    let mut held = slots;
    held[20] = raw;
    let broken = store.encode().unwrap();
    assert!(
        store
            .plan_placement_mode(carrier.clone(), &held, 20, &[], true)
            .is_none()
    );
    let mut mismatched = carrier;
    mismatched.pickup_return = Some(PickupReturn {
        owner: OWNER,
        slot: 19,
    });
    assert!(store.plan_placement(mismatched, &held, 20, &[]).is_none());
    assert_eq!(store.encode().unwrap(), broken);
}
