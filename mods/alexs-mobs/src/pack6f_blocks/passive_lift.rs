//! One native inventory above the Capsid. The payer is underneath, but the released
//! Capsid asks for the receiver's UP view. These are deliberately separate.
use super::{Capsid, CapsidRise, EntitySnapshot, Participant, Pos, UpperReceiver, World};
use crate::MobNbt;
use fastnbt::Value;
use moddedmc_api::{containers, stacks};

pub(super) fn single_inventory(selector: &str) -> bool {
    receiver_slots(selector).is_some()
}

fn receiver_slots(selector: &str) -> Option<u32> {
    match selector.split('[').next()? {
        "minecraft:hopper" => Some(5),
        "minecraft:dropper" | "minecraft:dispenser" => Some(9),
        _ if batch_inventory(selector) => Some(27),
        _ => None,
    }
}

fn batch_inventory(selector: &str) -> bool {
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
    if count == 0 || !matches!(slots, 5 | 9 | 27) {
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

/// The host only journals single-slot credits for hoppers, droppers and dispensers.
/// A split that fits is unavailable, not a capacity refusal. In particular,
/// it must not authorize the Eye over an End Rod to hatch instead.
fn settle_single(
    slots: u32,
    count: u32,
    plan: &[Piece],
    commit: impl FnOnce(&Piece) -> bool,
) -> Result<bool, ()> {
    let [piece] = plan else {
        return Err(());
    };
    if count == 0 || piece.slot >= slots || piece.accepted != count {
        return Err(());
    }
    commit(piece).then_some(true).ok_or(())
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
    let original = source.stack.as_ref().ok_or(())?;
    let items = stacks::require().map_err(|_| ())?;
    let inventories = containers::require().map_err(|_| ())?;
    let selector = super::content::require()
        .map_err(|_| ())?
        .describe_state(state)
        .ok_or(())?;
    let slots = receiver_slots(&selector).ok_or(())?;
    let batch = if matches!(slots, 5 | 9) {
        // Inspect the native participant before ordinary handler discovery.
        let check = if slots == 5 {
            containers::require_ticking_archive_slot_transfer()
        } else {
            containers::require_archive_slot_transfer()
        }
        .map_err(|_| ())?;
        if world.block_state(above) != Some(state) || !check.checkpointable_at(world, above, UP, 0)
        {
            return Err(());
        }
        None
    } else {
        Some(containers::require_adjacent_mixed_item_batch().map_err(|_| ())?)
    };
    let handler = inventories.at(world, above, UP).ok_or(())?;
    if handler.slots() != Some(slots) {
        return Err(());
    }
    let moved = fastnbt::to_bytes(original).map_err(|_| ())?;
    let info = items.info(&moved).ok_or(())?;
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
    let cleared = Capsid {
        scare: source.scare,
        ..Capsid::default()
    };
    let Some(debit) = cleared.replacement(lower) else {
        return Err(());
    };
    let participants = [Participant {
        position: pos,
        expected: lower,
        replacement: &debit,
    }];
    let Some(batch) = batch else {
        let transfer = containers::require_ticking_mixed_item_transfer().map_err(|_| ())?;
        return settle_single(slots, info.count, &plan, |piece| {
            transfer.compare(
                &handler,
                piece.slot,
                state,
                &piece.expected,
                &moved,
                true,
                &participants,
            )
        });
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
    batch
        .credit(
            world,
            above,
            DOWN,
            UP,
            state,
            false,
            &credits,
            &participants,
        )
        .then_some(true)
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::{plan, receiver_slots, settle_single, single_inventory, try_plan};

    #[test]
    fn receiver_selection_requires_an_exact_vanilla_kind() {
        for name in [
            "minecraft:dropper[facing=down,triggered=false]",
            "minecraft:dispenser[facing=east,triggered=true]",
        ] {
            assert_eq!(receiver_slots(name), Some(9));
            assert!(single_inventory(name));
        }
        for name in [
            "example:dropper",
            "minecraft:crafter",
            "example:hopper",
            "minecraft:hopper_minecart",
            "minecraft:chest[type=right]",
            "minecraft:ender_chest",
            "minecraft:dispenser_extra",
        ] {
            assert_eq!(receiver_slots(name), None);
        }
        assert_eq!(receiver_slots("minecraft:barrel"), Some(27));
        assert_eq!(receiver_slots("minecraft:chest[type=single]"), Some(27));
    }

    #[test]
    fn upward_hopper_uses_five_slots_and_keeps_the_source_on_split_or_refusal() {
        assert_eq!(
            receiver_slots("minecraft:hopper[facing=east,enabled=true]"),
            Some(5)
        );
        assert_eq!(
            receiver_slots("minecraft:hopper[facing=down,enabled=false]"),
            Some(5)
        );
        let fit = plan(2, 5, |slot, left| {
            Some((vec![slot as u8], if slot == 4 { 0 } else { left }))
        })
        .unwrap();
        assert_eq!(settle_single(5, 2, &fit, |_| true), Ok(true));
        assert_eq!((fit[0].slot, fit[0].accepted), (4, 2));
        assert!(
            try_plan(2, 5, |_, left| Some((vec![], left)))
                .unwrap()
                .is_none()
        );
        let split = plan(2, 5, |_, left| Some((vec![], left - 1))).unwrap();
        assert_eq!(split.len(), 2);
        assert!(settle_single(5, 2, &split, |_| panic!("partial payment")).is_err());
    }

    #[test]
    fn nine_slot_lift_pays_the_first_complete_credit_once() {
        let mut visited = Vec::new();
        let pieces = plan(3, 9, |slot, left| {
            visited.push(slot);
            Some((vec![slot as u8, 42], if slot == 8 { 0 } else { left }))
        })
        .unwrap();
        assert_eq!(visited, (0..9).collect::<Vec<_>>());
        let mut commits = 0;
        assert_eq!(
            settle_single(9, 3, &pieces, |piece| {
                commits += 1;
                assert_eq!(piece.slot, 8);
                assert_eq!(piece.expected, [8, 42]);
                assert_eq!(piece.accepted, 3);
                true
            }),
            Ok(true)
        );
        assert_eq!(commits, 1);
        assert!(settle_single(9, 3, &pieces, |_| false).is_err());
        assert!(settle_single(9, 4, &pieces, |_| panic!("wrong debit")).is_err());
    }

    #[test]
    fn nine_slot_split_fit_cannot_skip_an_earlier_partial_or_hatch() {
        let mut visited = Vec::new();
        let pieces = plan(3, 9, |slot, left| {
            visited.push((slot, left));
            Some((vec![], if slot == 0 { 2 } else { 0 }))
        })
        .unwrap();
        assert_eq!(visited, [(0, 3), (1, 2)]);
        assert_eq!(pieces.len(), 2);
        assert!(settle_single(9, 3, &pieces, |_| panic!("split payment")).is_err());
        assert!(try_plan(3, 9, |_, _| None).is_err());
        assert!(try_plan(3, 8, |_, _| unreachable!()).is_err());
        assert!(
            try_plan(3, 9, |_, left| Some((vec![], left)))
                .unwrap()
                .is_none()
        );
        assert!(
            try_plan(3, 9, |slot, left| {
                Some((vec![], if slot == 0 { 2 } else { left }))
            })
            .unwrap()
            .is_none()
        );
    }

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
