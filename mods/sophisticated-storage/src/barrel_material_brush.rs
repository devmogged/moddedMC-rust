//! Material-mode brush: release face costs and journaled physical-slot payment.
use std::collections::BTreeMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::SlotEdit,
};

use crate::{
    barrel_material::{self, Leaves, MATERIALS},
    blocks, controller, cooking, decoration, filters,
    inventory::{Compound, decode_stack},
    packing, workstation,
};

const CREDIT: &str = "sophisticatedstorage:paintbrush_material_credit";
const PARTS_PER_BLOCK: u32 = 24;

fn costs<'a>(before: Leaves<'_>, selected: Leaves<'a>) -> BTreeMap<&'a str, u32> {
    let mut out = BTreeMap::new();
    // Release traversal: inner top trim → top trim → side trim → bottom
    // trim, then top → side → bottom. Only top trim has a cost waiver
    // from its already populated inherited inner trim.
    for (face, weight) in [(6, 1), (5, 1), (1, 4), (3, 1), (4, 3), (0, 12), (2, 3)] {
        if face == 5 && selected[6].is_some() {
            continue;
        }
        if let Some(material) = selected[face]
            && before[face] != Some(material)
        {
            *out.entry(material).or_default() += weight;
        }
    }
    out
}

fn payment(needed: u32, credit: u32) -> Option<(u32, u32)> {
    if credit >= PARTS_PER_BLOCK {
        return None;
    }
    let items = needed.saturating_sub(credit).div_ceil(PARTS_PER_BLOCK);
    Some((items, credit + items * PARTS_PER_BLOCK - needed))
}

pub(crate) fn apply(
    event: &UseBlock<'_>,
    saved: &EntitySnapshot,
    network: bool,
) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let mut held = event.stack.read()?;
    let stack = decode_stack(&held)?;
    if filters::item_id(&stack)? != decoration::PAINTBRUSH {
        return None;
    }
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get(decoration::CUSTOM)? else {
        return None;
    };
    let Some(materials) = custom.get(MATERIALS) else {
        return None;
    };
    // Material mode takes precedence over dyes, even for malformed selections.
    let Value::Compound(materials) = materials else {
        return Some(BlockUseResult::Success);
    };
    let Some(selected) = barrel_material::inflate(materials) else {
        return Some(BlockUseResult::Success);
    };
    if event.state != saved.state {
        return Some(BlockUseResult::Success);
    }
    if network
        && event
            .player
            .is_some_and(|player| player.flags() & moddedmc_api::abi::ENTITY_SNEAKING != 0)
    {
        // The release paints only the controller's own simple material
        // while crouched. That holder lifecycle is not implemented here.
        return Some(BlockUseResult::Success);
    }
    if network {
        for position in controller::network(event.world, event.position, &saved.nbt) {
            let Some(target) = event.world.entity_snapshot(position) else {
                continue;
            };
            if let Some(next) = commit(event, position, &target, &held, selected) {
                held = next;
            }
        }
    } else {
        let _ = commit(event, event.position, saved, &held, selected);
    }
    Some(BlockUseResult::Success)
}

fn commit(
    event: &UseBlock<'_>,
    position: Pos,
    saved: &EntitySnapshot,
    held: &[u8],
    selected: Leaves<'_>,
) -> Option<Vec<u8>> {
    if blocks::storage(saved.state)?.family != blocks::Family::Barrel
        || packing::is_packed_bytes(&saved.nbt)
    {
        return None;
    }
    let mut target: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    let before = match target.get(MATERIALS) {
        None => [None; 7],
        Some(Value::Compound(data)) => barrel_material::inflate(data)?,
        _ => return None,
    };
    if before == selected {
        return None;
    }
    let mut brush = decode_stack(held)?;
    if cooking::count(&brush)? != 1 {
        return None;
    }
    let player = event.player?;
    let active = player.player_selected_slot()?;
    let hand = if event.main_hand { active } else { 40 };
    let exact_hand = player.player_inventory_stack(hand)?;
    if exact_hand != held {
        return None;
    }
    let data = decoration::compound_at_mut(
        decoration::compound_at_mut(&mut brush, "components")?,
        decoration::CUSTOM,
    )?;
    let credit = decoration::compound_at_mut(data, CREDIT)?;
    let mut owe = BTreeMap::new();
    for (id, needed) in costs(before, selected) {
        let stored = match credit.get(id) {
            None => 0,
            Some(Value::Int(n)) => u32::try_from(*n).ok()?,
            _ => return None,
        };
        let (items, next) = payment(needed, stored)?;
        if next == 0 {
            credit.remove(id);
        } else {
            credit.insert(id.into(), Value::Int(next as i32));
        }
        if items != 0 {
            owe.insert(id, items);
        }
    }
    let mut edits = Vec::new();
    for slot in [active, 40]
        .into_iter()
        .chain((0..36).filter(|&slot| slot != active))
        .filter(|&slot| slot != hand)
    {
        if owe.values().all(|&n| n == 0) {
            break;
        }
        let Some(raw) = player.player_inventory_stack(slot) else {
            continue;
        };
        let stack = decode_stack(&raw)?;
        let Some(quantity) = owe.get_mut(filters::item_id(&stack)?) else {
            continue;
        };
        let amount = cooking::count(&stack)?;
        let debit = amount.min(*quantity);
        if debit == 0 {
            continue;
        }
        *quantity -= debit;
        let replacement = if debit == amount {
            Vec::new()
        } else {
            cooking::bytes(&workstation::amount(&stack, amount - debit)?)?
        };
        edits.push((slot, raw, replacement));
    }
    if owe.values().any(|&n| n != 0) {
        return None;
    }
    target.insert(
        MATERIALS.into(),
        Value::Compound(barrel_material::compact(selected)),
    );
    decoration::set_array(&mut target, decoration::TINTS, [-1; 2]);
    let new_target = cooking::bytes(&target)?;
    let new_brush = cooking::bytes(&brush)?;
    let mut slots = vec![SlotEdit {
        slot: hand,
        expected: &exact_hand,
        replacement: &new_brush,
    }];
    slots.extend(edits.iter().map(|(slot, before, after)| SlotEdit {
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
                position,
                expected: saved,
                replacement: &new_target,
            }],
            None,
        )
        .then_some(new_brush)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_faces_and_inherited_top_trim_are_not_billed() {
        let mut before = [None; 7];
        before[0] = Some("minecraft:stone");
        assert_eq!(
            costs(before, [Some("minecraft:stone"); 7]),
            BTreeMap::from([("minecraft:stone", 12)])
        );
        assert_eq!(
            costs([None; 7], [Some("minecraft:stone"); 7])["minecraft:stone"],
            24
        );
    }

    #[test]
    fn credit_and_whole_block_input_are_exact() {
        assert_eq!(payment(18, 0), Some((1, 6)));
        assert_eq!(payment(18, 6), Some((1, 12)));
        assert_eq!(payment(4, 12), Some((0, 8)));
        assert_eq!(payment(1, 24), None);
    }
}
