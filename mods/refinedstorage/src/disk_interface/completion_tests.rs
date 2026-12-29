use super::*;

#[test]
fn stack_work_admission_does_not_depend_on_contested_resource_order() -> Result<(), &'static str> {
    let iron = Stack::of("minecraft:iron_ingot").ok_or("iron")?;
    let gold = Stack::of("minecraft:gold_ingot").ok_or("gold")?;
    let dirt = Stack::of("minecraft:dirt").ok_or("dirt")?;
    let rows = [
        disk::Record {
            sample: iron.clone(),
            count: 35,
        },
        disk::Record {
            sample: dirt,
            count: 4,
        },
        disk::Record {
            sample: gold,
            count: 29,
        },
    ];
    let admitted = |item: &Stack| item.id != "minecraft:dirt";
    let paid = stack_work_rows(&rows, 64, 64, admitted).ok_or("whole rows")?;
    assert_eq!(paid.len(), 2);
    assert_eq!(paid.iter().map(|row| row.count).sum::<u64>(), 64);
    let reverse = [rows[2].clone(), rows[1].clone(), rows[0].clone()];
    let reversed = stack_work_rows(&reverse, 64, 64, admitted).ok_or("reverse")?;
    assert_eq!(reversed.len(), 2);
    assert_eq!(reversed.iter().map(|row| row.count).sum::<u64>(), 64);
    assert!(reversed[0].sample.same_item(&paid[1].sample));
    assert!(reversed[1].sample.same_item(&paid[0].sample));
    assert!(stack_work_rows(&rows, 63, 64, admitted).is_none());
    assert!(stack_work_rows(&rows, 64, 63, admitted).is_none());
    assert!(stack_work_rows(&rows, 64, 64, |_| true).is_none());
    assert!(stack_work_rows(&rows, 64, 64, |item| item.same_item(&iron)).is_none());
    let duplicate = [
        disk::Record {
            sample: iron.clone(),
            count: 1,
        },
        disk::Record {
            sample: iron,
            count: 1,
        },
    ];
    assert!(stack_work_rows(&duplicate, 64, 64, |_| true).is_none());
    Ok(())
}

#[test]
fn native_stack_room_requires_one_exact_matching_partial_slot() -> Result<(), &'static str> {
    let marked = |mark: i32, count| {
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String("minecraft:diamond".into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        Value::Compound(Compound::from([("mark".into(), Value::Int(mark))])),
                    )])),
                ),
            ]))
            .ok()?,
        )
    };
    let sample = marked(7, 1).ok_or("sample")?;
    let matching = marked(7, 29).ok_or("matching slot")?;
    let other_mark = marked(8, 2).ok_or("other mark")?;
    let full = marked(7, 64).ok_or("full")?;
    let rows = [(0, other_mark), (1, matching.clone()), (2, full)];
    assert_eq!(
        unique_native_stack_room(&rows, &sample, 35).map(|row| row.0),
        Some(1)
    );
    assert!(unique_native_stack_room(&rows, &sample, 36).is_none());
    assert!(unique_native_stack_room(&rows, &sample, 0).is_none());
    assert!(unique_native_stack_room(&rows, &sample, 65).is_none());
    let competing = [(1, matching.clone()), (3, matching)];
    assert!(unique_native_stack_room(&competing, &sample, 1).is_none());
    let malformed = [(1, marked(7, 65).ok_or("malformed")?)];
    assert!(unique_native_stack_room(&malformed, &sample, 1).is_none());
    Ok(())
}

