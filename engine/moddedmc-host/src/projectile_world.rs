use std::{
    collections::BTreeMap,
    ptr,
    sync::{Arc, LazyLock, Mutex},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{block::blocks::tnt::TNTBlock, entity::EntityBase, world::World};
use pumpkin_data::{FacingExt, block_properties::Facing, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

pub static PROJECTILE_WORLD: abi::ProjectileWorldV1 = abi::ProjectileWorldV1 {
    size: size_of::<abi::ProjectileWorldV1>(),
    register_dispense: crate::content::register_dispense,
    prime_tnt,
    spawn_ownerless_controlled: crate::entities::spawn_ownerless_controlled,
};

pub fn dispense(world: &Arc<World>, position: &BlockPos, facing: Facing, stack: &ItemStack) -> u8 {
    let Some(callback) = crate::content::dispenser_callback(stack.item.id) else {
        return 0;
    };
    let Some(saved) = stack.to_nbt() else {
        return 0;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return 0;
    }
    // SAFETY: world and saved stack are borrowed for the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            crate::native::pos(*position),
            facing.to_block_direction() as u8,
            Str::new(&bytes),
        )
    }
}

unsafe extern "C" fn prime_tnt(raw: WorldRef, position: abi::Pos, fuse: u32, igniter: i32) -> bool {
    // SAFETY: world is borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }).and_then(crate::content::shared)
    else {
        return false;
    };
    let position = crate::content::block_pos(position);
    if !(1..=i16::MAX as u32).contains(&fuse)
        || world.get_block_state_id_if_loaded(&position).is_none()
    {
        return false;
    }
    let owner = world.get_entity_by_id(igniter);
    if igniter != -1 && owner.is_none() {
        return false;
    }
    TNTBlock::prime_by_with_fuse(
        &world,
        &position,
        fuse,
        owner.as_deref().map(EntityBase::get_entity),
    )
}

const FLIGHT: &str = "controlled_projectile";
static RESUME: LazyLock<Mutex<BTreeMap<String, abi::ProjectileResumeFn>>> =
    LazyLock::new(Mutex::default);

pub static STATE: abi::ProjectileStateV1 = abi::ProjectileStateV1 {
    size: size_of::<abi::ProjectileStateV1>(),
    register_resume,
    spawn,
    set_state,
    compare_hand,
};

unsafe extern "C" fn register_resume(reg: abi::Reg, callback: abi::ProjectileResumeFn) -> i32 {
    // SAFETY: the registrar is borrowed for registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .content_hooks
        .projectile_resume;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn commit_resume(mod_id: &str, callback: Option<abi::ProjectileResumeFn>) {
    if let Some(callback) = callback {
        crate::lock(&RESUME).insert(mod_id.to_owned(), callback);
    }
}

pub fn resume(projectile: &dyn EntityBase) {
    let base = projectile.get_entity();
    let Some(NbtTag::Compound(flight)) = base.get_custom_data("moddedmc", FLIGHT) else {
        return;
    };
    let (Some(mod_id), Some(state)) = (flight.get_string("mod"), flight.get_byte_array("state"))
    else {
        return;
    };
    if state.is_empty() || state.len() > abi::MAX_PROJECTILE_STATE {
        return;
    }
    let callback = crate::lock(&RESUME).get(mod_id).copied();
    if let Some(callback) = callback {
        let state: Vec<_> = state.iter().map(|b| b.cast_unsigned()).collect();
        let world = base.world.load();
        // SAFETY: the world, entity and payload are borrowed throughout the callback.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                (&raw const projectile).cast(),
                Str::new(&state),
            );
        }
    }
}

fn state_bytes(state: Str) -> Option<Box<[i8]>> {
    if state.ptr.is_null() || !(1..=abi::MAX_PROJECTILE_STATE).contains(&state.len) {
        return None;
    }
    // SAFETY: the SDK borrows the state byte range for this call.
    Some(
        unsafe { state.bytes() }
            .iter()
            .map(|b| b.cast_signed())
            .collect(),
    )
}

fn registered_mod(mod_id: Str) -> Option<String> {
    if mod_id.ptr.is_null() || !(1..=128).contains(&mod_id.len) {
        return None;
    }
    // SAFETY: the SDK borrows the ID byte range for this call.
    let mod_id = std::str::from_utf8(unsafe { mod_id.bytes() }).ok()?;
    crate::lock(&RESUME)
        .get_key_value(mod_id)
        .map(|(key, _)| key.clone())
}

