use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use moddedmc_api::abi::{self, EntityRef, RemoteViewInput};
use pumpkin_core::{
    entity::{EntityBase, living::LivingEntity, player::Player},
    net::ClientPlatform,
    plugin::{
        BoxFuture, EventRwHandler,
        api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
    },
    server::Server,
};
use pumpkin_protocol::java::{
    client::play::{CCustomPayload, CSetCamera},
    server::play::SPlayerInput,
};
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:remote_view";
const INPUT_TIMEOUT: Duration = Duration::from_secs(2);
const MOVEMENT: i8 = SPlayerInput::FORWARD
    | SPlayerInput::BACKWARD
    | SPlayerInput::LEFT
    | SPlayerInput::RIGHT
    | SPlayerInput::JUMP;
static NEXT_GENERATION: AtomicU32 = AtomicU32::new(1);
static LEASES: LazyLock<Mutex<HashMap<Uuid, Lease>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_LEASES: AtomicBool = AtomicBool::new(false);

struct Lease {
    player: Weak<Player>,
    dimension: Uuid,
    target_id: i32,
    target_uuid: Uuid,
    generation: u32,
    borrowed: bool,
    received_at: Instant,
    input: Option<RemoteViewInput>,
}

impl Lease {
    fn for_player(&self, player: &Player) -> bool {
        std::ptr::eq(self.player.as_ptr(), player) && player.world().uuid == self.dimension
    }

    fn live_for(&self, player: &Player, now: Instant) -> bool {
        self.for_player(player)
            && now.duration_since(self.received_at) < INPUT_TIMEOUT
            && player.get_entity().is_alive()
            && (!self.borrowed
                || (player.living_entity.is_alive()
                    && player.get_camera_entity_id() == player.entity_id()))
            && player
                .world()
                .get_entity_by_id(self.target_id)
                .is_some_and(|target| {
                    if self.borrowed && !living_body_alive(target.as_ref()) {
                        return false;
                    }
                    let target = target.get_entity();
                    target.entity_uuid == self.target_uuid
                        && target.is_alive()
                        && !target.is_removed()
                })
    }
}

pub static REMOTE_VIEW: abi::RemoteViewV1 = abi::RemoteViewV1 {
    size: size_of::<abi::RemoteViewV1>(),
    begin,
    input,
    end,
};

pub static BORROWED_CAMERA: abi::BorrowedCameraV1 = abi::BorrowedCameraV1 {
    size: size_of::<abi::BorrowedCameraV1>(),
    begin: begin_borrowed,
    movement_keys: borrowed_movement,
    end: end_borrowed,
};

fn send(player: &Player, generation: u32, target: i32) {
    let mut payload = [0; 8];
    payload[..4].copy_from_slice(&generation.to_be_bytes());
    payload[4..].copy_from_slice(&target.to_be_bytes());
    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &payload));
}

fn send_lease(player: &Player, generation: u32, target_id: Option<i32>, borrowed: bool) {
    if borrowed {
        // Native spectator tracking moves the body every tick. A borrowed view
        // changes only the stock client's camera and leaves that state alone.
        if player.get_camera_entity_id() == player.entity_id() {
            player.try_send_client_packet(&CSetCamera::new(
                target_id.unwrap_or_else(|| player.entity_id()).into(),
            ));
        }
    } else {
        send(player, generation, target_id.unwrap_or(-1));
    }
}

fn living_body_alive(entity: &dyn EntityBase) -> bool {
    // Entity::is_alive only checks removal. Living bodies remain indexed
    // through their death sequence and must not retain a borrowed camera.
    entity
        .get_living_entity()
        .is_none_or(LivingEntity::is_alive)
}

fn participants<'a>(
    pilot: &'a dyn EntityBase,
    target: &'a dyn EntityBase,
) -> Option<(&'a Player, &'a pumpkin_core::entity::Entity)> {
    let player = pilot.get_player()?;
    let target = target.get_entity();
    let world = player.world();
    (player.entity_id() != target.entity_id
        && target.is_alive()
        && !target.is_removed()
        && Arc::ptr_eq(&world, &target.world.load()))
    .then_some((player, target))
}

unsafe extern "C" fn begin(pilot: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both actors are borrowed for this call.
    unsafe { begin_mode(pilot, target, false) }
}

unsafe extern "C" fn begin_borrowed(pilot: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both actors are borrowed for this call.
    unsafe { begin_mode(pilot, target, true) }
}

unsafe fn begin_mode(pilot: EntityRef, target: EntityRef, borrowed: bool) -> bool {
    // SAFETY: both entity handles are borrowed for this call.
    let (Some(pilot), Some(target)) = (unsafe { crate::content::entity(pilot) }, unsafe {
        crate::content::entity(target)
    }) else {
        return false;
    };
    if borrowed && (!living_body_alive(pilot) || !living_body_alive(target)) {
        return false;
    }
    let Some((player, target)) = participants(pilot, target) else {
        return false;
    };
    if borrowed
        && (!matches!(player.client.as_ref(), ClientPlatform::Java(_))
            || player.get_camera_entity_id() != player.entity_id())
    {
        return false;
    }
    let uuid = player.gameprofile.id;
    let world = player.world();
    let Some(arc) = world
        .get_player_by_uuid(uuid)
        .filter(|arc| std::ptr::eq(arc.as_ref(), player))
    else {
        return false;
    };
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    let lease = Lease {
        player: Arc::downgrade(&arc),
        dimension: world.uuid,
        target_id: target.entity_id,
        target_uuid: target.entity_uuid,
        generation,
        borrowed,
        received_at: Instant::now(),
        input: None,
    };
    {
        let mut leases = crate::lock(&LEASES);
        if leases
            .get(&uuid)
            .is_some_and(|lease| borrowed || lease.borrowed)
        {
            return false;
        }
        leases.insert(uuid, lease);
        HAS_LEASES.store(true, Ordering::Release);
    };
    send_lease(player, generation, Some(target.entity_id), borrowed);
    true
}