#[test]
fn complete_owned_stack_extract_ejects_paid_disk_without_losing_full_tray()
-> Result<(), &'static str> {
    let empty = marked_disk(41, 0).ok_or("empty")?;
    let paid = marked_disk(41, 64).ok_or("paid")?;
    let occupied = marked_disk(42, 1).ok_or("occupied")?;
    let mut state = Interface {
        extract: true,
        ..Interface::default()
    };
    state.disks[0] = Some(empty.clone());
    state.disks[INPUTS] = Some(occupied.clone());
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::TransferComplete(paid.clone(), 1)),
        Some(Some(1))
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[INPUTS]
            .as_ref()
            .is_some_and(|item| item.raw == occupied.raw)
    );
    assert!(
        state.disks[INPUTS + 1]
            .as_ref()
            .is_some_and(|item| item.raw == paid.raw)
    );
    state.disks[0] = Some(empty);
    for slot in &mut state.disks[INPUTS..] {
        *slot = Some(occupied.clone());
    }
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::TransferComplete(paid.clone(), 2)),
        Some(Some(2))
    );
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|item| item.raw == paid.raw)
    );
    assert!(
        state.disks[INPUTS..]
            .iter()
            .all(|slot| slot.as_ref().is_some_and(|item| item.raw == occupied.raw))
    );
    state.disks[SLOTS - 1] = None;
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::<u8>::Ready),
        Some(None)
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[SLOTS - 1]
            .as_ref()
            .is_some_and(|item| item.raw == paid.raw)
    );
    Ok(())
}

fn marked_disk(marker: i32, amount: u64) -> Option<Stack> {
    let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "refinedstorage:1k_storage_disk",
        "count": 1i32,
        "components": {"minecraft:custom_data": {"CompletionDisk": marker}}
    }))
    .ok()?;
    let original = Stack::parse(&bytes)?;
    let mut contents = disk::Disk::empty(disk::Tier::OneK);
    if amount != 0 {
        contents.items.push(disk::Record {
            sample: Stack::of("minecraft:diamond")?,
            count: amount,
        });
    }
    disk::replace_cartridge_contents(&original, &contents)
}

#[test]
fn paid_item_insert_completes_into_first_free_output() -> Result<(), &'static str> {
    let full = marked_disk(1, 2).ok_or("full")?;
    let partial = marked_disk(1, 1).ok_or("partial")?;
    let empty = marked_disk(1, 0).ok_or("empty")?;
    let other = marked_disk(2, 0).ok_or("other")?;
    let mut state = Interface::default();
    state.disks[0] = Some(full);
    state.disks[3] = Some(other.clone());
    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 7));
    assert_eq!(paid, Some(Some(7)));
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == partial.raw)
    );
    assert!(state.disks[4].is_none());
    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(empty.clone(), 8));
    assert_eq!(paid, Some(Some(8)));
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[3]
            .as_ref()
            .is_some_and(|stack| stack.raw == other.raw)
    );
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == empty.raw)
    );
    assert!(state.disks[5].is_none());
    Ok(())
}

#[test]
fn paid_item_insert_with_full_tray_keeps_cartridge_until_space() -> Result<(), &'static str> {
    let full = marked_disk(1, 1).ok_or("full")?;
    let empty = marked_disk(1, 0).ok_or("empty")?;
    let mut state = Interface::default();
    state.disks[0] = Some(full);
    for (slot, disk) in state.disks.iter_mut().enumerate().skip(INPUTS) {
        *disk = Some(marked_disk(slot as i32, 0).ok_or("output")?);
    }
    let tray = state.disks[INPUTS..].to_vec();
    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(empty.clone(), 9));
    assert_eq!(paid, Some(Some(9)));
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == empty.raw)
    );
    assert!(
        state.disks[INPUTS..]
            .iter()
            .zip(&tray)
            .all(|(left, right)| {
                left.as_ref()
                    .zip(right.as_ref())
                    .is_some_and(|(left, right)| left.raw == right.raw)
            })
    );
    state.disks[4] = None;
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::<u32>::Ready),
        Some(None)
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == empty.raw)
    );
    Ok(())
}

fn marked_fluid_disk(marker: i32, water: u64, lava: u64) -> Option<Stack> {
    let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "refinedstorage:64b_fluid_storage_disk",
        "count": 1i32,
        "components": {"minecraft:custom_data": {"CompletionDisk": marker}}
    }))
    .ok()?;
    let original = Stack::parse(&bytes)?;
    let mut contents = disk::Disk::empty(disk::Tier::Fluid64);
    for (id, amount) in [("minecraft:water", water), ("minecraft:lava", lava)] {
        if amount != 0 {
            contents.fluids.push(fluid_storage::Record {
                resource: Resource {
                    id: id.into(),
                    components: Compound::new(),
                },
                amount,
            });
        }
    }
    disk::replace_cartridge_contents(&original, &contents)
}

