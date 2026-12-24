//! Explicit Java capability and one-shot acknowledged actual worn-player
//! inventory transition. The ordinary stock base stays active until an exact
//! current owner, grid, datapack generation and connection accept this offer.
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};

use moddedmc_api::abi::{self, EntityRef, Reg, Str, WorldRef, code};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    net::ClientPlatform,
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
    world::World,
};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::{inventory::Inventory, screen_handler::SharedScreenHandler};
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

use super::worn_cargo::{WornCargoOpen, WornCargoScreen};
use crate::{lock, native};

const CHANNEL: &str = "moddedmc:worn_cargo";
const VERSION: u8 = 1;
const HELLO: u8 = 0;
const OFFER: u8 = 1;
const ACK: u8 = 2;
const ACCEPT: u8 = 3;
const REJECT: u8 = 4;
const OWNER_EXIT: u8 = 5;
const CANCEL: u8 = 6;
const MAX_IDS: usize = 256;
const MAX_ID_BYTES: usize = 128;
const MAX_PACKET: usize = 32_768;
const MAX_CLIENTS: usize = 4096;
const OFFER_AGE: Duration = Duration::from_secs(10);
const CHEST: usize = 38;

pub struct Definition {
    pub logical: String,
    blocked_tag: String,
}

pub static TABLE: abi::WornCargoMenuV1 = abi::WornCargoMenuV1 {
    size: size_of::<abi::WornCargoMenuV1>(),
    register,
    request,
};

unsafe extern "C" fn register(reg: Reg, item: Str, action: Str, blocked_tag: Str) -> i32 {
    // SAFETY: the registrar and three strings are borrowed during registration.
    let (staging, item, action, blocked_tag) = unsafe {
        (
            native::staging(reg),
            item.str(),
            action.str(),
            blocked_tag.str(),
        )
    };
    if ![item, action, blocked_tag]
        .iter()
        .all(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES && crate::valid_id(id))
        || item.split_once(':').map(|(namespace, _)| namespace)
            != action.split_once(':').map(|(namespace, _)| namespace)
        || !staging.content_items.iter().any(|entry| entry.id == item)
    {
        return code::INVALID_DEFINITION;
    }
    crate::player_actions::bind_worn_action(
        &mut staging.player_actions,
        action,
        Definition {
            logical: item.to_owned(),
            blocked_tag: blocked_tag.to_owned(),
        },
    )
}

struct Active {
    player: usize,
    world: usize,
    definition: Arc<Definition>,
    used: bool,
}

thread_local! {
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
}

pub struct Scope(Option<Active>);

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            let _ = active.replace(self.0.take());
        });
    }
}

pub fn scope(player: &Player, phase: u8, definition: Option<Arc<Definition>>) -> Scope {
    let next = definition
        .filter(|_| phase == abi::ACTION_PRESSED)
        .map(|definition| Active {
            player: std::ptr::from_ref(player) as usize,
            world: Arc::as_ptr(&player.world()) as usize,
            definition,
            used: false,
        });
    Scope(ACTIVE.with(|active| active.replace(next)))
}

fn claim_scope(player: &Player, world: &World, item: &str) -> Option<Arc<Definition>> {
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let action = active.as_mut()?;
        if action.used
            || action.player != std::ptr::from_ref(player) as usize
            || action.world != std::ptr::from_ref(world) as usize
            || action.definition.logical != item
        {
            return None;
        }
        action.used = true;
        Some(Arc::clone(&action.definition))
    })
}

unsafe extern "C" fn request(world: WorldRef, actor: EntityRef, item: Str, expected: Str) -> bool {
    // SAFETY: the actual synchronous callback's world, actor and item string
    // are borrowed for this call. No handle is retained beyond it.
    let (Some(world), Some(player), item) = (unsafe {
        (
            crate::content::world(world),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            item.str(),
        )
    }) else {
        return false;
    };
    let Some(definition) = claim_scope(player, world, item) else {
        return false;
    };
    let Some(expected) = crate::stacks::read_exact_stack(expected) else {
        return false;
    };
    if expected.item_count != 1 || expected.item.identifier().as_ref() != item {
        return false;
    }
    let Some(owned) = world
        .get_player_by_uuid(player.gameprofile.id)
        .filter(|owned| std::ptr::eq(owned.as_ref(), player))
    else {
        return false;
    };
    request_offer(&owned, definition, expected).is_some()
}

