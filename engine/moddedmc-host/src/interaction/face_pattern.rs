//! Exact entityless block pattern centered on the native hit, using the existing cell decision.
use super::{HAND_USE, HandTarget, TransactionAccess, transaction_hand};
use crate::menu_checkpoint::transfer::block::decode_output_cell;
use moddedmc_api::abi;
use pumpkin_core::entity::EntityBase;
use pumpkin_data::{BlockStateId, item_stack::ItemStack};
use std::ptr;

pub static TABLE: abi::HeldFacePatternV1 = abi::HeldFacePatternV1 {
    size: size_of::<abi::HeldFacePatternV1>(),
    replace,
};

/// Returns a bit for a distinct position in the actual struck plane. Widen before subtraction.
fn plane_bit(center: abi::Pos, face: u8, pos: abi::Pos) -> Option<u16> {
    let x = i64::from(pos.x) - i64::from(center.x);
    let y = i64::from(pos.y) - i64::from(center.y);
    let z = i64::from(pos.z) - i64::from(center.z);
    let (across, along) = match face {
        0 | 1 if y == 0 => (x, z),
        2 | 3 if z == 0 => (x, y),
        4 | 5 if x == 0 => (z, y),
        _ => return None,
    };
    ((-1..=1).contains(&across) && (-1..=1).contains(&along))
        .then(|| 1 << ((along + 1) * 3 + across + 1))
}

fn is_plane(center: abi::Pos, face: u8, cells: &[abi::FacePatternCell; 9]) -> bool {
    cells.iter().try_fold(0, |mask, cell| {
        let bit = plane_bit(center, face, cell.position)?;
        (mask & bit == 0).then_some(mask | bit)
    }) == Some(0x1ff)
}

unsafe extern "C" fn replace(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    plan: *const [abi::FacePatternCell; 9],
) -> bool {
    // SAFETY: the callback lends its player and nine initialized descriptors synchronously.
    let (Some(player), Some(cells)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            plan.as_ref(),
        )
    }) else {
        return false;
    };
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return false;
    };
    let Some(used) = HAND_USE.get() else {
        return false;
    };
    let (Some(face), Some(original), HandTarget::Block(center, state)) =
        (used.face, used.original, hand.target)
    else {
        return false;
    };
    let world = player.world();
    if hand.committed()
        || !ptr::eq(used.player, player)
        || !ptr::eq(hand.stack, stack.cast::<ItemStack>())
        || !ptr::eq(hand.world, world.as_ref())
        || !player.may_build()
        || !player.living_entity.is_alive()
        || !player.can_interact_with_block_at(&center, 0.0)
        || crate::saved_data::external_checkpoint().is_some()
        || !is_plane(
            abi::Pos {
                x: center.0.x,
                y: center.0.y,
                z: center.0.z,
            },
            face,
            cells,
        )
    {
        return false;
    }
    // SAFETY: the original is owned by the current synchronous guarded block-use call. Clone
    // before settlement, which may write to the staged hand. No untrusted slot/stack is accepted.
    let expected = unsafe { (&*original).clone() };
    if expected.is_empty() || !hand.matches(player, hand.slot, &expected) {
        return false;
    }
    let Some(before) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    let Some(owner) = crate::content::block_owner(before.to_block()) else {
        return false;
    };
    if before.is_vanilla() || before.to_state().has_block_entity() {
        return false;
    }
    let Some(cells) = cells
        .iter()
        .map(|cell| {
            let pos = crate::content::block_pos(cell.position);
            let after = BlockStateId::from_runtime_id(cell.state)?;
            if after == before
                || after.is_vanilla()
                || after.to_state().has_block_entity()
                || crate::content::block_owner(after.to_block()) != Some(owner)
                || !world.is_in_build_limit(pos)
                || world.get_block_state_id_if_loaded(&pos) != Some(before)
            {
                return None;
            }
            // Retains global and owner build/break gates, border and spawn protection, and refuses
            // protected cells. The final checkpoint compares every complete live preimage once.
            decode_output_cell(
                &world,
                player,
                &abi::OutputCellEdit {
                    position: cell.position,
                    state,
                    incarnation: 0,
                    expected: abi::Str::EMPTY,
                    replacement_state: cell.state,
                    replacement: abi::Str::EMPTY,
                },
            )
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let creative = player.is_creative();
    let after = if creative {
        expected.clone()
    } else if expected.item_count == 1 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(expected.item_count - 1)
    };
    let edit = crate::player_transactions::Edit::new(hand.slot, expected, after.clone());
    let settled =
        crate::player_transactions::settle_face_pattern(&world, player, hand, edit, cells);
    // Even an unchanged Creative hand must report this native use as committed exactly once.
    if settled && creative {
        hand.mirror(hand.slot, &after);
    }
    settled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_distinct_positions_are_required_in_the_actual_face_plane() {
        let center = abi::Pos { x: 17, y: -4, z: 9 };
        for face in 0..6 {
            let mut cells = std::array::from_fn(|i| {
                let (a, b) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
                let (x, y, z) = match face {
                    0 | 1 => (a, 0, b),
                    2 | 3 => (a, b, 0),
                    _ => (0, a, b),
                };
                abi::FacePatternCell {
                    position: abi::Pos {
                        x: center.x + x,
                        y: center.y + y,
                        z: center.z + z,
                    },
                    state: 1,
                }
            });
            cells.reverse();
            assert!(is_plane(center, face, &cells));
            assert!(!is_plane(center, (face + 2) % 6, &cells));
            cells[4] = cells[2];
            assert!(!is_plane(center, face, &cells));
        }
        assert_eq!(
            plane_bit(
                abi::Pos {
                    x: i32::MAX,
                    ..center
                },
                0,
                abi::Pos {
                    x: i32::MIN,
                    ..center
                }
            ),
            None
        );
    }
}