unsafe extern "C" fn input(pilot: EntityRef, target: EntityRef, out: *mut RemoteViewInput) -> i32 {
    // SAFETY: the entity handles and output are borrowed for this call.
    let (Some(pilot), Some(target), Some(out)) = (
        unsafe { crate::content::entity(pilot) },
        unsafe { crate::content::entity(target) },
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let Some((player, target)) = participants(pilot, target) else {
        return -1;
    };
    let leases = crate::lock(&LEASES);
    let Some(lease) = leases.get(&player.gameprofile.id).filter(|lease| {
        !lease.borrowed
            && lease.target_uuid == target.entity_uuid
            && lease.target_id == target.entity_id
            && lease.for_player(player)
            && lease.received_at.elapsed() < INPUT_TIMEOUT
    }) else {
        return -1;
    };
    lease.input.map_or(0, |value| {
        *out = value;
        1
    })
}

unsafe extern "C" fn borrowed_movement(pilot: EntityRef, target: EntityRef) -> i32 {
    // SAFETY: both actors are borrowed for the duration of this callback.
    let (Some(pilot), Some(target)) = (unsafe { crate::content::entity(pilot) }, unsafe {
        crate::content::entity(target)
    }) else {
        return -1;
    };
    let Some((player, target)) = participants(pilot, target) else {
        return -1;
    };
    let now = Instant::now();
    let mut leases = crate::lock(&LEASES);
    let Some(lease) = leases.get_mut(&player.gameprofile.id).filter(|lease| {
        lease.borrowed
            && lease.target_uuid == target.entity_uuid
            && lease.target_id == target.entity_id
            && lease.live_for(player, now)
    }) else {
        return -1;
    };
    lease.received_at = now;
    i32::from(player.last_input.load(Ordering::Relaxed) & MOVEMENT != 0)
}

unsafe extern "C" fn end(pilot: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both actors are borrowed for this call.
    unsafe { end_mode(pilot, target, false) }
}
unsafe extern "C" fn end_borrowed(pilot: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both actors are borrowed for this call.
    unsafe { end_mode(pilot, target, true) }
}
unsafe fn end_mode(pilot: EntityRef, target: EntityRef, borrowed: bool) -> bool {
    // SAFETY: both entity handles are borrowed, including targets that are being removed.
    let (Some(player), Some(target)) = (
        unsafe { crate::content::entity(pilot) }.and_then(EntityBase::get_player),
        unsafe { crate::content::entity(target) },
    ) else {
        return false;
    };
    {
        let mut leases = crate::lock(&LEASES);
        let key = player.gameprofile.id;
        if !leases.get(&key).is_some_and(|lease| {
            lease.borrowed == borrowed
                && lease.target_uuid == target.get_entity().entity_uuid
                && lease.for_player(player)
        }) {
            return false;
        }
        if let Some(lease) = leases.remove(&key) {
            send_lease(player, lease.generation, None, lease.borrowed);
        }
    }
    true
}

pub fn tick() {
    if !HAS_LEASES.load(Ordering::Acquire) {
        return;
    }
    let mut leases = crate::lock(&LEASES);
    if leases.is_empty() {
        HAS_LEASES.store(false, Ordering::Release);
        return;
    }
    let now = Instant::now();
    leases.retain(|_, lease| {
        let Some(player) = lease.player.upgrade() else {
            return false;
        };
        if lease.live_for(&player, now) {
            true
        } else {
            send_lease(&player, lease.generation, None, lease.borrowed);
            false
        }
    });
    if leases.is_empty() {
        HAS_LEASES.store(false, Ordering::Release);
    }
}

pub struct InputHandler;

impl EventRwHandler<PlayerCustomPayloadEvent> for InputHandler {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL {
                return;
            }
            let data: &[u8] = event.data.as_ref();
            let Ok(packet) = <&[u8; 17]>::try_from(data) else {
                return;
            };
            let generation = u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]);
            let mut leases = crate::lock(&LEASES);
            let uuid = event.player.gameprofile.id;
            let Some(lease) = leases.get_mut(&uuid).filter(|lease| {
                !lease.borrowed
                    && lease.generation == generation
                    && lease.live_for(&event.player, Instant::now())
            }) else {
                return;
            };
            if packet[4] == 0 {
                leases.remove(&uuid);
                return;
            }
            let yaw = f32::from_be_bytes([packet[5], packet[6], packet[7], packet[8]]);
            let pitch = f32::from_be_bytes([packet[9], packet[10], packet[11], packet[12]]);
            if packet[4] != 1
                || !(-180.0..=180.0).contains(&yaw)
                || !(-90.0..=90.0).contains(&pitch)
            {
                return;
            }
            lease.received_at = Instant::now();
            lease.input = Some(RemoteViewInput {
                yaw,
                pitch,
                aimed_entity: i32::from_be_bytes([packet[13], packet[14], packet[15], packet[16]]),
            });
        })
    }
}
