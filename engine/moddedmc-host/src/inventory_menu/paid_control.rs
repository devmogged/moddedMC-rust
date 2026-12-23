//! Ephemeral evidence of a real, opted-in primary Pickup with an empty cursor.
use super::{InventoryId, KINDS, ScreenView, managed, open_player};
use moddedmc_api::abi::PlayerRef;
use pumpkin_core::entity::player::Player;
use pumpkin_inventory::screen_handler::ScreenHandler;
use std::{
    cell::Cell,
    ptr,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicU64},
};
use uuid::Uuid;

#[derive(Clone, Copy)]
struct Press {
    id: InventoryId,
    owner: usize,
    actor: Uuid,
    screen: *const Mutex<dyn ScreenHandler>,
    control: usize,
    used: bool,
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

pub(super) struct Guard(Option<Press>);

impl Guard {
    pub(super) fn enter(
        player: &Player,
        id: InventoryId,
        owner: usize,
        control: usize,
        marker: Option<&AtomicU64>,
    ) -> Self {
        let previous = PRESS.take();
        if previous.is_none()
            && let Some(marker) = marker
            && let Ok(current) = player.current_screen_handler.try_lock()
            && let Ok(handler) = current.try_lock()
            && managed::is_open_view(&*handler, id)
            && handler
                .as_any()
                .downcast_ref::<managed::screen::ManagedScreen>()
                .is_some_and(|screen| screen.is_paid_control(control, marker))
        {
            PRESS.set(Some(Press {
                id,
                owner,
                actor: player.gameprofile.id,
                screen: Arc::as_ptr(&current),
                control,
                used: false,
            }));
        }
        Self(previous)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        PRESS.set(self.0);
    }
}

pub fn claim(
    player: &Player,
    kind: u64,
    inventory: u64,
    control: u8,
) -> Option<(ScreenView, &'static str, usize)> {
    let mut press = PRESS.get()?;
    if press.used
        || press.actor != player.gameprofile.id
        || press.id != (player.world().uuid, kind, inventory)
        || press.control != usize::from(control)
    {
        return None;
    }
    press.used = true;
    PRESS.set(Some(press));
    let registration = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&kind)
        .copied()?;
    if registration.mod_idx != press.owner || registration.managed.is_none() {
        return None;
    }
    let view = player.current_screen_handler.try_lock().ok()?.clone();
    ptr::eq(press.screen, Arc::as_ptr(&view)).then_some((view, registration.owner, press.owner))
}

pub unsafe extern "C" fn allow(
    raw: PlayerRef,
    kind: u64,
    inventory: u64,
    controls: u64,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let current = crate::lock(&player.current_screen_handler).clone();
    let mut screen = crate::lock(&current);
    managed::is_open_view(&*screen, id)
        && screen
            .as_any_mut()
            .downcast_mut::<managed::screen::ManagedScreen>()
            .is_some_and(|screen| screen.allow_paid_controls(controls))
}