#[test]
fn paid_fluid_insert_completes_with_filtered_remainder() -> Result<(), &'static str> {
    let full = marked_fluid_disk(1, 2_000, 1_000).ok_or("full")?;
    let partial = marked_fluid_disk(1, 1_000, 1_000).ok_or("partial")?;
    let completed = marked_fluid_disk(1, 0, 1_000).ok_or("completed")?;
    let other = marked_fluid_disk(2, 0, 0).ok_or("other")?;
    let mut state = Interface::default();
    state.policy.allowlist = true;
    state.fluid_filters[0] = Some(Resource {
        id: "minecraft:water".into(),
        components: Compound::new(),
    });
    state.disks[0] = Some(full);
    state.disks[3] = Some(other.clone());

    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 7));
    assert_eq!(paid, Some(Some(7)));
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == partial.raw)
    );
    assert!(state.disks[4].is_none());

    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(completed.clone(), 8));
    assert_eq!(paid, Some(Some(8)));
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[3]
            .as_ref()
            .is_some_and(|stack| stack.raw == other.raw)
    );
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == completed.raw)
    );
    assert!(state.disks[5].is_none());
    assert_eq!(state.disks.iter().flatten().count(), 2);
    let contents =
        disk::load_cartridge(state.disks[4].as_ref().ok_or("output")?).ok_or("contents")?;
    assert_eq!(contents.fluids.len(), 1);
    assert_eq!(contents.fluids[0].resource.id, "minecraft:lava");
    assert_eq!(contents.fluids[0].amount, 1_000);
    Ok(())
}

#[test]
fn paid_fluid_insert_with_full_tray_keeps_cartridge_until_space() -> Result<(), &'static str> {
    let full = marked_fluid_disk(1, 1_000, 0).ok_or("full")?;
    let empty = marked_fluid_disk(1, 0, 0).ok_or("empty")?;
    let mut state = Interface::default();
    state.disks[0] = Some(full);
    for (slot, disk) in state.disks.iter_mut().enumerate().skip(INPUTS) {
        *disk = Some(marked_fluid_disk(slot as i32, 0, 0).ok_or("output")?);
    }
    let tray = state.disks[INPUTS..].to_vec();
    let paid = state.prepare_work(|_, _, _| InputResult::Transfer(empty.clone(), 9));
    assert_eq!(paid, Some(Some(9)));
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == empty.raw)
    );
    assert!(
        state.disks[INPUTS..]
            .iter()
            .zip(&tray)
            .all(|(left, right)| {
                left.as_ref()
                    .zip(right.as_ref())
                    .is_some_and(|(left, right)| left.raw == right.raw)
            })
    );
    state.disks[4] = None;
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::<u32>::Ready),
        Some(None)
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == empty.raw)
    );

    Ok(())
}

#[test]
fn paid_fluid_extract_completes_when_finite_cartridge_becomes_full() -> Result<(), &'static str> {
    let before = marked_fluid_disk(3, 62_000, 0).ok_or("extract input")?;
    let partial = marked_fluid_disk(3, 63_000, 0).ok_or("extract partial")?;
    let full = marked_fluid_disk(3, 64_000, 0).ok_or("extract full")?;
    let other = marked_fluid_disk(4, 0, 0).ok_or("other output")?;
    let mut state = Interface {
        extract: true,
        ..Default::default()
    };
    state.disks[0] = Some(before);
    state.disks[3] = Some(other.clone());
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 10)),
        Some(Some(10))
    );
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == partial.raw)
    );
    assert!(state.disks[4].is_none());
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::Transfer(full.clone(), 11)),
        Some(Some(11))
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[3]
            .as_ref()
            .is_some_and(|stack| stack.raw == other.raw)
    );
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == full.raw)
    );
    assert!(state.disks[5].is_none());
    assert_eq!(state.disks.iter().flatten().count(), 2);
    Ok(())
}

