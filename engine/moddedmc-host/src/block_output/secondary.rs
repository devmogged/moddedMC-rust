//! A native non-player break owns one clicked shell and its contiguous siblings.
use crate::{
    content,
    menu_checkpoint::transfer::{Edit, Target, block},
    saved_data,
};
use moddedmc_api::abi::{self, NonPlayerBreakContext, OutputArchiveEdit, OutputCellEdit, Pos};
use pumpkin_core::world::NonPlayerBreakRequest;
use std::{cell::Cell, ffi::c_void, ptr};

pub static TABLE: abi::NonPlayerBreakSplitV1 = abi::NonPlayerBreakSplitV1 {
    size: size_of::<abi::NonPlayerBreakSplitV1>(),
    split,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Previewed,
    Attempted,
    Paid,
}

#[derive(Clone, Copy)]
struct Frame {
    context: *const NonPlayerBreakContext,
    request: *const c_void,
    phase: Phase,
}
thread_local! { static FRAME: Cell<Option<Frame>> = const { Cell::new(None) }; }

struct Restore(Option<Frame>);
impl Drop for Restore {
    fn drop(&mut self) {
        FRAME.set(self.0);
    }
}

pub fn scoped(context: &NonPlayerBreakContext, callback: impl FnOnce() -> i32) -> i32 {
    run(
        Frame {
            context: ptr::from_ref(context),
            request: context.loot_context,
            phase: Phase::Open,
        },
        callback,
    )
}

fn run(frame: Frame, callback: impl FnOnce() -> i32) -> i32 {
    let _restore = Restore(FRAME.replace(Some(frame)));
    let original = callback();
    match FRAME.get().map(|f| f.phase) {
        Some(Phase::Paid) => abi::PLAYER_BREAK_COMMITTED,
        Some(Phase::Attempted) => abi::PLAYER_BREAK_DENIED,
        _ => original,
    }
}

// Legacy output can still preview multiple exact members, but that same
// decision cannot later spend the new host-owned roll as well.
pub fn preview(request: *const c_void) -> bool {
    let Some(mut f) = FRAME.get() else {
        return false;
    };
    if request != f.request || !matches!(f.phase, Phase::Open | Phase::Previewed) {
        return false;
    }
    f.phase = Phase::Previewed;
    FRAME.set(Some(f));
    true
}

fn take(context: *const NonPlayerBreakContext) -> Option<*const c_void> {
    let mut f = FRAME.get()?;
    if context != f.context || matches!(f.phase, Phase::Attempted | Phase::Paid) {
        return None;
    }
    let first = f.phase == Phase::Open;
    f.phase = Phase::Attempted;
    FRAME.set(Some(f));
    first.then_some(f.request)
}

unsafe extern "C" fn split(
    context: *const NonPlayerBreakContext,
    cells: *const OutputCellEdit,
    count: usize,
    archive: *const OutputArchiveEdit,
) -> bool {
    let Some(raw_request) = take(context) else {
        return false;
    };
    if !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || cells.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: only the current frame's own native request is used. Its lifetime
    // covers the synchronous callback. The caller borrows bounded initialized edits.
    let (request, cells, archive) = unsafe {
        (
            &*raw_request.cast::<NonPlayerBreakRequest<'_>>(),
            std::slice::from_raw_parts(cells, count),
            archive.as_ref(),
        )
    };
    if settle(request, cells, archive).is_none() {
        return false;
    }
    FRAME.set(FRAME.get().map(|f| Frame {
        phase: Phase::Paid,
        ..f
    }));
    true
}

fn owned_archive(raw: &OutputArchiveEdit, owner: &str) -> Option<Edit> {
    if !raw.expected_present || raw.expected.len == 0 || raw.replacement.len == 0 {
        return None;
    }
    let edit = super::archive_edit(raw)?;
    let Target::Archive(key) = &edit.target else {
        return None;
    };
    (key.split_once(':')?.0 == owner).then_some(edit)
}

fn settle(
    request: &NonPlayerBreakRequest<'_>,
    edits: &[OutputCellEdit],
    raw_archive: Option<&OutputArchiveEdit>,
) -> Option<()> {
    let plan = prepare(
        request.world,
        request.position,
        request.state,
        edits,
        raw_archive,
    )?;
    let drops = if request.drop_items && request.world.level_info.load().game_rules.block_drops {
        request.collect_drops_at(request.position, request.state)?
    } else {
        Vec::new()
    };
    let plans = plan.ground(request.world, request.position, drops)?;
    block::settle_break_output(request.world, &plan.cells, plan.archive, &plans).ok()
}

pub(super) struct Prepared {
    pub(super) cells: Vec<block::CellSettlement>,
    pub(super) archive: Option<Edit>,
    shell: u16,
}

