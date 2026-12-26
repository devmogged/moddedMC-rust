//! Real touched cell, independent receiver face, and the unchanged old tables.
use super::{Participant, Pos, SOURCE, Tag, World, containers, read, stack, value};
use fastnbt::Value;

pub(super) fn run(world: World<'_>, expect_single: bool) -> Option<bool> {
    let at = Pos {
        y: SOURCE.y + 1,
        ..SOURCE
    };
    let state = read(world, at)?;
    let before = world.entity_snapshot(SOURCE)?;
    let mut nbt = fastnbt::from_bytes::<Tag>(&before.nbt).ok()?;
    if value(&nbt, "ItemsCount") != Some(1) {
        return Some(false);
    }
    nbt.insert("ItemsCount".into(), Value::Int(0));
    let replacement = fastnbt::to_bytes(&nbt).ok()?;
    let edits = [Participant {
        position: SOURCE,
        expected: &before,
        replacement: &replacement,
    }];
    let offered = stack(1, "Contact Diamond");
    let credits = [containers::BatchCredit {
        slot: 0,
        expected: &[],
        offered: &offered,
    }];
    let new = containers::require_adjacent_mixed_item_batch().ok()?;
    let attempt =
        |contact, view| new.credit(world, at, contact, view, state, true, &credits, &edits);
    let old = [
        containers::require_mixed_item_batch().ok()?,
        containers::require_paired_mixed_item_batch().ok()?,
    ];
    // Only the lower cell pays. The upper view is valid but isn't where the payer is.
    if old
        .iter()
        .any(|table| table.credit(world, at, 1, state, true, &credits, &edits))
        || attempt(1, 1)
        || attempt(5, 1)
        || attempt(0, containers::NO_FACE)
        || attempt(containers::NO_FACE, 1)
    {
        return Some(false);
    }
    let still = world.entity_snapshot(SOURCE)?;
    if still.incarnation != before.incarnation
        || value(&fastnbt::from_bytes::<Tag>(&still.nbt).ok()?, "ItemsCount") != Some(1)
        || containers::require()
            .ok()?
            .at(world, at, 1)?
            .stack(0)
            .is_some()
    {
        return Some(false);
    }
    Some(attempt(0, 1) == expect_single)
}