#[test]
fn paid_item_extract_completes_when_finite_cartridge_becomes_full() -> Result<(), &'static str> {
    let before = marked_disk(5, 1_016).ok_or("extract input")?;
    let partial = marked_disk(5, 1_020).ok_or("extract partial")?;
    let full = marked_disk(5, 1_024).ok_or("extract full")?;
    let other = marked_disk(6, 0).ok_or("other output")?;
    let mut state = Interface {
        extract: true,
        ..Default::default()
    };
    state.disks[0] = Some(before);
    state.disks[3] = Some(other.clone());
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 12)),
        Some(Some(12))
    );
    assert!(
        state.disks[0]
            .as_ref()
            .is_some_and(|stack| stack.raw == partial.raw)
    );
    assert!(state.disks[4].is_none());
    assert_eq!(
        state.prepare_work(|_, _, _| InputResult::Transfer(full.clone(), 13)),
        Some(Some(13))
    );
    assert!(state.disks[0].is_none());
    assert!(
        state.disks[3]
            .as_ref()
            .is_some_and(|stack| stack.raw == other.raw)
    );
    assert!(
        state.disks[4]
            .as_ref()
            .is_some_and(|stack| stack.raw == full.raw)
    );
    assert!(state.disks[5].is_none());
    assert_eq!(state.disks.iter().flatten().count(), 2);
    Ok(())
}

#[test]
fn paid_full_extract_waits_for_space_and_creative_is_not_full() -> Result<(), &'static str> {
    for (before, full) in [
        (marked_disk(7, 1_020), marked_disk(7, 1_024)),
        (
            marked_fluid_disk(7, 63_000, 0),
            marked_fluid_disk(7, 64_000, 0),
        ),
    ] {
        let before = before.ok_or("extract input")?;
        let full = full.ok_or("extract full")?;
        let mut state = Interface {
            extract: true,
            ..Default::default()
        };
        state.disks[0] = Some(before);
        for (slot, disk) in state.disks.iter_mut().enumerate().skip(INPUTS) {
            *disk = Some(marked_disk(slot as i32, 0).ok_or("output")?);
        }
        let tray = state.disks[INPUTS..].to_vec();
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::Transfer(full.clone(), 14)),
            Some(Some(14))
        );
        assert!(
            state.disks[0]
                .as_ref()
                .is_some_and(|stack| stack.raw == full.raw)
        );
        assert!(
            state.disks[INPUTS..]
                .iter()
                .zip(&tray)
                .all(|(left, right)| {
                    left.as_ref()
                        .zip(right.as_ref())
                        .is_some_and(|(left, right)| left.raw == right.raw)
                })
        );
        state.disks[4] = None;
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::<u32>::Ready),
            Some(None)
        );
        assert!(state.disks[0].is_none());
        assert!(
            state.disks[4]
                .as_ref()
                .is_some_and(|stack| stack.raw == full.raw)
        );
    }

    for tier in [disk::Tier::Creative, disk::Tier::FluidCreative] {
        let mut contents = disk::Disk::empty(tier);
        let before = Stack::parse(&disk::cartridge_item(&contents).ok_or("creative input bytes")?)
            .ok_or("creative input")?;
        if tier.fluid() {
            contents.fluids.push(fluid_storage::Record {
                resource: Resource {
                    id: "minecraft:water".into(),
                    components: Compound::new(),
                },
                amount: 1_000,
            });
        } else {
            contents.items.push(disk::Record {
                sample: Stack::of("minecraft:diamond").ok_or("sample")?,
                count: 4,
            });
        }
        let partial =
            disk::replace_cartridge_contents(&before, &contents).ok_or("creative paid")?;
        let mut state = Interface {
            extract: true,
            ..Default::default()
        };
        state.disks[0] = Some(before);
        assert!(!cartridge_ready(&contents, &state));
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 15)),
            Some(Some(15))
        );
        assert!(
            state.disks[0]
                .as_ref()
                .is_some_and(|stack| stack.raw == partial.raw)
        );
        assert!(state.disks[INPUTS..].iter().all(Option::is_none));
    }
    Ok(())
}