impl Prepared {
    pub(super) fn ground(
        &self,
        world: &pumpkin_core::world::World,
        pos: pumpkin_util::math::position::BlockPos,
        drops: Vec<pumpkin_data::item_stack::ItemStack>,
    ) -> Option<Vec<crate::menu_checkpoint::DropPlan>> {
        // An unsupported extra loot result aborts rather than silently dropping paid goods.
        if drops.len() > 1
            || drops
                .iter()
                .any(|s| s.item.id != self.shell || s.item_count != 1)
        {
            return None;
        }
        super::native_block_drops(world, &pos, drops)
    }
}

pub(super) fn prepare(
    world: &pumpkin_core::world::World,
    pos: pumpkin_util::math::position::BlockPos,
    state: pumpkin_data::BlockStateId,
    edits: &[OutputCellEdit],
    raw_archive: Option<&OutputArchiveEdit>,
) -> Option<Prepared> {
    let kind = state.to_block();
    let owner = content::block_owner(kind)?;
    let clicked = content::abi_pos(pos);
    let positions: Vec<_> = edits.iter().map(|e| e.position).collect();
    if !connected(&positions, clicked) || kind.item_id == 0 {
        return None;
    }
    {
        let border = world.worldborder.try_lock().ok()?;
        if positions.iter().any(|p| {
            !border.contains_block(p.x, p.z) || !world.is_in_build_limit(content::block_pos(*p))
        }) {
            return None;
        }
    }
    let cells = edits
        .iter()
        .map(|e| {
            if e.position == clicked {
                if e.state != state.as_u32() || e.incarnation == 0 || e.expected.len == 0 {
                    return None;
                }
                block::decode_break_output_removal(e)
            } else {
                block::decode_break_survivor(e, state)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let archive = match raw_archive {
        Some(raw) => Some(owned_archive(raw, owner)?),
        None => None,
    };
    if !block::break_preimages_match(world, &cells) {
        return None;
    }
    Some(Prepared {
        cells,
        archive,
        shell: kind.item_id,
    })
}

fn connected(cells: &[Pos], clicked: Pos) -> bool {
    let Some(start) = cells.iter().position(|p| *p == clicked) else {
        return false;
    };
    if cells
        .iter()
        .enumerate()
        .any(|(i, p)| cells[..i].contains(p))
    {
        return false;
    }
    let mut seen = vec![false; cells.len()];
    seen[start] = true;
    let mut pending = vec![start];
    while let Some(i) = pending.pop() {
        let p = cells[i];
        for (j, q) in cells.iter().enumerate() {
            let adjacent = u64::from(p.x.abs_diff(q.x))
                + u64::from(p.y.abs_diff(q.y))
                + u64::from(p.z.abs_diff(q.z))
                == 1;
            if !seen[j] && adjacent {
                seen[j] = true;
                pending.push(j);
            }
        }
    }
    seen.into_iter().all(|v| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicked_cell_must_be_unique_and_face_connected_to_every_sibling() {
        let p = |x, y, z| Pos { x, y, z };
        let middle = p(5, 100, 9);
        assert!(connected(&[p(5, 101, 9), p(5, 99, 9), middle], middle));
        assert!(!connected(&[p(5, 101, 9), p(5, 99, 9)], middle));
        assert!(!connected(&[middle, middle], middle));
        assert!(!connected(&[middle, p(6, 101, 9)], middle));
        assert!(!connected(
            &[p(i32::MIN, 0, 0), p(i32::MAX, 0, 0)],
            p(i32::MIN, 0, 0)
        ));
    }

    #[test]
    fn callback_owns_one_decision_and_nested_break_restores_its_parent() {
        let a = 1u32;
        let b = 2u32;
        let frame = |p: *const u32| Frame {
            context: p.cast(),
            request: p.cast(),
            phase: Phase::Open,
        };
        let outer = frame(&raw const a);
        let other = frame(&raw const b);
        assert_eq!(
            run(outer, || {
                assert!(take(other.context).is_none());
                assert!(take(outer.context).is_some());
                assert!(!preview(outer.request));
                assert!(take(outer.context).is_none());
                assert_eq!(
                    run(other, || {
                        assert!(preview(other.request));
                        assert!(preview(other.request));
                        abi::PLAYER_BREAK_PASS
                    }),
                    abi::PLAYER_BREAK_PASS
                );
                abi::PLAYER_BREAK_PASS
            }),
            abi::PLAYER_BREAK_DENIED
        );
        assert_eq!(
            run(outer, || {
                assert!(preview(outer.request));
                assert!(take(outer.context).is_none());
                abi::PLAYER_BREAK_PASS
            }),
            abi::PLAYER_BREAK_DENIED
        );
        assert!(take(outer.context).is_none());
        assert!(!preview(outer.request));
    }
}
