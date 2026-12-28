//! Guarded saved entity data and archive-backed mutation.

use std::io::Cursor;

use super::{Entity, Nbt, PoisonError, Str, abi, commit_journal_data, data_key, entity};
use pumpkin_nbt::deserializer::NbtReadHelperJava;

pub unsafe extern "C" fn opaque_data(raw: abi::EntityRef, key: Str, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed during this synchronous read.
    let (Some(base), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    let saved = crate::lock(base.get_entity().custom_data())
        .get(key)
        .cloned();
    let Some(pumpkin_nbt::tag::NbtTag::ByteArray(bytes)) = saved else {
        return false;
    };
    let bytes: Vec<u8> = bytes.iter().map(|&byte| byte as u8).collect();
    // SAFETY: bytes remain live until the sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn set_opaque_data(raw: abi::EntityRef, key: Str, bytes: Str) -> bool {
    use pumpkin_nbt::tag::NbtTag;
    // SAFETY: the entity is borrowed during this synchronous mutation.
    let (Some(base), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    if bytes.len > abi::MAX_ENTITY_DATA_BYTES || (bytes.len != 0 && bytes.ptr.is_null()) {
        return false;
    }
    let value = if bytes.len == 0 {
        None
    } else {
        // SAFETY: the checked nonempty buffer is borrowed for this call.
        Some(NbtTag::ByteArray(
            unsafe { bytes.bytes() }
                .iter()
                .map(|&byte| byte as i8)
                .collect(),
        ))
    };
    let base = base.get_entity();
    let _mutation = base.checkpoint_mutation();
    let mut saved = crate::lock(base.custom_data());
    if let Some(value) = value {
        saved.child_tags.insert(key.into(), value);
    } else {
        saved.child_tags.remove(key);
    }
    true
}

pub unsafe extern "C" fn data(raw: abi::EntityRef, key: Str, out: abi::Sink) -> bool {
    // SAFETY: the entity is live for the callback.
    let (Some(entity), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    let saved = entity
        .get_entity()
        .custom_data()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_compound(key)
        .cloned();
    let Some(saved) = saved else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes are live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn set_data(raw: abi::EntityRef, key: Str, nbt: Str) -> bool {
    // SAFETY: the entity is live for the callback; the caller borrows key and NBT for it.
    unsafe { entity(raw) }.is_some_and(|base| unsafe { store_data(base.get_entity(), key, nbt) })
}

#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn compare_data_archive(
    raw: abi::EntityRef,
    key: Str,
    expected: Str,
    replacement: Str,
    archive_key: u64,
    archive_expected: Str,
    archive_replacement: Str,
) -> bool {
    // SAFETY: the entity is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| base.get_player().is_none()) else {
        return false;
    };
    let Some(key) = data_key(key) else {
        return false;
    };
    let parse = |value: Str| {
        if value.len == 0 {
            return Some(None);
        }
        if value.ptr.is_null() || value.len > abi::MAX_ENTITY_DATA_BYTES {
            return None;
        }
        // SAFETY: the bounded input is borrowed for the synchronous ABI call.
        let bytes = unsafe { value.bytes() };
        let tag = crate::content::read_nbt(bytes)?;
        Some(Some(tag))
    };
    let (Some(expected), Some(replacement)) = (parse(expected), parse(replacement)) else {
        return false;
    };
    let archive_bytes = |value: Str| {
        if value.len == 0 {
            return Some(Vec::new());
        }
        if value.ptr.is_null() || value.len > abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        // SAFETY: the bounded input is borrowed for the synchronous ABI call.
        Some(unsafe { value.bytes() }.to_vec())
    };
    let (Some(owner), Some(before), Some(after)) = (
        crate::saved_data::output_archive_key(archive_key),
        archive_bytes(archive_expected),
        archive_bytes(archive_replacement),
    ) else {
        return false;
    };
    journal_data(
        base.get_entity(),
        key,
        expected.as_ref(),
        replacement,
        owner,
        before,
        after,
    )
    .is_some()
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn journal_data(
    actor: &Entity,
    key: &str,
    expected: Option<&pumpkin_nbt::compound::NbtCompound>,
    replacement: Option<pumpkin_nbt::compound::NbtCompound>,
    owner: String,
    before: Vec<u8>,
    after: Vec<u8>,
) -> Option<()> {
    use crate::{
        menu_checkpoint::{
            self,
            transfer::{
                Edit, Target,
                entity::{self, LiveEntityStorage},
            },
        },
        saved_data::{self, TransferOutcome},
    };
    let world = actor.world.load_full();
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let _mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || !std::ptr::eq(world.as_ref(), actor.world.load().as_ref())
        || actor.get_vehicle().is_some()
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let mut saved = actor.custom_data().lock().ok()?;
    let saved_matches = if saved.is_empty() {
        !record.child_tags.contains_key("data")
    } else {
        record.get_compound("data") == Some(&*saved)
    };
    if saved.get_compound(key) != expected
        || (expected.is_none() && saved.child_tags.contains_key(key))
        || !saved_matches
        || record
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    let mut next = saved.clone();
    match replacement {
        Some(replacement) => next.put_compound(key, replacement),
        None => {
            next.child_tags.remove(key);
        }
    }
    if next == *saved || before == after {
        return None;
    }
    let mut record_after = record.clone();
    if next.is_empty() {
        record_after.child_tags.remove("data");
    } else {
        record_after.put_compound("data", next.clone());
    }
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let edit = Edit {
        target: Target::Entity(id),
        before: Some(entity::encode(&dimension, id, &record)?),
        after: Some(entity::encode(&dimension, id, &record_after)?),
    };
    let mut storage = LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    match commit_journal_data(
        &saved_data::world_save_path(&world),
        Edit {
            target: Target::Archive(owner),
            before: Some(before),
            after: Some(after),
        },
        edit,
        &mut storage,
    ) {
        TransferOutcome::Rejected(_) => return None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("entity custom data transfer requires recovery")
        }
        TransferOutcome::Applied => {}
    }
    *saved = next;
    Some(())
}

/// Stores Java named-root NBT under a mod data key, or removes the key for empty NBT.
///
/// # Safety
/// `key` and `nbt` must be live for the call.
pub unsafe fn store_data(entity: &Entity, key: Str, nbt: Str) -> bool {
    let Some(key) = data_key(key) else {
        return false;
    };
    let saved = if nbt.len == 0 {
        None
    } else {
        if nbt.len > abi::MAX_ENTITY_DATA_BYTES {
            return false;
        }
        // SAFETY: the caller borrows the bytes for this call.
        let bytes = unsafe { nbt.bytes() };
        let mut reader = Cursor::new(bytes);
        let Ok(nbt) = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)) else {
            return false;
        };
        if reader.position() != bytes.len() as u64 {
            return false;
        }
        Some(nbt.root_tag)
    };
    let _mutation = entity.checkpoint_mutation();
    let mut data = entity
        .custom_data()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    match saved {
        Some(saved) => {
            data.put_compound(key, saved);
        }
        None => {
            data.child_tags.remove(key);
        }
    }
    true
}