struct Pending {
    sent: Instant,
    token: [u8; 16],
    sync: u8,
    reservation_epoch: u64,
    expected: ItemStack,
    grid: Vec<ItemStack>,
    definition: Arc<Definition>,
    blocked: Arc<BTreeSet<String>>,
    generation: u64,
    world: Weak<World>,
}

struct Client {
    player: Weak<Player>,
    pending: Option<Pending>,
}

static CLIENTS: LazyLock<Mutex<HashMap<Uuid, Client>>> = LazyLock::new(Mutex::default);

impl Client {
    fn same(&self, player: &Arc<Player>) -> bool {
        self.player
            .upgrade()
            .is_some_and(|old| Arc::ptr_eq(&old, player))
    }
}

fn current(player: &Arc<Player>) -> bool {
    !player.get_entity().is_removed()
        && player
            .world()
            .get_player_by_uuid(player.gameprofile.id)
            .is_some_and(|actual| Arc::ptr_eq(&actual, player))
        && matches!(player.client.as_ref(), ClientPlatform::Java(client) if !client.is_closed())
}

fn send(player: &Player, packet: &[u8]) -> bool {
    matches!(player.client.as_ref(), ClientPlatform::Java(client)
        if client.try_send_packet(&CCustomPayload::new(CHANNEL, packet)))
}

fn control(op: u8, token: [u8; 16], sync: u8) -> Vec<u8> {
    let mut packet = vec![VERSION, op];
    packet.extend_from_slice(&token);
    packet.push(sync);
    packet
}

fn write_id(packet: &mut Vec<u8>, id: &str) -> Option<()> {
    if id.is_empty() || id.len() > MAX_ID_BYTES || !crate::valid_id(id) {
        return None;
    }
    packet.push(u8::try_from(id.len()).ok()?);
    packet.extend_from_slice(id.as_bytes());
    (packet.len() <= MAX_PACKET).then_some(())
}

fn offer_packet(pending: &Pending) -> Option<Vec<u8>> {
    if pending.blocked.len() > MAX_IDS {
        return None;
    }
    let mut packet = control(OFFER, pending.token, pending.sync);
    write_id(&mut packet, &pending.definition.logical)?;
    packet.extend_from_slice(&u16::try_from(pending.blocked.len()).ok()?.to_be_bytes());
    for id in pending.blocked.iter() {
        write_id(&mut packet, id)?;
    }
    Some(packet)
}

fn take_pending(player: &Arc<Player>, token: [u8; 16], sync: u8) -> Option<Pending> {
    let mut clients = lock(&CLIENTS);
    let client = clients.get_mut(&player.gameprofile.id)?;
    if !client.same(player)
        || client
            .pending
            .as_ref()
            .is_none_or(|pending| pending.token != token || pending.sync != sync)
    {
        return None;
    }
    client.pending.take()
}

fn no_live_pending(player: &Arc<Player>, now: Instant) -> bool {
    lock(&CLIENTS)
        .get(&player.gameprofile.id)
        .is_some_and(|client| {
            client.same(player)
                && client
                    .pending
                    .as_ref()
                    .is_none_or(|pending| now.saturating_duration_since(pending.sent) >= OFFER_AGE)
        })
}

