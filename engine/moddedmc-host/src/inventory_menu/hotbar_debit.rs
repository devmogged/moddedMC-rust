//! One real managed SWAP or cursor debit preimage, held only by its actual view.
use super::{
    InventoryId, KINDS, Player, ScreenHandler, ScreenView, Uuid,
    managed::{is_open_view, screen::ManagedScreen},
};
use pumpkin_data::item_stack::ItemStack;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(super) struct Capture {
    ticket: u64,
    actor: Uuid,
    menu: InventoryId,
    control: usize,
    revision: u32,
    payer: Option<u8>,
    selected: u8,
    selected_stack: ItemStack,
    expected: ItemStack,
}

pub(super) fn capture(
    player: &Player,
    menu: InventoryId,
    control: usize,
    payer: Option<u8>,
    expected: ItemStack,
    result: Option<&AtomicU64>,
) -> Option<u64> {
    let view = player.current_screen_handler.try_lock().ok()?.clone();
    let mut handler = view.try_lock().ok()?;
    if !is_open_view(&*handler, menu) || !handler.can_use(player) {
        return None;
    }
    let screen = handler.as_any_mut().downcast_mut::<ManagedScreen>()?;
    if !allows(screen, control, payer)
        || (payer.is_none() && result.is_none_or(|marker| !screen.is_result_from(control, marker)))
    {
        return None;
    }
    let ticket = NEXT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .ok()?;
    let selected = player.inventory().get_selected_slot();
    let selected_stack = if Some(selected) == payer {
        expected.clone()
    } else {
        player.inventory().get_slot(usize::from(selected))
    };
    screen.hotbar_debit = Some(Capture {
        ticket,
        actor: player.gameprofile.id,
        menu,
        control,
        revision: screen.get_behaviour().revision.load(Ordering::Relaxed),
        payer,
        selected,
        selected_stack,
        expected,
    });
    Some(ticket)
}

fn allows(screen: &ManagedScreen, control: usize, payer: Option<u8>) -> bool {
    match payer {
        Some(slot) => screen.allows_swap_control(control, slot),
        None => screen.allows_cursor_debit(control),
    }
}

#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub menu: (u64, u64),
    pub ticket: u64,
    pub payer: Option<u8>,
    pub selected: u8,
    pub selected_stack: &'a ItemStack,
    pub expected: &'a ItemStack,
}

pub fn consume(
    player: &Player,
    request: Request<'_>,
    owns: impl FnOnce(&'static str) -> bool,
) -> Option<ScreenView> {
    let menu = (player.world().uuid, request.menu.0, request.menu.1);
    let registered = KINDS.read().ok()?.get(&menu.1).copied()?;
    if registered.managed.is_none() || !owns(registered.owner) {
        return None;
    }
    let view = player.current_screen_handler.try_lock().ok()?.clone();
    let mut handler = view.try_lock().ok()?;
    if !is_open_view(&*handler, menu) || !handler.can_use(player) {
        return None;
    }
    let screen = handler.as_any_mut().downcast_mut::<ManagedScreen>()?;
    let debit = screen.hotbar_debit.as_ref()?;
    if debit.ticket != request.ticket
        || debit.actor != player.gameprofile.id
        || debit.menu != menu
        || debit.payer != request.payer
        || debit.selected != request.selected
        || !crate::player_transactions::same(&debit.selected_stack, request.selected_stack)
        || debit.revision != screen.get_behaviour().revision.load(Ordering::Relaxed)
        || !allows(screen, debit.control, debit.payer)
        || !crate::player_transactions::same(&debit.expected, request.expected)
    {
        return None;
    }
    screen.hotbar_debit = None;
    drop(handler);
    Some(view)
}
