use super::{
    Action, ContainerPayment, ContainerSource, Entity, Participant, Runtime, SlotEdit, Stack,
    StackEdit, catalogue, player_storage, player_transactions,
};

/// Atomically publish one exact item transform with its authorized cell edits,
/// and any normal Wireless device debit. The selected slot always guards the
/// handled menu even when it does not supply either changed item.
pub(crate) fn settle_container_menu(
    api: Runtime,
    ctx: &Action<'_>,
    entity: Entity<'_>,
    source: ContainerSource<'_>,
    replacement: &[u8],
    cells: &[Participant<'_>],
    charge: Option<&crate::wireless_energy::Charge>,
) -> Option<()> {
    let world = ctx.world;
    let snapshot = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(entity)?;
    let charge = charge.map(|charge| SlotEdit {
        slot: charge.slot,
        expected: &charge.before,
        replacement: &charge.after,
    });
    let stacked = stacked_remainder(
        api,
        &snapshot,
        source,
        replacement,
        charge.as_ref().map(|edit| edit.slot),
    )?;
    let (mut slots, cursor_after) =
        container_menu_edits(&snapshot, source, replacement, charge, stacked.as_ref())?;
    let overflow = stacked.as_ref().is_some_and(StackedRemainder::drops);
    if overflow {
        fence_overflow_inventory(&snapshot, &mut slots)?;
    }
    let dropped = [replacement];
    let edit = moddedmc_api::multi_entity_cas::MenuEdit {
        menu: (api.matrix_kind, ctx.inventory),
        selected: snapshot.selected,
        cursor: StackEdit {
            expected: source.cursor,
            replacement: cursor_after,
        },
        slots: &slots,
        cells,
        archive: None,
        drops: if overflow { &dropped } else { &[] },
    };
    let settled = if overflow {
        moddedmc_api::multi_entity_cas::require_catalogue_overflow()
            .ok()?
            .compare(world, entity, edit)
    } else {
        let settlement = if catalogue::typed_fluids(ctx.inventory) {
            moddedmc_api::multi_entity_cas::require_catalogue_menu()
        } else {
            moddedmc_api::multi_entity_cas::require_menu()
        }
        .ok()?;
        settlement.compare(world, entity, edit)
    };
    if !settled {
        ctx.player
            .action_bar("Fluid transfer not committed; no fluid or container was spent");
    }
    settled.then_some(())
}

/// The carried device owns the storage and the FE inside its physical stack.
pub(crate) fn settle_held_container_menu(
    api: Runtime,
    ctx: &Action<'_>,
    entity: Entity<'_>,
    source: ContainerSource<'_>,
    replacement: &[u8],
    device: SlotEdit<'_>,
) -> Option<()> {
    let snapshot = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(entity)?;
    let stacked = stacked_remainder(api, &snapshot, source, replacement, Some(device.slot))?;
    let (mut slots, cursor_after) = container_menu_edits(
        &snapshot,
        source,
        replacement,
        Some(device),
        stacked.as_ref(),
    )?;
    let menu = (api.matrix_kind, ctx.inventory);
    let cursor = StackEdit {
        expected: source.cursor,
        replacement: cursor_after,
    };
    if stacked.as_ref().is_some_and(StackedRemainder::drops) {
        fence_overflow_inventory(&snapshot, &mut slots)?;
        return moddedmc_api::multi_entity_cas::require_catalogue_overflow()
            .ok()?
            .compare(
                ctx.world,
                entity,
                moddedmc_api::multi_entity_cas::MenuEdit {
                    menu,
                    selected: snapshot.selected,
                    cursor,
                    slots: &slots,
                    cells: &[],
                    archive: None,
                    drops: &[replacement],
                },
            )
            .then_some(());
    }
    moddedmc_api::multi_entity_cas::require_menu_player()
        .ok()?
        .compare(
            ctx.world,
            entity,
            moddedmc_api::multi_entity_cas::PlayerMenuEdit {
                menu,
                selected: snapshot.selected,
                cursor,
                slots: &slots,
            },
        )
        .then_some(())
}

/// A ground remainder is valid only while all possible inventory destinations
/// still match the snapshot that found no room. Never add armor or a second copy
/// of a source, device, or selected-slot guard.
fn fence_overflow_inventory<'a>(
    snapshot: &'a player_transactions::InventorySnapshot,
    guards: &mut Vec<SlotEdit<'a>>,
) -> Option<()> {
    for (slot, raw) in snapshot.slots.get(..36)?.iter().enumerate() {
        let slot = slot as u32;
        if !guards.iter().any(|guard| guard.slot == slot) {
            guards.push(SlotEdit {
                slot,
                expected: raw,
                replacement: raw,
            });
        }
    }
    Some(())
}