fn prepare(
    world: &Arc<World>,
    mod_id: &str,
    owner: Option<Uuid>,
    shot: &abi::StatefulProjectileSpawn,
) -> Option<Arc<dyn EntityBase>> {
    use pumpkin_core::entity::projectile::queue_controlled_projectile_resume;

    let bytes = state_bytes(shot.state)?;
    let native = abi::ControlledProjectileSpawn {
        uuid: *Uuid::new_v4().as_bytes(),
        kind: shot.kind,
        position: shot.position,
        velocity: shot.velocity,
    };
    let projectile = crate::journaled_projectiles::make_projectile(world, owner, &native)?;
    let mut flight = NbtCompound::new();
    flight.put_string("mod", mod_id.to_owned());
    flight.put("state", NbtTag::ByteArray(bytes));
    let base = projectile.get_entity();
    base.set_custom_data("moddedmc", FLIGHT, NbtTag::Compound(flight));
    queue_controlled_projectile_resume(base);
    Some(projectile)
}

unsafe extern "C" fn spawn(
    raw: WorldRef,
    mod_id: Str,
    owner: i32,
    shot: *const abi::StatefulProjectileSpawn,
) -> i32 {
    // SAFETY: world and shot descriptor are borrowed for the call.
    let (Some(world), Some(shot), Some(mod_id)) = (
        unsafe { crate::content::world(raw) }.and_then(crate::content::shared),
        unsafe { shot.as_ref() },
        registered_mod(mod_id),
    ) else {
        return -1;
    };
    let owner = if owner == -1 {
        None
    } else {
        let Some(owner) = world.get_entity_by_id(owner) else {
            return -1;
        };
        Some(owner.get_entity().entity_uuid)
    };
    let Some(projectile) = prepare(&world, &mod_id, owner, shot) else {
        return -1;
    };
    let id = projectile.get_entity().entity_id;
    if world.spawn_entity(projectile) {
        id
    } else {
        -1
    }
}

unsafe extern "C" fn set_state(raw: abi::EntityRef, state: Str) -> bool {
    if state.ptr.is_null() || !(1..=abi::MAX_PROJECTILE_STATE).contains(&state.len) {
        return false;
    }
    // SAFETY: the entity and state are borrowed for the call.
    let (Some(projectile), bytes) = (unsafe { crate::content::entity(raw) }, unsafe {
        state.bytes()
    }) else {
        return false;
    };
    let base = projectile.get_entity();
    let _mutation = base.checkpoint_mutation();
    if base.is_removed() {
        return false;
    }
    let mut data = crate::lock(&base.custom_data);
    let Some(NbtTag::Compound(namespace)) = data.child_tags.get_mut("moddedmc") else {
        return false;
    };
    let Some(NbtTag::Compound(flight)) = namespace.child_tags.get_mut(FLIGHT) else {
        return false;
    };
    let Some(NbtTag::ByteArray(saved)) = flight.child_tags.get_mut("state") else {
        return false;
    };
    if saved.len() == bytes.len() {
        for (saved, new) in saved.iter_mut().zip(bytes) {
            *saved = new.cast_signed();
        }
    } else {
        *saved = bytes.iter().map(|b| b.cast_signed()).collect();
    }
    true
}

unsafe extern "C" fn compare_hand(
    raw: WorldRef,
    mod_id: Str,
    player: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    shots: *const abi::StatefulProjectileSpawn,
    count: usize,
) -> bool {
    if shots.is_null() || !(1..=abi::MAX_PROJECTILE_BATCH).contains(&count) {
        return false;
    }
    let Some(mod_id) = registered_mod(mod_id) else {
        return false;
    };
    // SAFETY: the SDK provides a borrowed array of initialized launch descriptors.
    let shots = unsafe { std::slice::from_raw_parts(shots, count) };
    // SAFETY: the handles and saved images remain valid through settlement.
    unsafe {
        crate::journaled_projectiles::launch(
            raw,
            player,
            stack,
            expected,
            replacement,
            |world, dimension, owner| {
                let batch = Uuid::new_v4();
                let mut chunk = None;
                shots
                    .iter()
                    .zip(0_i32..)
                    .map(|(shot, order)| {
                        let projectile = prepare(world, &mod_id, Some(owner), shot)?;
                        let position = projectile.get_entity().chunk_pos.load();
                        if *chunk.get_or_insert(position) != position {
                            return None;
                        }
                        crate::journaled_projectiles::publication_edit(
                            dimension,
                            projectile.as_ref(),
                            Some((batch, order)),
                        )
                    })
                    .collect()
            },
        )
    }
}
