//! A live draft can acknowledge a quoted cost, never activate the confirm control.
use super::{
    Arc, CCustomPayload, CHANNEL, HashSet, LazyLock, ManagedScreen, Mutex, Player, ScreenHandler,
    VERSION, abi, attach_text, initial_text, lock, open_player, with_view,
};

pub(super) const HELLO: u8 = 21;
const ACK: u8 = 22;
static CLIENTS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

pub static LIVE_TEXT_TABLE: abi::NativeScreenTextV2 = abi::NativeScreenTextV2 {
    v1: abi::NativeScreenTextV1 {
        size: size_of::<abi::NativeScreenTextV2>(),
        attach: attach_text,
    },
    preview_available: available,
    attach_preview,
};

pub(super) fn join(player: &Player) {
    lock(&CLIENTS).insert(player.entity_id());
}
pub(super) fn leave(player: i32) {
    lock(&CLIENTS).remove(&player);
}
unsafe extern "C" fn available(player: abi::PlayerRef) -> bool {
    open_player(player).is_some_and(|p| lock(&CLIENTS).contains(&p.entity_id()))
}

#[derive(Clone, Copy)]
pub(super) enum Field {
    Explicit(abi::NativeScreenTextFn),
    Preview {
        confirm: u8,
        pending: bool,
        calculating: u32,
        edit: abi::NativeScreenPreviewFn,
    },
}

impl Field {
    pub(super) const fn confirm(self) -> Option<u8> {
        match self {
            Self::Preview { confirm, .. } => Some(confirm),
            Self::Explicit(_) => None,
        }
    }
    pub(super) const fn blocked(self, slot: usize) -> bool {
        matches!(self, Self::Preview { confirm, pending: true, .. } if confirm as usize == slot)
    }
    pub(super) const fn begin(&mut self, sequence: u32) -> bool {
        if let Self::Preview {
            pending,
            calculating,
            ..
        } = self
        {
            if *calculating != 0 {
                return false;
            }
            *pending = true;
            *calculating = sequence;
        }
        true
    }
}

unsafe extern "C" fn attach_preview(
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    token: u64,
    initial: abi::Str,
    confirm: u8,
    edit: abi::NativeScreenPreviewFn,
) -> bool {
    let Some(player) = open_player(player) else {
        return false;
    };
    if confirm >= 54 || !lock(&CLIENTS).contains(&player.entity_id()) {
        return false;
    }
    // SAFETY: the mod borrows the short field contents for this call.
    let Some(initial) = (unsafe { initial_text(initial, super::TEXT_UNITS) }) else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if menu.search.is_some() {
            return false;
        }
        if menu.search.is_some() {
            return false;
        }
        let id = menu.sync_id();
        let Some(p) = &mut menu.presentation else {
            return false;
        };
        if p.token != token || p.text.is_some() || p.controls & (1 << confirm) == 0 {
            return false;
        }
        p.text = Some((
            initial.into(),
            Field::Preview {
                confirm,
                pending: false,
                calculating: 0,
                edit,
            },
        ));
        p.send(player, id, None);
        true
    })
}

/// Accept only the last edit of the still-open physical screen, after the callback returned.
pub(super) fn acknowledge(
    player: &Player,
    handler: &crate::inventory_menu::ScreenView,
    token: u64,
    sequence: u32,
    accepted: bool,
) {
    let current = lock(&player.current_screen_handler);
    if !Arc::ptr_eq(&current, handler) {
        return;
    }
    let mut screen = lock(handler);
    let Some(menu) = screen.as_any_mut().downcast_mut::<ManagedScreen>() else {
        return;
    };
    let id = menu.sync_id();
    let Some(p) = menu.presentation.as_mut() else {
        return;
    };
    if p.token != token {
        return;
    }
    let Some((
        _,
        Field::Preview {
            pending,
            calculating,
            ..
        },
    )) = &mut p.text
    else {
        return;
    };
    if *calculating != sequence {
        return;
    }
    *calculating = 0;
    *pending = !accepted;
    let mut data = vec![VERSION, ACK, id];
    data.extend(token.to_be_bytes());
    data.extend(sequence.to_be_bytes());
    data.push(u8::from(accepted));
    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &data));
}

#[cfg(test)]
mod tests {
    use super::{Field, abi};
    unsafe extern "C" fn quote_only(_: abi::WorldRef, _: abi::Str, _: abi::Str) -> bool {
        true
    }
    #[test]
    fn pending_draft_only_blocks_its_confirm_and_cannot_overlap_a_second_callback() {
        let mut field = Field::Preview {
            confirm: 49,
            pending: false,
            calculating: 0,
            edit: quote_only,
        };
        assert!(!field.blocked(49));
        assert!(field.begin(21));
        assert!(field.blocked(49));
        assert!(!field.blocked(45));
        assert!(!field.begin(22));
    }
}
