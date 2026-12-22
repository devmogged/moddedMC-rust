//! Optional, read-only dependency graph for an explicitly opened managed view.
//! The client may zoom/pan but sends no graph action back.
use super::{CHANNEL, CLIENTS, Player, VERSION, abi, lock, open_player, with_view};
use pumpkin_inventory::screen_handler::ScreenHandler;
use pumpkin_protocol::java::client::play::CCustomPayload;
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex},
};

pub(super) const HELLO: u8 = 23;
const FRAME: u8 = 24;
const LIMIT: usize = 512 * 1024;
static CAPABLE: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
pub(super) fn join(player: &Player) {
    if lock(&CLIENTS).contains(&player.entity_id()) {
        lock(&CAPABLE).insert(player.entity_id());
    }
}
pub(super) fn leave(id: i32) {
    lock(&CAPABLE).remove(&id);
}
pub(super) unsafe extern "C" fn available(raw: abi::PlayerRef) -> bool {
    open_player(raw).is_some_and(|p| lock(&CAPABLE).contains(&p.entity_id()))
}

fn packet(id: u8, token: u64, nodes: &[abi::ScreenTreeNode]) -> Option<Vec<u8>> {
    let mut bytes = vec![VERSION, FRAME, id];
    bytes.extend_from_slice(&token.to_be_bytes());
    bytes.extend_from_slice(&u16::try_from(nodes.len()).ok()?.to_be_bytes());
    for (index, n) in nodes.iter().enumerate() {
        if (index == 0) != (n.parent == 0) || usize::from(n.parent) > index {
            return None;
        }
        let stack = crate::stacks::read_stack(n.stack)?;
        if stack.is_empty() {
            return None;
        }
        let item = crate::inventory_menu::recipe_book::wire(&stack)?;
        if bytes.len() + 38 + item.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&n.parent.to_be_bytes());
        for amount in [n.needed, n.available, n.to_craft, n.missing] {
            bytes.extend_from_slice(&i64::try_from(amount).ok()?.to_be_bytes());
        }
        bytes.extend_from_slice(&u32::try_from(item.len()).ok()?.to_be_bytes());
        bytes.extend_from_slice(&item);
    }
    Some(bytes)
}

pub(super) unsafe extern "C" fn attach(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    token: u64,
    nodes: *const abi::ScreenTreeNode,
    count: usize,
) -> bool {
    let Some(player) = open_player(raw) else {
        return false;
    };
    if count > abi::MAX_SCREEN_TREE_NODES
        || (count != 0 && nodes.is_null())
        || !lock(&CAPABLE).contains(&player.entity_id())
    {
        return false;
    }
    let nodes = if count == 0 {
        &[]
    } else {
        // SAFETY: non-null for this nonzero bounded count; the SDK borrows the initialized array through this call.
        unsafe { std::slice::from_raw_parts(nodes, count) }
    };
    with_view(player, kind, inventory, |menu| {
        if menu.presentation.as_ref().is_none_or(|p| p.token != token) {
            return false;
        }
        // An unrepresentable superseding quote clears the previous tree. The
        // ordinary paginated list and all independently authorized controls stay.
        let encoded = packet(menu.sync_id(), token, nodes);
        let valid = encoded.is_some();
        if let Some(bytes) = encoded.or_else(|| packet(menu.sync_id(), token, &[])) {
            player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        }
        valid
    })
}