#[test]
fn owned_stack_extract_admits_only_payment_of_a_complete_sole_eligible_row()
-> Result<(), &'static str> {
    let iron = Stack::of("minecraft:iron_ingot").ok_or("iron")?;
    let dirt = Stack::of("minecraft:dirt").ok_or("dirt")?;
    let rows = [
        disk::Record {
            sample: iron.clone(),
            count: 7,
        },
        disk::Record {
            sample: dirt,
            count: 64,
        },
    ];
    let admitted = |item: &Stack| item.same_item(&iron);
    let planned = bounded_stack_work_rows(&rows, 64, 64, true, admitted).ok_or("sole row")?;
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].count, 7);
    assert!(planned[0].sample.same_item(&iron));
    // Existing insert/native Barrel admission remains multi-row only.
    assert!(stack_work_rows(&rows, 64, 64, admitted).is_none());
    assert!(bounded_stack_work_rows(&rows, 6, 64, true, admitted).is_none());
    assert!(bounded_stack_work_rows(&rows, 64, 6, true, admitted).is_none());
    assert!(bounded_stack_work_rows(&rows, 64, 64, true, |_| false).is_none());
    assert!(bounded_stack_work_rows(&rows, 64, 64, true, |_| true).is_none());
    let duplicate = [rows[0].clone(), rows[0].clone()];
    assert!(bounded_stack_work_rows(&duplicate, 64, 64, true, admitted).is_none());
    Ok(())
}

#[test]
fn paid_owned_single_extract_rechecks_the_exact_staged_source_before_ejecting()
-> Result<(), &'static str> {
    let iron = Stack::of("minecraft:iron_ingot").ok_or("iron")?;
    let dirt = Stack::of("minecraft:dirt").ok_or("dirt")?;
    let gold = Stack::of("minecraft:gold_ingot").ok_or("gold")?;
    let empty = marked_disk(57, 0).ok_or("empty cartridge")?;
    let mut state = Interface {
        extract: true,
        ..Interface::default()
    };
    state
        .policy
        .upgrades
        .push(Stack::of("refinedstorage:stack_upgrade").ok_or("stack upgrade")?);
    assert!(state.policy.filters.set(0, Some(&dirt)));
    let mut source = disk::Disk::empty(disk::Tier::OneK);
    assert_eq!(source.insert(&iron, 7), 7);
    assert_eq!(source.insert(&dirt, 4), 4);
    let mut cartridge = disk::load_cartridge(&empty).ok_or("cartridge")?;
    assert_eq!(transfer_quota(&cartridge, &state.policy), 64);
    assert!(!owned_extract_ready(&cartridge, &source, &state, |_| true));

    // A partially paid sole row still has eligible source stock.
    let mut partial = source.clone();
    assert_eq!(partial.withdraw(&iron, 6), 6);
    assert!(!owned_extract_ready(&cartridge, &partial, &state, |_| true));
    assert_eq!(source.withdraw(&iron, 7), 7);
    assert_eq!(cartridge.insert(&iron, 7), 7);
    assert!(cartridge.remaining() > 0);
    assert_eq!(source.used(), 4);
    assert!(owned_extract_ready(&cartridge, &source, &state, |_| true));
    let mut other = source.clone();
    assert_eq!(other.insert(&gold, 1), 1);
    assert!(!owned_extract_ready(&cartridge, &other, &state, |_| true));

    let paid = disk::replace_cartridge_contents(&empty, &cartridge).ok_or("paid cartridge")?;
    let occupied = marked_disk(58, 1).ok_or("occupied")?;
    let complete = |state: &Interface| {
        if owned_extract_ready(&cartridge, &source, state, |_| true) {
            InputResult::TransferComplete(paid.clone(), ())
        } else {
            InputResult::Transfer(paid.clone(), ())
        }
    };
    state.disks[0] = Some(empty.clone());
    state.disks[INPUTS] = Some(occupied.clone());
    assert_eq!(
        state.prepare_work(|_, _, state| complete(state)),
        Some(Some(()))
    );
    assert!(state.disks[0].is_none());
    assert_eq!(state.disks[INPUTS].as_ref().unwrap().raw, occupied.raw);
    assert_eq!(state.disks[INPUTS + 1].as_ref().unwrap().raw, paid.raw);

    state.disks[0] = Some(empty);
    for slot in &mut state.disks[INPUTS..] {
        *slot = Some(occupied.clone());
    }
    assert_eq!(
        state.prepare_work(|_, _, state| complete(state)),
        Some(Some(()))
    );
    assert_eq!(state.disks[0].as_ref().unwrap().raw, paid.raw);
    assert!(
        state.disks[INPUTS..]
            .iter()
            .all(|slot| slot.as_ref().is_some_and(|item| item.raw == occupied.raw))
    );
    Ok(())
}
