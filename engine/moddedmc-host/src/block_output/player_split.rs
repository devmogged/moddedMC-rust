//! One real completed player dig can keep its own same-kind structural siblings.
use super::secondary;
use crate::{content, menu_checkpoint::transfer::block, saved_data};
use moddedmc_api::abi;
use pumpkin_core::{entity::EntityBase, world::PlayerBreakRequest};
use pumpkin_data::item_stack::ItemStack;
use std::{cell::Cell, ffi::c_void, ptr};

pub static TABLE: abi::PlayerBreakSplitV1 = abi::PlayerBreakSplitV1 {
    size: size_of::<abi::PlayerBreakSplitV1>(),
    split,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Tried,
    Paid,
}

#[derive(Clone, Copy)]
struct Frame {
    request: *const c_void,
    actor: abi::EntityRef,
    world: abi::WorldRef,
    position: abi::Pos,
    state: u32,
    phase: Phase,
    hand: *const (u8, ItemStack),
}

thread_local! { static ACTIVE: Cell<Option<Frame>> = const { Cell::new(None) }; }

struct Restore(Option<Frame>);
impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

pub fn scoped(
    request: &PlayerBreakRequest<'_>,
    actor: abi::EntityRef,
    callback: impl FnOnce() -> i32,
) -> i32 {
    let hand = (request.allowed
        && request.player.gamemode.load() == pumpkin_util::GameMode::Survival)
        .then(|| selected_tool(request.player.inventory()))
        .flatten();
    let _restore = Restore(ACTIVE.replace(Some(Frame {
        request: ptr::from_ref(request).cast(),
        actor,
        world: ptr::from_ref(request.world).cast(),
        position: content::abi_pos(request.position),
        state: request.state.as_u32(),
        phase: Phase::Open,
        hand: hand.as_ref().map_or(ptr::null(), ptr::from_ref),
    })));
    let decision = callback();
    match ACTIVE.get().map(|f| f.phase) {
        Some(Phase::Tried) => abi::PLAYER_BREAK_DENIED,
        Some(Phase::Paid) => abi::PLAYER_BREAK_COMMITTED,
        _ => decision,
    }
}

fn take(world: abi::WorldRef, actor: abi::EntityRef, pos: abi::Pos, state: u32) -> Option<Frame> {
    let f = ACTIVE.get()?;
    if f.phase != Phase::Open
        || f.world != world
        || f.actor != actor
        || f.position != pos
        || f.state != state
    {
        return None;
    }
    ACTIVE.set(Some(Frame {
        phase: Phase::Tried,
        ..f
    }));
    Some(f)
}

unsafe extern "C" fn split(
    world: abi::WorldRef,
    actor: abi::EntityRef,
    pos: abi::Pos,
    state: u32,
    cells: *const abi::OutputCellEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    let Some(frame) = take(world, actor, pos, state) else {
        return false;
    };
    if !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || cells.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: only the private frame for this synchronous native dig supplies the request;
    // the caller borrows the checked number of initialized descriptors for this call.
    let (request, hand, edits, archive) = unsafe {
        (
            &*frame.request.cast::<PlayerBreakRequest<'_>>(),
            frame.hand.as_ref(),
            std::slice::from_raw_parts(cells, count),
            archive.as_ref(),
        )
    };
    let Some(hand) = hand else { return false };
    if settle(request, hand, edits, archive).is_none() {
        return false;
    }
    ACTIVE.set(ACTIVE.get().map(|f| Frame {
        phase: Phase::Paid,
        ..f
    }));
    true
}

fn settle(
    request: &PlayerBreakRequest<'_>,
    hand: &(u8, ItemStack),
    edits: &[abi::OutputCellEdit],
    archive: Option<&abi::OutputArchiveEdit>,
) -> Option<()> {
    let player = request.player;
    let world = request.world;
    if !request.allowed
        || !player.living_entity.is_alive()
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || player.gamemode.load() != pumpkin_util::GameMode::Survival
        || !player.can_interact_with_block_at(&request.position, 0.0)
        || !player.may_build()
    {
        return None;
    }
    let (slot, tool) = hand;
    let plan = secondary::prepare(world, request.position, request.state, edits, archive)?;
    if !plan
        .cells
        .iter()
        .all(|cell| block::mining_sibling_allowed(world, player, request.position, cell))
    {
        return None;
    }
    let drops = request.collect_ordinary_ground_loot(tool)?;
    let plans = plan.ground(world, request.position, drops)?;
    let witness = block::MiningHand {
        player,
        slot: *slot,
        tool,
        clicked: request.position,
    };
    block::settle_player_break_output(world, &plan.cells, plan.archive, &plans, witness).ok()
}

fn selected_tool(
    inventory: &pumpkin_inventory::player::player_inventory::PlayerInventory,
) -> Option<(u8, ItemStack)> {
    let _selection = inventory.try_selection_gate()?;
    let slot = inventory.get_selected_slot();
    let main = inventory.main_inventory.try_read().ok()?;
    Some((slot, main.get(usize::from(slot))?.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_active_click_can_attempt_once() {
        let actor_a = 1u8;
        let actor_b = 2u8;
        let world_a = 3u8;
        let actor = ptr::from_ref(&actor_a).cast();
        let other = ptr::from_ref(&actor_b).cast();
        let world = ptr::from_ref(&world_a).cast();
        let pos = abi::Pos { x: 4, y: 66, z: 8 };
        let frame = Frame {
            request: ptr::null(),
            actor,
            world,
            position: pos,
            state: 19,
            phase: Phase::Open,
            hand: ptr::null(),
        };
        let _restore = Restore(ACTIVE.replace(Some(frame)));
        assert!(take(world, other, pos, 19).is_none());
        assert!(take(world, actor, pos, 20).is_none());
        let nested = Restore(ACTIVE.replace(Some(Frame {
            actor: other,
            ..frame
        })));
        assert!(take(world, actor, pos, 19).is_none());
        assert!(take(world, other, pos, 19).is_some());
        assert!(take(world, other, pos, 19).is_none());
        drop(nested);
        assert!(take(world, actor, pos, 19).is_some());
        assert!(take(world, actor, pos, 19).is_none());
    }
}
