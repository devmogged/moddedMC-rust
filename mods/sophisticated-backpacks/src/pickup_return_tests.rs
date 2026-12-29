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
