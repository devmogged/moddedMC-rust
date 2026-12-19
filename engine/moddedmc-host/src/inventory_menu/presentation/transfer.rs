//! The client selects a recipe by name. Only the server supplies the ingredients.
use super::{
    CHANNEL, NEXT_TOKEN, Ordering, Player, Server, VERSION, abi, is_client, lock, open_player,
    same_owner, with_view,
};
use pumpkin_inventory::{crafting::recipe_provider::RecipeProvider, screen_handler::ScreenHandler};
use pumpkin_protocol::java::client::play::CCustomPayload;
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex, Weak, atomic::AtomicBool},
};

const TRANSFER: u8 = 6;

pub static TABLE: abi::ManagedRecipeTransferV1 = abi::ManagedRecipeTransferV1 {
    size: size_of::<abi::ManagedRecipeTransferV1>(),
    attach,
};

#[derive(Clone, Copy)]
pub struct Binding {
    token: u64,
    last_input: u32,
    kind: u64,
    mod_idx: usize,
    inventory: u64,
    revision: u64,
    generation: u64,
    callback: abi::ManagedRecipeTransferFn,
}

unsafe extern "C" fn attach(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    callback: abi::ManagedRecipeTransferFn,
) -> bool {
    let (Some(player), Some(server)) = (open_player(raw), crate::native::SERVER.get()) else {
        return false;
    };
    if !is_client(player) {
        return false;
    }
    let Some(revision) = server.recipe_manager.recipe_revision() else {
        return false;
    };
    let Some(mod_idx) = crate::inventory_menu::KINDS
        .read()
        .ok()
        .and_then(|kinds| kinds.get(&kind).map(|entry| entry.mod_idx))
    else {
        return false;
    };
    with_view(player, kind, inventory, |menu| {
        if menu.transfer.is_some() {
            return false;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        menu.transfer = Some(Binding {
            token,
            last_input: 0,
            kind,
            mod_idx,
            inventory,
            revision,
            generation: server.datapack_manager.generation(),
            callback,
        });
        let mut packet = [0u8; 11];
        packet[..3].copy_from_slice(&[VERSION, TRANSFER, menu.sync_id()]);
        packet[3..].copy_from_slice(&token.to_be_bytes());
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &packet));
        true
    })
}

pub(super) fn request(bytes: &[u8]) -> Option<(u64, u32, &str)> {
    let [VERSION, TRANSFER, rest @ ..] = bytes else {
        return None;
    };
    let (token, rest) = rest.split_at_checked(8)?;
    let (sequence, name) = rest.split_at_checked(4)?;
    let id = std::str::from_utf8(name).ok()?;
    crate::inventory_menu::recipe_book::valid_id(id).then_some((
        u64::from_be_bytes(token.try_into().ok()?),
        u32::from_be_bytes(sequence.try_into().ok()?),
        id,
    ))
}

struct Pending {
    player: Weak<Player>,
    binding: Binding,
    id: String,
}

// A storage debit can require the serial world tick. Keep at most the last
// accepted request per player, including while the server is frozen.
static QUEUED: LazyLock<Mutex<BTreeMap<i32, Pending>>> = LazyLock::new(Mutex::default);
static HAS_WORK: AtomicBool = AtomicBool::new(false);

pub(super) fn leave(player: &Player) {
    let id = player.entity_id();
    let mut queued = lock(&QUEUED);
    if queued
        .get(&id)
        .is_some_and(|entry| same_owner(&entry.player, player))
    {
        queued.remove(&id);
    }
}

pub fn tick(server: &Server) {
    if !HAS_WORK.swap(false, Ordering::AcqRel) {
        return;
    }
    let pending = std::mem::take(&mut *lock(&QUEUED));
    for request in pending.into_values() {
        if let Some(player) = request.player.upgrade() {
            request.binding.apply(server, &player, &request.id);
        }
    }
}

impl Binding {
    pub(super) fn enqueue(self, player: &Arc<Player>, id: &str) {
        let mut queued = lock(&QUEUED);
        let key = player.entity_id();
        if queued.get(&key).is_some_and(|request| {
            (request.binding.token, request.binding.last_input) >= (self.token, self.last_input)
        }) {
            return;
        }
        queued.insert(
            key,
            Pending {
                player: Arc::downgrade(player),
                binding: self,
                id: id.to_owned(),
            },
        );
        HAS_WORK.store(true, Ordering::Release);
    }

    fn current(self, player: &Player) -> bool {
        if !player.living_entity.is_alive() || player.is_spectator() || !is_client(player) {
            return false;
        }
        with_view(player, self.kind, self.inventory, |menu| {
            menu.transfer.is_some_and(|binding| {
                binding.token == self.token && binding.last_input == self.last_input
            }) && lock(&menu.get_behaviour().cursor_stack).is_empty()
        })
    }

    pub(super) fn sequence(&mut self, token: u64) -> Option<&mut u32> {
        (self.token == token).then_some(&mut self.last_input)
    }

    fn apply(self, server: &Server, player: &Player, id: &str) {
        let recipes = server.recipe_manager.as_ref();
        let unchanged = || {
            recipes.recipe_revision() == Some(self.revision)
                && server.datapack_manager.generation() == self.generation
        };
        if !unchanged() || !self.current(player) {
            return;
        }
        let Some((identity, cells)) =
            crate::crafting::transfer::resolve(recipes, &server.datapack_manager, id)
        else {
            return;
        };
        let alternatives = cells.each_ref().map(|cell| {
            cell.iter()
                .map(|key| abi::Str::from(key.as_str()))
                .collect::<Vec<_>>()
        });
        let slots = alternatives.each_ref().map(|cell| abi::ManagedRecipeCell {
            alternatives: cell.as_ptr(),
            count: cell.len(),
        });
        if !unchanged() || !self.current(player) {
            return;
        }
        let world = player.world();
        let raw = std::ptr::from_ref(world.as_ref()).cast();
        // SAFETY: the callback borrows this live player, world and the complete
        // server-resolved recipe. All backing strings and lists live across the call.
        crate::content::with_tick_owner(raw, self.mod_idx, || unsafe {
            (self.callback)(
                raw,
                abi::PlayerRef(std::ptr::from_ref(player).cast()),
                self.inventory,
                abi::Str::from(identity.as_str()),
                &raw const slots,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::request;

    #[test]
    fn transfer_request_accepts_only_a_single_bounded_resource_name() {
        let mut data = vec![1, 6, 0, 0, 0, 0, 0, 0, 1, 2, 0, 0, 1, 3];
        for end in 0..=data.len() {
            assert!(request(&data[..end]).is_none());
        }
        data.extend_from_slice(b"farmersdelight:rice_from_bag");
        assert_eq!(
            request(&data),
            Some((258, 259, "farmersdelight:rice_from_bag"))
        );
        data[1] = 4;
        assert!(request(&data).is_none());
        data[1] = 6;
        for name in [
            "stone",
            "x:",
            "x:../a",
            "x:f//b",
            "x:f\0b",
            "x:a:b",
            &format!("x:{}", "z".repeat(255)),
        ] {
            data.truncate(14);
            data.extend_from_slice(name.as_bytes());
            assert!(request(&data).is_none(), "{name:?}");
        }
    }
}