struct StackedRemainder {
    original_slot: Vec<u8>,
    result: Option<player_storage::Edit>,
}

impl StackedRemainder {
    fn drops(&self) -> bool {
        self.result.is_none()
    }
}

fn stacked_remainder(
    api: Runtime,
    snapshot: &player_transactions::InventorySnapshot,
    source: ContainerSource<'_>,
    replacement: &[u8],
    device_slot: Option<u32>,
) -> Option<Option<StackedRemainder>> {
    if !matches!(source.payment, ContainerPayment::Container) {
        return Some(None);
    }
    let original = Stack::parse(source.observed())?;
    if original.count == 1 {
        return Some(None);
    }
    let result = Stack::parse(replacement).filter(|stack| stack.count == 1)?;
    let limit = api.stacks.info(replacement)?.max_count;
    let inventory: Vec<_> = snapshot
        .slots
        .get(..36)?
        .iter()
        .enumerate()
        .map(|(slot, raw)| {
            if source.physical.is_some_and(|(origin, _)| origin == slot)
                || device_slot == Some(slot as u32)
            {
                // A present but empty byte image is neither an empty destination
                // nor a merge match. These two participants have separate writes.
                Some(Vec::new())
            } else {
                (!raw.is_empty()).then(|| raw.clone())
            }
        })
        .collect();
    if limit == 0 {
        return None;
    }
    let result = match player_storage::plan_up_to(&inventory, &result, limit) {
        Some((mut edits, 1)) if edits.len() == 1 => edits.pop(),
        Some(_) => return None,
        None => None,
    };
    Some(Some(StackedRemainder {
        original_slot: original.with_count(original.count.checked_sub(1)?)?,
        result,
    }))
}

fn container_menu_edits<'a>(
    snapshot: &'a player_transactions::InventorySnapshot,
    source: ContainerSource<'a>,
    replacement: &'a [u8],
    device: Option<SlotEdit<'a>>,
    stacked: Option<&'a StackedRemainder>,
) -> Option<(Vec<SlotEdit<'a>>, &'a [u8])> {
    let selected = usize::from(snapshot.selected);
    if source.cursor != snapshot.cursor.as_slice() {
        return None;
    }
    let mut slots = vec![SlotEdit {
        slot: selected as u32,
        expected: snapshot.slots.get(selected)?,
        replacement: snapshot.slots.get(selected)?,
    }];
    let mut set = |i: usize, before: &'a [u8], after: &'a [u8]| {
        let edit = SlotEdit {
            slot: i as u32,
            expected: before,
            replacement: after,
        };
        if i == selected {
            slots[0] = edit;
        } else {
            slots.push(edit);
        }
    };
    let cursor_after = if let Some((index, raw)) = source.physical {
        let saved = snapshot.slots.get(index)?;
        if raw != saved.as_slice() {
            return None;
        }
        let (source_after, output, cursor) = if let ContainerPayment::CarriedBucket {
            remaining,
            to_inventory,
        } = source.payment
        {
            if !source.cursor.is_empty() {
                return None;
            }
            if to_inventory {
                // Simulate consuming one empty before offering the whole filled
                // variant. A full inventory still fits when that frees its slot.
                let dest = snapshot.slots[..36]
                    .iter()
                    .enumerate()
                    .position(|(i, raw)| {
                        if i == index {
                            remaining.is_empty()
                        } else {
                            raw.is_empty()
                        }
                    })?;
                if dest == index {
                    (replacement, None, source.cursor)
                } else {
                    (remaining, Some(dest), source.cursor)
                }
            } else {
                (remaining, None, replacement)
            }
        } else {
            (
                stacked.map_or(replacement, |plan| plan.original_slot.as_slice()),
                None,
                source.cursor,
            )
        };
        set(index, saved, source_after);
        if let Some(dest) = output {
            set(dest, &snapshot.slots[dest], replacement);
        }
        cursor
    } else {
        stacked.map_or(replacement, |plan| plan.original_slot.as_slice())
    };
    if let Some(output) = stacked.and_then(|plan| plan.result.as_ref()) {
        set(output.slot as usize, &output.before, &output.after);
    }
    if let Some(device) = device {
        if source
            .physical
            .is_some_and(|(index, _)| index == device.slot as usize)
        {
            return None;
        }
        if device.slot as usize == selected {
            slots[0] = device;
        } else {
            slots.push(device);
        }
    }
    Some((slots, cursor_after))
}
