//! Owned, detached survival action contexts exposed through a versioned ABI.
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, Sink, Str, WorldRef};
use pumpkin_core::{
    block::registry::BlockActionResult,
    entity::{
        EntityBase,
        player::connectionless_actor::{ConnectionlessActor, capture_outputs},
    },
};
use pumpkin_data::{BlockDirection, item_stack::ItemStack};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

use crate::{
    content::{block_pos, shared, world},
    lock,
    stacks::read_exact_stack,
};

type OwnedActor = Arc<Mutex<ConnectionlessActor>>;
struct Entry {
    identity: uuid::Uuid,
    actor: OwnedActor,
}
static ACTORS: LazyLock<Mutex<HashMap<u64, Entry>>> = LazyLock::new(Mutex::default);
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

pub static TABLE: abi::ConnectionlessPlayerV1 = abi::ConnectionlessPlayerV1 {
    size: size_of::<abi::ConnectionlessPlayerV1>(),
    create,
    release,
    perform,
};

unsafe extern "C" fn create(raw: WorldRef, identity: *const [u8; 16], name: Str) -> u64 {
    // SAFETY: the world, UUID and name are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return 0;
    };
    // SAFETY: the caller borrows the UUID for the duration of this call.
    let Some(identity) = (unsafe { identity.as_ref() }).map(|id| uuid::Uuid::from_bytes(*id))
    else {
        return 0;
    };
    if identity.is_nil()
        || name.len == 0
        || name.len > 64
        || name.ptr.is_null()
        || world.get_player_by_uuid(identity).is_some()
    {
        return 0;
    }
    // SAFETY: the caller supplies the bounded name bytes for this call.
    let name = unsafe { name.str() };
    if name.is_empty() || name.chars().any(char::is_control) {
        return 0;
    }
    let mut actors = lock(&ACTORS);
    if actors.values().any(|entry| entry.identity == identity) {
        return 0;
    }
    let actor = ConnectionlessActor::new(&world, identity, name.to_owned());
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if handle == 0 {
        return 0;
    }
    actors.insert(
        handle,
        Entry {
            identity,
            actor: Arc::new(Mutex::new(actor)),
        },
    );
    handle
}

unsafe extern "C" fn release(handle: u64) {
    // Dropping can clear a mining animation; do it outside the registry lock.
    let actor = lock(&ACTORS).remove(&handle);
    drop(actor);
}

const fn status(result: &BlockActionResult) -> u8 {
    if result.consumes_action() {
        abi::ACTOR_APPLIED
    } else if matches!(result, BlockActionResult::Fail) {
        abi::ACTOR_REJECTED
    } else {
        abi::ACTOR_PASS
    }
}

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn perform(
    raw: WorldRef,
    handle: u64,
    request: *const abi::ConnectionlessPlayerAction,
    sink: Sink,
    experience: *mut u64,
) -> u8 {
    // SAFETY: both borrowed pointers are valid for the synchronous ABI call.
    let (Some(world), Some(request), Some(experience)) =
        (unsafe { world(raw) }, unsafe { request.as_ref() }, unsafe {
            experience.as_mut()
        })
    else {
        return 0;
    };
    let [x, y, z] = request.position.0;
    if ![x, y, z].into_iter().all(f64::is_finite)
        || !request.yaw.is_finite()
        || !request.pitch.is_finite()
        || !(-90.0..=90.0).contains(&request.pitch)
        || request.action > abi::ACTOR_CANCEL
    {
        return 0;
    }
    let hand = if request.hand.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = read_exact_stack(request.hand) {
        stack
    } else {
        return 0;
    };
    let face = BlockDirection::from_index(request.face);
    let pos = block_pos(request.target_block);
    if matches!(
        request.action,
        abi::ACTOR_USE_BLOCK | abi::ACTOR_PUNCH_BLOCK
    ) && (face.is_none() || world.get_block_state_id_if_loaded(&pos).is_none())
    {
        return 0;
    }
    let face = face.unwrap_or(BlockDirection::Down);
    if request.action == abi::ACTOR_USE_BLOCK
        && !request
            .cursor
            .iter()
            .all(|value| (0.0..=1.0).contains(value))
    {
        return 0;
    }
    if request.action == abi::ACTOR_PUNCH_BLOCK && request.mining_ticks > 200 {
        return 0;
    }
    let Some(actor) = lock(&ACTORS).get(&handle).map(|entry| entry.actor.clone()) else {
        return 0;
    };
    // Never hold the global registry lock across native callbacks. Reject a
    // recursive action against the same actor instead of deadlocking.
    let Ok(mut actor) = actor.try_lock() else {
        return 0;
    };
    if !std::ptr::eq(world, Arc::as_ptr(&actor.player().world())) {
        return 0;
    }
    actor.set_pose(Vector3::new(x, y, z), request.yaw, request.pitch);
    actor.set_hand(hand);
    let (result, mut output) = capture_outputs(world, || match request.action {
        abi::ACTOR_USE_BLOCK => {
            let [x, y, z] = request.cursor;
            status(&actor.use_block(pos, face, Vector3::new(x, y, z)))
        }
        abi::ACTOR_USE_ITEM => status(&actor.use_item()),
        abi::ACTOR_INTERACT | abi::ACTOR_ATTACK => {
            let target = world
                .get_player_by_id(request.target_entity)
                .map(|player| player as Arc<dyn EntityBase>)
                .or_else(|| world.get_entity_by_id(request.target_entity));
            target.map_or(abi::ACTOR_REJECTED, |target| {
                status(&actor.interact(&target, request.action == abi::ACTOR_ATTACK))
            })
        }
        abi::ACTOR_PUNCH_BLOCK => {
            if actor.punch_block(pos, face, request.mining_ticks) {
                abi::ACTOR_APPLIED
            } else {
                abi::ACTOR_PASS
            }
        }
        _ => {
            actor.cancel_mining();
            abi::ACTOR_APPLIED
        }
    });
    output.items.extend(actor.take_overflow());
    let hand = actor.hand();
    *experience = output.experience;
    let hand_image = hand.to_nbt().map(|tag| Nbt::from(tag).write_canonical());
    // SAFETY: every image remains live for its synchronous sink invocation.
    unsafe {
        (sink.put)(
            sink.ctx,
            0,
            hand_image
                .as_ref()
                .map_or(Str::EMPTY, |bytes| Str::new(bytes)),
        );
    };
    for (index, stack) in output.items.into_iter().enumerate() {
        if let Some(tag) = stack.to_nbt() {
            let bytes = Nbt::from(tag).write_canonical();
            // SAFETY: the image remains live for the synchronous sink invocation.
            unsafe { (sink.put)(sink.ctx, index as u64 + 1, Str::new(&bytes)) };
        }
    }
    result
}
