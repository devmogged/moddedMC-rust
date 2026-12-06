use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::vector2::Vector2;
use pumpkin_world::chunk::{
    ChunkData, ChunkEntityData,
    format::{
        anvil::{AnvilRegion, CHUNK_COUNT, REGION_SIZE, SingleChunkDataSerializer},
        linear::LinearV2File,
        pump::PumpFile,
    },
    io::{
        RegionFile,
        converter::{RegionFormat, parse_region_file_name},
    },
};
use std::{collections::HashSet, ffi::c_void, path::Path};

pub static TABLE: abi::ItemCustodyAuditV1 = abi::ItemCustodyAuditV1 {
    size: std::mem::size_of::<abi::ItemCustodyAuditV1>(),
    clear,
};

unsafe extern "C" fn clear(
    raw: WorldRef,
    ctx: *mut c_void,
    conflicts: abi::ItemCustodyConflictFn,
) -> bool {
    // SAFETY: the caller lends the world and predicate context until return.
    let Some(server) =
        (unsafe { crate::content::world(raw) }).and_then(|world| world.server.upgrade())
    else {
        return false;
    };
    let matches = |stack: &NbtCompound| {
        let bytes = Nbt::from(stack.clone()).write_canonical();
        // SAFETY: both the stack bytes and predicate context are borrowed for this call.
        unsafe { conflicts(ctx, Str::new(&bytes)) }
    };
    check_save(&server, &matches).unwrap_or(false)
}

fn check_save(
    server: &pumpkin_core::server::Server,
    matches: &impl Fn(&NbtCompound) -> bool,
) -> Option<bool> {
    let mut live = HashSet::new();
    let worlds = server.worlds.load();
    let gates: Vec<_> = worlds
        .iter()
        .map(|world| world.try_entity_checkpoint())
        .collect::<Option<_>>()?;
    for (world, gate) in worlds.iter().zip(&gates) {
        let mut record = NbtCompound::new();
        for player in world.players.load().iter() {
            live.insert(player.gameprofile.id);
            let inventory = player.ender_chest_inventory().items.read().ok()?;
            for stack in inventory.iter().filter(|stack| !stack.is_empty()) {
                let stack = stack.to_nbt()?;
                if matches(&stack) || contains_stack(&stack, matches) {
                    return Some(false);
                }
            }
        }
        for entity in world.entities.load().iter() {
            if entity.get_player().is_none() {
                record.child_tags.clear();
                entity.write_nbt(&mut record);
                if contains_stack(&record, matches) {
                    return Some(false);
                }
            }
        }
        let blocks: Vec<_> = world
            .block_entities
            .iter()
            .flat_map(|entry| entry.value().values().cloned().collect::<Vec<_>>())
            .collect();
        for block in blocks {
            record.child_tags.clear();
            block.write_internal(&mut record);
            if contains_stack(&record, matches) {
                return Some(false);
            }
        }
        for chunk in world.level.loaded_chunks.iter() {
            let block_entities = chunk.pending_block_entities.lock().ok()?;
            if block_entities
                .values()
                .any(|record| contains_stack(record, matches))
            {
                return Some(false);
            }
        }
        crate::menu_checkpoint::transfer::block::wait(
            server,
            world.level.drain_entity_checkpoint_writes(gate),
        )
        .ok()?;
        let folders = &world.level.level_folder;
        if !scan_folder::<ChunkEntityData>(&folders.entities_folder, |chunk| {
            chunk
                .data
                .lock()
                .ok()
                .map(|records| !records.iter().any(|record| contains_stack(record, matches)))
        })? || !scan_folder::<ChunkData>(&folders.region_folder, |chunk| {
            chunk.pending_block_entities.lock().ok().map(|records| {
                !records
                    .values()
                    .any(|record| contains_stack(record, matches))
            })
        })? {
            return Some(false);
        }
    }
    let storage = &server.player_data_storage;
    for id in storage.persisted_player_ids().ok()? {
        if !live.contains(&id) {
            let record = storage.load_persisted_data(&id).ok()??;
            if record
                .get_list("EnderItems")
                .is_some_and(|items| contains_tags(items.iter(), matches))
            {
                return Some(false);
            }
        }
    }
    Some(true)
}

fn contains_stack(record: &NbtCompound, matches: &impl Fn(&NbtCompound) -> bool) -> bool {
    contains_tags(record.child_tags.values(), matches)
}

fn contains_tags<'a>(
    tags: impl Iterator<Item = &'a NbtTag>,
    matches: &impl Fn(&NbtCompound) -> bool,
) -> bool {
    let mut pending: Vec<_> = tags.collect();
    while let Some(tag) = pending.pop() {
        match tag {
            NbtTag::Compound(compound) => {
                if compound.get_string("id").is_some()
                    && compound.get_int("count").is_some()
                    && matches(compound)
                {
                    return true;
                }
                pending.extend(compound.child_tags.values());
            }
            NbtTag::List(tags) => pending.extend(tags),
            _ => {}
        }
    }
    false
}

fn scan_folder<D: SingleChunkDataSerializer>(
    folder: &Path,
    clear: impl Fn(D) -> Option<bool>,
) -> Option<bool> {
    for entry in std::fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some((region, format)) = name.to_str().and_then(parse_region_file_name) else {
            continue;
        };
        let path = entry.path();
        let empty = match format {
            RegionFormat::Anvil => scan_region::<AnvilRegion, D>(&path, region, &clear),
            RegionFormat::Linear => scan_region::<LinearV2File, D>(&path, region, &clear),
            RegionFormat::Pump => scan_region::<PumpFile, D>(&path, region, &clear),
        }?;
        if !empty {
            return Some(false);
        }
    }
    Some(true)
}

fn scan_region<R: RegionFile, D: SingleChunkDataSerializer>(
    path: &Path,
    region: Vector2<i32>,
    clear: &impl Fn(D) -> Option<bool>,
) -> Option<bool> {
    let file = R::open(path, region).ok()?;
    let position = |region: i32, local: usize| {
        region
            .checked_mul(REGION_SIZE as i32)?
            .checked_add(local as i32)
    };
    for index in 0..CHUNK_COUNT {
        if let Some(raw) = file.read_chunk_exact(index).ok()? {
            let pos = Vector2::new(
                position(region.x, index % REGION_SIZE)?,
                position(region.y, index / REGION_SIZE)?,
            );
            let bytes = R::decode_chunk(raw).ok()?;
            if !clear(D::from_bytes(&bytes, pos).ok()?)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

#[test]
fn finds_stack_components_inside_nested_storage() {
    let mut stack = NbtCompound::new();
    stack.put_string("id", "minecraft:diamond".into());
    stack.put_int("count", 2);
    let mut carrier = NbtCompound::new();
    carrier.put_list("Items", vec![NbtTag::List(vec![NbtTag::Compound(stack)])]);
    let mut record = NbtCompound::new();
    record.put_compound("Item", carrier);
    assert!(contains_stack(&record, &|stack| stack.get_int("count") == Some(2)));
    assert!(!contains_stack(&record, &|stack| stack.get_int("count") == Some(1)));
}
