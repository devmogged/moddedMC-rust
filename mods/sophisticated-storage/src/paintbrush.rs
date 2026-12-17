//! Portable dye payment for a programmed brush on one placed Storage entity.
use moddedmc_api::{
    content::EntitySnapshot,
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::SlotEdit,
};

use crate::{
    cooking,
    decoration::{self, CUSTOM, DYE_TAGS, PAINTBRUSH, TINTS},
    decoration_parts::{self, NO_TINT},
    filters,
    inventory::{Compound, decode_stack},
    workstation,
};

const BRUSH_CREDIT: &str = "sophisticatedstorage:paintbrush_credit";

pub(crate) fn apply(event: &UseBlock<'_>, saved: &EntitySnapshot) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let held = event.stack.read()?;
    let brush = decode_stack(&held)?;
    if filters::item_id(&brush)? != PAINTBRUSH {
        return None;
    }
    let selected = decoration::item_colors(&brush)?;
    if selected == [NO_TINT; 2] {
        return None;
    }
    // An eligible brush owns this action even when the exact payment cannot clear,
    // rather than falling through to the storage's empty-hand UI.
    let _ = commit(event, saved, held, brush, selected);
    Some(BlockUseResult::Success)
}

fn commit(
    event: &UseBlock<'_>,
    saved: &EntitySnapshot,
    held: Vec<u8>,
    mut brush: Compound,
    selected: [i32; 2],
) -> Option<()> {
    if saved.state != event.state || cooking::count(&brush)? != 1 {
        return None;
    }
    let player = event.player?;
    let selected_slot = player.player_selected_slot()?;
    let hand = if event.main_hand { selected_slot } else { 40 };
    let hand_copy = player.player_inventory_stack(hand)?;
    if hand_copy != held {
        return None;
    }
    let custom = decoration::compound_at_mut(
        decoration::compound_at_mut(&mut brush, "components")?,
        CUSTOM,
    )?;
    let credit = decoration::array(custom, BRUSH_CREDIT, [0; 3])?
        .map(|n| u8::try_from(n).unwrap_or(u8::MAX));
    let mut target: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    let before = decoration::colors(&target, TINTS)?;
    if before == selected {
        return None;
    }
    let tags = moddedmc_api::tags::require().ok()?;
    let mut stock = [0; 3];
    // Only direct physical slots are in this transaction. Nested inventory
    // providers and multi-tag substitutions are separate compatibility work.
    let mut sources = Vec::new();
    for slot in [selected_slot, 40]
        .into_iter()
        .chain((0..36).filter(|&slot| slot != selected_slot))
    {
        if slot == hand {
            continue;
        }
        let Some(raw) = player.player_inventory_stack(slot) else {
            continue;
        };
        let stack = decode_stack(&raw)?;
        let id = filters::item_id(&stack)?;
        let matches = DYE_TAGS.map(|tag| tags.contains("item", tag, id));
        let Some(channel) = matches.iter().position(|&matches| matches) else {
            continue;
        };
        if matches.iter().filter(|&&matches| matches).count() != 1 {
            continue;
        }
        let amount = cooking::count(&stack)?;
        stock[channel] += amount;
        sources.push((slot, raw, stack, channel, amount));
    }
    let plan = decoration_parts::paint_plan(before, selected, credit, stock).ok()?;
    decoration::set_array(custom, BRUSH_CREDIT, plan.remaining_credit.map(i32::from));
    decoration::set_array(&mut target, TINTS, plan.colors);
    let new_brush = cooking::bytes(&brush)?;
    let new_target = cooking::bytes(&target)?;
    let mut owe = plan.dye_items.map(u32::from);
    let mut dyes = Vec::new();
    for (slot, raw, stack, channel, amount) in sources {
        let debit = owe[channel].min(amount);
        if debit == 0 {
            continue;
        }
        owe[channel] -= debit;
        let replacement = if debit == amount {
            Vec::new()
        } else {
            cooking::bytes(&workstation::amount(&stack, amount - debit)?)?
        };
        dyes.push((slot, raw, replacement));
    }
    if owe != [0; 3] {
        return None;
    }
    let mut slots = vec![SlotEdit {
        slot: hand,
        expected: &hand_copy,
        replacement: &new_brush,
    }];
    slots.extend(dyes.iter().map(|(slot, before, after)| SlotEdit {
        slot: *slot,
        expected: before,
        replacement: after,
    }));
    multi_entity_cas::require_player()
        .ok()?
        .compare_player(
            event.world,
            player,
            &slots,
            &[Participant {
                position: event.position,
                expected: saved,
                replacement: &new_target,
            }],
            None,
        )
        .then_some(())
}
