//! Released one-slot automation: vertical faces see the template, side faces
//! see the addition. Only hand swaps apply a smithing recipe role predicate.
use super::*;
use moddedmc_api::{
    item_input::{HopperEntityOutput, HopperTransfer, Offer, Take},
    multi_entity_cas::Participant,
};

pub(super) fn register(reg: &mut Registry<'_>, io: ItemInput) -> Result<(), RegistrationError> {
    io.register(reg, &[ID], |offer| insert(offer, None))?;
    io.register_output(reg, ID, 1, |take| extract(take, None))?;
    io.register_hopper_transfer(reg, &[ID], |transfer| transfer.dispatch(insert, extract))?;
    io.register_hopper_entity_output(reg, &[ID], hopper_cart)
}

fn commit(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    data: &Tag,
    transfer: Option<&HopperTransfer<'_>>,
) -> bool {
    let Some(request) = transfer else {
        return save(world, pos, old, data);
    };
    let (Some(mixed), Ok(after)) = (MIXED.get(), fastnbt::to_bytes(data)) else {
        return false;
    };
    // No separate machine save or fallback if the native endpoint went stale.
    mixed.compare_at(
        world,
        request.hopper,
        containers::NO_FACE,
        request.hopper_slot,
        request.hopper_state,
        request.expected,
        request.item,
        request.output_slot.is_some(),
        &[Participant {
            position: pos,
            expected: old,
            replacement: &after,
        }],
    )
}

fn push(data: &mut Tag, face: u8, incoming: Tag, limit: u32) -> Option<()> {
    let which = Slot::side(face)?;
    if count(&incoming) != 1 || item_id(&incoming).is_none() || limit == 0 {
        return None;
    }
    let incoming = canonical(incoming);
    let next = match slot(data, which)? {
        None => incoming,
        Some(mut item) => {
            let n = count(&item);
            if n as u32 >= limit || canonical(one(item.clone())) != incoming {
                return None;
            }
            item.insert("count".into(), Value::Int(n.checked_add(1)?));
            item
        }
    };
    set_slot(data, which, Some(next))
}

fn insert(offer: Offer<'_>, transfer: Option<&HopperTransfer<'_>>) -> u32 {
    let Some((old, mut data)) = load(offer.world, offer.position) else {
        return 0;
    };
    let Some(info) = STACKS.get().and_then(|stacks| stacks.info(offer.stack)) else {
        return 0;
    };
    let Ok(incoming) = fastnbt::from_bytes(offer.stack) else {
        return 0;
    };
    if old.state != offer.state || push(&mut data, offer.face, incoming, info.max_count).is_none() {
        return 0;
    }
    u32::from(offer.simulate || commit(offer.world, offer.position, &old, &data, transfer))
}

fn pull(data: &mut Tag, face: u8, index: u32, expected: Option<&[u8]>) -> Option<Vec<u8>> {
    if index != 0 {
        return None;
    }
    let which = Slot::side(face)?;
    let item = canonical(one(slot(data, which)??));
    if let Some(expected) = expected {
        if canonical(fastnbt::from_bytes(expected).ok()?) != item {
            return None;
        }
        debit(data, which)?;
    }
    fastnbt::to_bytes(&item).ok()
}

fn extract(take: Take<'_>, transfer: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    let (old, mut data) = load(take.world, take.position)?;
    if old.state != take.state {
        return None;
    }
    let item = pull(&mut data, take.face, take.slot, take.expected)?;
    if take.expected.is_some() && !commit(take.world, take.position, &old, &data, transfer) {
        return None;
    }
    Some(item)
}

fn hopper_cart(output: HopperEntityOutput<'_>) -> Option<Vec<u8>> {
    if output.committed || !is_state(output.state) {
        return None;
    }
    // Pure proposal. The host compares this exact snapshot and the cart's
    // live inventory, then notifies us on success. There is no cached stock.
    let mut data = fastnbt::from_bytes(output.saved).ok()?;
    pull(&mut data, output.face, output.slot, Some(output.item))?;
    fastnbt::to_bytes(&data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(marker: i32) -> Tag {
        Tag::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("Marker".into(), Value::Int(marker))])),
                )])),
            ),
        ])
    }

    #[test]
    fn automation_keeps_side_identity_and_foreign_fields() {
        let mut data = Tag::from([(
            "Template".into(),
            Value::Compound(Tag::from([("Keep".into(), Value::Long(7))])),
        )]);
        push(&mut data, 0, marked(1), 64).unwrap();
        push(&mut data, 1, marked(1), 64).unwrap();
        for face in 2..=5 {
            push(&mut data, face, marked(2), 64).unwrap();
        }
        let before = data.clone();
        let query = pull(&mut data, 1, 0, None).unwrap();
        assert_eq!(data, before);
        assert_eq!(fastnbt::from_bytes::<Tag>(&query).unwrap(), marked(1));
        pull(&mut data, 0, 0, Some(&query)).unwrap();
        assert_eq!(slot(&data, Slot::Template), Some(Some(marked(1))));
        assert_eq!(count(&slot(&data, Slot::Addition).unwrap().unwrap()), 4);
        let Value::Compound(inv) = &data["Template"] else {
            panic!("missing template");
        };
        assert_eq!(inv["Keep"], Value::Long(7));
    }

    #[test]
    fn mismatched_item_bad_slot_or_full_bank_never_mutates_the_proposal() {
        let mut data = Tag::new();
        push(&mut data, 3, marked(1), 1).unwrap();
        let before = data.clone();
        assert!(push(&mut data, 3, marked(1), 1).is_none());
        assert!(push(&mut data, 3, marked(2), 64).is_none());
        assert!(push(&mut data, 6, marked(2), 64).is_none());
        let wrong = fastnbt::to_bytes(&marked(2)).unwrap();
        assert!(pull(&mut data, 3, 0, Some(&wrong)).is_none());
        assert!(pull(&mut data, 3, 1, None).is_none());
        assert_eq!(data, before);
        let bad_bank = Value::Compound(Tag::from([("Size".into(), Value::Int(2))]));
        data.insert("Template".into(), bad_bank.clone());
        assert!(push(&mut data, 0, marked(3), 64).is_none());
        assert_eq!(data["Template"], bad_bank);
    }

    #[test]
    fn a_legacy_unmarked_stack_matches_the_native_empty_patch() {
        let mut plain = marked(1);
        plain.remove("components");
        let mut data = Tag::new();
        set_slot(&mut data, Slot::Template, Some(plain.clone())).unwrap();
        let saved = fastnbt::to_bytes(&canonical(plain)).unwrap();
        pull(&mut data, 0, 0, Some(&saved)).unwrap();
        assert_eq!(slot(&data, Slot::Template), Some(None));
        assert!(pull(&mut data, 0, 0, Some(&saved)).is_none());
    }
}