fn request_offer(
    player: &Arc<Player>,
    definition: Arc<Definition>,
    expected: ItemStack,
) -> Option<()> {
    let now = Instant::now();
    if !current(player)
        || player.is_creative()
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !no_live_pending(player, now)
        || !player.inventory().get_stack(CHEST).are_equal(&expected)
    {
        return None;
    }
    let world = player.world();
    let server = world.server.upgrade()?;
    let generation = server.datapack_manager.generation();
    if generation == 0 {
        return None;
    }
    // This is the very same resolved registered native item-tag membership
    // used by ordinary ports. A missing tag has no members. Carry the exact
    // frozen declared set to prediction, never grant a client authority.
    let blocked = Arc::new(
        crate::tags::resolve_with_manager(
            &server.datapack_manager,
            "item",
            &definition.blocked_tag,
        )
        .unwrap_or_default(),
    );
    if blocked.len() > MAX_IDS || server.datapack_manager.generation() != generation {
        return None;
    }
    let (sync, grid, reservation_epoch) = player.reserve_worn_cargo_view()?;
    let token = *Uuid::new_v4().as_bytes();
    let pending = Pending {
        sent: now,
        token,
        sync,
        reservation_epoch,
        expected,
        grid,
        definition,
        blocked,
        generation,
        world: Arc::downgrade(&world),
    };
    let packet = offer_packet(&pending)?;
    {
        let mut clients = lock(&CLIENTS);
        let client = clients.get_mut(&player.gameprofile.id)?;
        if !client.same(player)
            || client
                .pending
                .as_ref()
                .is_some_and(|pending| now.saturating_duration_since(pending.sent) < OFFER_AGE)
        {
            return None;
        }
        client.pending = Some(pending)
    };
    if !send(player, &packet) {
        let _ = take_pending(player, token, sync);
        return None;
    }
    Some(())
}

fn accept(player: &Arc<Player>, pending: &Pending) -> Option<()> {
    if !current(player)
        || pending.sent.elapsed() >= OFFER_AGE
        || !pending
            .world
            .upgrade()
            .is_some_and(|old| Arc::ptr_eq(&old, &player.world()))
        || !player
            .inventory()
            .get_stack(CHEST)
            .are_equal(&pending.expected)
    {
        return None;
    }
    let server = player.world().server.upgrade()?;
    if server.datapack_manager.generation() != pending.generation {
        return None;
    }
    let blocked = Arc::clone(&pending.blocked);
    let native = Arc::new(Mutex::new(WornCargoScreen::new(
        player,
        WornCargoOpen {
            sync: pending.sync,
            logical: &pending.definition.logical,
            expected: &pending.expected,
            initial_grid: &pending.grid,
            token: pending.token,
            tag_generation: pending.generation,
        },
        Some(server.recipe_manager.clone()),
        Arc::new(move |stack: &ItemStack| !blocked.contains(stack.item.identifier().as_ref())),
    )?));
    let screen: SharedScreenHandler = native.clone();
    if !lock(&native).bind_view(&screen) {
        return None;
    }
    player
        .install_acknowledged_worn_cargo(
            pending.sync,
            pending.reservation_epoch,
            &pending.grid,
            screen,
            || send(player, &control(ACCEPT, pending.token, pending.sync)),
        )
        .then_some(())
}

struct OwnerTick {
    player: usize,
    world: usize,
    before: ItemStack,
    used: bool,
}
thread_local! {
    static OWNER_TICK: RefCell<Option<OwnerTick>> = const { RefCell::new(None) };
}

pub struct OwnerTickScope(Option<OwnerTick>);
impl Drop for OwnerTickScope {
    fn drop(&mut self) {
        OWNER_TICK.with(|scope| {
            let _ = scope.replace(self.0.take());
        });
    }
}

/// The exact actual native carried-item callback's registered physical chest
/// candidate. Native collection already released player inventory locks.
/// Scope never holds a lock across the port callback and cannot authorize
/// another actual player, callback, world, physical slot or arbitrary edit.
pub fn owner_tick_scope(player: &Player, item: u16, slot: u8, count: u8) -> OwnerTickScope {
    let next = (usize::from(slot) == CHEST && count == 1)
        .then(|| player.inventory().get_stack(CHEST))
        .filter(|before| !before.is_empty() && before.item.id == item && before.item_count == 1)
        .map(|before| OwnerTick {
            player: std::ptr::from_ref(player) as usize,
            world: Arc::as_ptr(&player.world()) as usize,
            before,
            used: false,
        });
    OwnerTickScope(OWNER_TICK.with(|scope| scope.replace(next)))
}

