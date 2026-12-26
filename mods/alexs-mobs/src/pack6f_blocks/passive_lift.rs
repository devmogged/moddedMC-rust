//! One passive upstairs inventory. The payer is underneath, but the released
//! Capsid asks for the receiver's UP view. These are deliberately separate.
use super::{Capsid, CapsidRise, EntitySnapshot, Participant, Pos, UpperReceiver, World};
use crate::MobNbt;
use fastnbt::Value;
use moddedmc_api::{containers, stacks};

pub(super) fn single_inventory(selector: &str) -> bool {
    let (kind, properties) = selector.split_once('[').unwrap_or((selector, ""));
    kind == "minecraft:barrel"
        || matches!(kind, "minecraft:chest" | "minecraft:trapped_chest")
            && properties
                .strip_suffix(']')
                .is_some_and(|fields| fields.split(',').any(|p| p == "type=single"))
}

struct Piece {
    slot: u32,
    expected: Vec<u8>,
    accepted: u32,
}

/// Plan in handler order, retaining all custody unless every unit fits. The
/// caller only simulates during planning; it commits the resulting credits once.
fn try_plan(
    count: u32,
    slots: u32,
    mut simulate: impl FnMut(u32, u32) -> Option<(Vec<u8>, u32)>,
) -> Result<Option<Vec<Piece>>, ()> {
    if count == 0 || slots != 27 {
        return Err(());
    }
    let mut left = count;
    let mut pieces = Vec::new();
    for slot in 0..slots {
        let (expected, remainder) = simulate(slot, left).ok_or(())?;
        let accepted = left.checked_sub(remainder).ok_or(())?;
        if accepted != 0 {
            pieces.push(Piece {
                slot,
                expected,
                accepted,
            });
        }
        left = remainder;
        if left == 0 {
            return Ok(Some(pieces));
        }
    }
    Ok(None)
}

#[cfg(test)]
fn plan(
    count: u32,
    slots: u32,
    simulate: impl FnMut(u32, u32) -> Option<(Vec<u8>, u32)>,
) -> Option<Vec<Piece>> {
    try_plan(count, slots, simulate).ok().flatten()
}

fn counted(original: &MobNbt, count: u32) -> Option<Vec<u8>> {
    let mut stack = original.clone();
    stack.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&stack).ok()
}

pub(super) fn tick(
    world: World<'_>,
    rise: &mut CapsidRise,
    (pos, lower, source): (Pos, &EntitySnapshot, &Capsid),
    (above, state): (Pos, u32),
) {
    if rise.advance(lower.incarnation, UpperReceiver::PassiveInventory) {
        let _outcome = offer(world, (pos, lower, source), (above, state));
    }
}

/// Ok(true) is a committed full payment, Ok(false) an actual capacity refusal.
/// An unavailable/changed receiver or rejected commit is not evidence of a full inventory.
pub(super) fn offer(
    world: World<'_>,
    (pos, lower, source): (Pos, &EntitySnapshot, &Capsid),
    (above, state): (Pos, u32),
) -> Result<bool, ()> {
    const DOWN: u8 = 0;
    const UP: u8 = 1;
    let (Some(original), Ok(items), Ok(inventories), Ok(batch)) = (
        source.stack.as_ref(),
        stacks::require(),
        containers::require(),
        containers::require_adjacent_mixed_item_batch(),
    ) else {
        return Err(());
    };
    let Some(handler) = inventories.at(world, above, UP) else {
        return Err(());
    };
    let Some(slots) = handler.slots().filter(|&slots| slots == 27) else {
        return Err(());
    };
    let Some(info) = fastnbt::to_bytes(original)
        .ok()
        .and_then(|bytes| items.info(&bytes))
    else {
        return Err(());
    };
    if info.count == 0 || info.count > info.max_count {
        return Err(());
    }
    let Some(plan) = try_plan(info.count, slots, |slot, left| {
        let offered = counted(original, left)?;
        let expected = handler.stack(slot).unwrap_or_default();
        let rest = handler.insert(slot, &offered, true)?;
        let count = if rest.is_empty() {
            0
        } else {
            if items.matches_components(&offered, &rest, true, true) != Some(true) {
                return None;
            }
            items.info(&rest)?.count
        };
        Some((expected, count))
    })?
    else {
        return Ok(false);
    };
    let Some(stacks) = plan
        .iter()
        .map(|piece| counted(original, piece.accepted))
        .collect::<Option<Vec<_>>>()
    else {
        return Err(());
    };
    let credits: Vec<_> = plan
        .iter()
        .zip(&stacks)
        .map(|(piece, bytes)| containers::BatchCredit {
            slot: piece.slot,
            expected: &piece.expected,
            offered: bytes,
        })
        .collect();
    let cleared = Capsid {
        scare: source.scare,
        ..Capsid::default()
    };
    let Some(debit) = cleared.replacement(lower) else {
        return Err(());
    };
    if batch.credit(
        world,
        above,
        DOWN,
        UP,
        state,
        false,
        &credits,
        &[Participant {
            position: pos,
            expected: lower,
            replacement: &debit,
        }],
    ) {
        Ok(true)
    } else {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::{plan, single_inventory};

    #[test]
    fn a_broken_or_unobserved_double_chest_is_not_a_single_passive_receiver() {
        assert!(single_inventory("minecraft:barrel[facing=up,open=false]"));
        assert!(single_inventory(
            "minecraft:trapped_chest[facing=north,type=single,waterlogged=false]"
        ));
        assert!(!single_inventory("minecraft:chest[facing=east,type=left]"));
        assert!(!single_inventory("minecraft:chest"));
        assert!(!single_inventory("example:chest[type=single]"));
    }

    #[test]
    fn an_unavailable_handler_is_not_a_proved_capacity_refusal() {
        assert!(
            super::try_plan(3, 27, |_, left| Some((vec![], left)))
                .unwrap()
                .is_none()
        );
        assert!(super::try_plan(3, 27, |_, _| None).is_err());
        assert!(super::try_plan(3, 27, |_, left| Some((vec![], left + 1))).is_err());
    }

    #[test]
    fn early_empty_slot_precedes_later_partial_and_all_credits_conserve() {
        let mut checks = Vec::new();
        let pieces = plan(3, 27, |slot, left| {
            checks.push((slot, left));
            Some((
                vec![slot as u8],
                match slot {
                    0 => 2,
                    1 => 0,
                    _ => panic!("later slot visited"),
                },
            ))
        })
        .unwrap();
        assert_eq!(checks, [(0, 3), (1, 2)]);
        assert_eq!(
            pieces
                .iter()
                .map(|p| (p.slot, p.accepted))
                .collect::<Vec<_>>(),
            [(0, 1), (1, 2)]
        );
        assert_eq!(pieces[1].expected, [1]);
    }

    #[test]
    fn a_partial_or_invalid_simulation_never_becomes_a_batch() {
        assert!(plan(2, 27, |_, _| Some((vec![], 1))).is_none());
        assert!(plan(1, 27, |_, _| Some((vec![], 2))).is_none());
        assert!(plan(1, 27, |_, _| None).is_none());
        assert!(plan(0, 27, |_, _| unreachable!()).is_none());
        assert!(plan(1, 54, |_, _| unreachable!()).is_none());
    }
}