/// Called only after the exact ordinary live single chest `compare_equipped`
/// has published its accepted real replacement, with inventory locks gone.
/// A stale concurrent diff cannot be attributed to the carried-item tick.
pub fn accepted_owner_tick_edit(player: &Player, before: &ItemStack, after: &ItemStack) {
    let admitted = OWNER_TICK.with(|scope| {
        let mut scope = scope.borrow_mut();
        let Some(tick) = scope.as_mut() else {
            return false;
        };
        if tick.used
            || tick.player != std::ptr::from_ref(player) as usize
            || tick.world != Arc::as_ptr(&player.world()) as usize
            || !tick.before.are_equal(before)
            || before.item_count != 1
            || after.item_count != 1
            || before.item.id != after.item.id
            || before.are_equal(after)
        {
            return false;
        }
        tick.used = true;
        true
    });
    if !admitted {
        return;
    }
    let Ok(current) = player.current_screen_handler.try_lock() else {
        return;
    };
    let active = current.clone();
    drop(current);
    let Ok(mut screen) = active.try_lock() else {
        return;
    };
    if let Some(worn) = screen.as_any_mut().downcast_mut::<WornCargoScreen>() {
        worn.observe_owner_tick(player, before, after);
    }
}

pub fn notify_owner_exit(player: &Player, token: [u8; 16], sync: u8) {
    send(player, &control(OWNER_EXIT, token, sync));
}

fn cancel(player: &Arc<Player>, token: [u8; 16], sync: u8) {
    if take_pending(player, token, sync).is_some() {
        send(player, &control(REJECT, token, sync));
        return;
    }
    // Do not call close_handled_screen by a stale numeric ID. Mark only the
    // actual exact currently installed token unusable; the regular native
    // screen lifecycle closes that incarnation and retains its payer.
    let active = lock(&player.current_screen_handler).clone();
    let mut screen = lock(&active);
    if let Some(worn) = screen.as_any_mut().downcast_mut::<WornCargoScreen>() {
        worn.cancel_token(token, sync);
    }
}

fn hello(player: &Arc<Player>) {
    let mut clients = lock(&CLIENTS);
    clients.retain(|_, client| client.player.strong_count() != 0);
    if clients
        .get(&player.gameprofile.id)
        .is_some_and(|client| client.same(player))
    {
        return; // A repeated HELLO never replaces a live pending offer.
    }
    if clients.len() < MAX_CLIENTS {
        clients.insert(
            player.gameprofile.id,
            Client {
                player: Arc::downgrade(player),
                pending: None,
            },
        );
    }
}

fn decode_control(data: &[u8]) -> Option<(u8, [u8; 16], u8)> {
    let [VERSION, op @ (ACK | CANCEL), rest @ ..] = data else {
        return None;
    };
    if rest.len() != 17 || !(1..=100).contains(&rest[16]) {
        return None;
    }
    Some((*op, rest[..16].try_into().ok()?, rest[16]))
}

struct Payload;
impl EventRwHandler<PlayerCustomPayloadEvent> for Payload {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL || !current(&event.player) {
                return;
            }
            let player = &event.player;
            if event.data.as_ref() == [VERSION, HELLO] {
                hello(player);
            } else if let Some((op, token, sync)) = decode_control(&event.data) {
                if op == ACK {
                    if let Some(pending) = take_pending(player, token, sync)
                        && accept(player, &pending).is_none()
                    {
                        send(player, &control(REJECT, token, sync));
                    }
                } else {
                    cancel(player, token, sync);
                }
            }
        })
    }
}

struct Leave;
impl EventRwHandler<PlayerLeaveEvent> for Leave {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let mut clients = lock(&CLIENTS);
            if clients
                .get(&event.player.gameprofile.id)
                .is_some_and(|client| client.same(&event.player))
            {
                clients.remove(&event.player.gameprofile.id);
            }
        })
    }
}

pub fn attach(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(Payload),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(Arc::new(Leave), EventPriority::Normal, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_worn_menu_accepts_only_complete_client_controls() {
        let token = [19u8; 16];
        let packet = control(ACK, token, 7);
        assert_eq!(decode_control(&packet), Some((ACK, token, 7)));
        assert_eq!(
            decode_control(&control(CANCEL, token, 7)),
            Some((CANCEL, token, 7))
        );
        for op in [HELLO, OFFER, ACCEPT, REJECT, OWNER_EXIT] {
            assert_eq!(decode_control(&control(op, token, 7)), None);
        }
        assert_eq!(decode_control(&packet[..packet.len() - 1]), None);
        assert_eq!(decode_control(&control(ACK, token, 0)), None);
        assert_eq!(decode_control(&control(ACK, token, 101)), None);
    }
}
