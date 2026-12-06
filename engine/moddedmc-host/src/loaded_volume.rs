use moddedmc_api::abi::{self, CollisionBox, Str, WorldRef};
use pumpkin_data::{Block, BlockStateId};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};
use pumpkin_world::world::BlockFlags;

pub static LOADED_VOLUME: abi::LoadedVolumeV1 = abi::LoadedVolumeV1 {
    size: size_of::<abi::LoadedVolumeV1>(),
    inspect,
};

pub static ROTATED_VOLUME: abi::LoadedVolumeV2 = abi::LoadedVolumeV2 {
    size: size_of::<abi::LoadedVolumeV2>(),
    inspect,
    inspect_rotated,
};

pub static MOVEMENT_SHAPES: abi::LoadedVolumeV3 = abi::LoadedVolumeV3 {
    size: size_of::<abi::LoadedVolumeV3>(),
    inspect,
    inspect_rotated,
    block_collisions,
};

pub static CONTACTS: abi::VolumeContactsV1 = abi::VolumeContactsV1 {
    size: size_of::<abi::VolumeContactsV1>(),
    blocks: contact_blocks,
    entities: contact_entities,
};

pub static CELL_REPLACE: abi::LoadedCellReplaceV1 = abi::LoadedCellReplaceV1 {
    size: size_of::<abi::LoadedCellReplaceV1>(),
    replace: replace_cell,
};

unsafe extern "C" fn replace_cell(raw: WorldRef, cell: abi::VolumeCell, next: u32) -> bool {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }).and_then(crate::content::shared)
    else {
        return false;
    };
    replace_loaded_state(&world, cell, next)
}

fn replace_loaded_state(
    world: &std::sync::Arc<pumpkin_core::world::World>,
    cell: abi::VolumeCell,
    next: u32,
) -> bool {
    let (Some(expected), Some(next)) = (
        BlockStateId::from_runtime_id(cell.state),
        BlockStateId::from_runtime_id(next),
    ) else {
        return false;
    };
    if expected == next {
        return false;
    }
    world
        .set_block_state_if(
            &BlockPos::new(cell.pos.x, cell.pos.y, cell.pos.z),
            next,
            BlockFlags::NOTIFY_ALL | BlockFlags::SKIP_DROPS,
            |current| current == expected,
        )
        .is_some()
}

const fn bounding_box(bounds: CollisionBox) -> BoundingBox {
    let [x0, y0, z0] = bounds.min;
    let [x1, y1, z1] = bounds.max;
    BoundingBox {
        min: Vector3::new(x0, y0, z0),
        max: Vector3::new(x1, y1, z1),
    }
}

unsafe extern "C" fn block_collisions(
    raw: WorldRef,
    entity: abi::EntityRef,
    bounds: CollisionBox,
    ignored: *const Str,
    ignored_count: usize,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the world and entity are borrowed for the call.
    let (Some(world), Some(entity)) = (unsafe { crate::content::world(raw) }, unsafe {
        crate::content::entity(entity)
    }) else {
        return usize::MAX;
    };
    if ignored_count > 64 || (ignored_count != 0 && ignored.is_null()) {
        return usize::MAX;
    }
    let ignored = if ignored_count == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies ignored_count borrowed IDs.
        unsafe { std::slice::from_raw_parts(ignored, ignored_count) }
    };
    let Some(ids) = ignored
        .iter()
        .map(|id| {
            // SAFETY: each string is borrowed for this call.
            Block::from_registry_key(unsafe { id.str() }).map(|block| block.id)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return usize::MAX;
    };
    let Some(shapes) = world.loaded_block_collisions(bounding_box(bounds), entity, |block| {
        ids.contains(&block.id)
    }) else {
        return usize::MAX;
    };
    if !out.is_null() {
        for (index, shape) in shapes.iter().take(capacity).enumerate() {
            // SAFETY: index is within the caller's output capacity.
            unsafe {
                out.add(index).write(CollisionBox {
                    min: [shape.min.x, shape.min.y, shape.min.z],
                    max: [shape.max.x, shape.max.y, shape.max.z],
                })
            };
        }
    }
    shapes.len()
}

unsafe extern "C" fn contact_blocks(
    raw: WorldRef,
    volume: abi::RotatedBox,
    blocks: *const Str,
    block_count: usize,
    out: *mut abi::VolumeCell,
    capacity: usize,
) -> usize {
    // SAFETY: world and filter are borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return usize::MAX;
    };
    if block_count > 64 || (block_count != 0 && blocks.is_null()) {
        return usize::MAX;
    }
    let blocks = if block_count == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies block_count borrowed IDs.
        unsafe { std::slice::from_raw_parts(blocks, block_count) }
    };
    let mut ids = Vec::with_capacity(blocks.len());
    for id in blocks {
        // SAFETY: the strings are borrowed for the call.
        let Some(block) = Block::from_registry_key(unsafe { id.str() }) else {
            return usize::MAX;
        };
        ids.push(block.id);
    }
    let Some(cells) =
        world.loaded_rotated_cells(bounding_box(volume.bounds), volume.yaw_degrees, |id| {
            ids.contains(&id.to_block().id)
        })
    else {
        return usize::MAX;
    };
    if !out.is_null() {
        for (index, (pos, state)) in cells.iter().take(capacity).enumerate() {
            let cell = abi::VolumeCell {
                pos: abi::Pos {
                    x: pos.0.x,
                    y: pos.0.y,
                    z: pos.0.z,
                },
                state: state.as_u32(),
            };
            // SAFETY: index is within the caller's output capacity.
            unsafe { out.add(index).write(cell) };
        }
    }
    cells.len()
}

unsafe extern "C" fn contact_entities(
    raw: WorldRef,
    volume: abi::RotatedBox,
    except: i32,
    out: *mut i32,
    capacity: usize,
) -> usize {
    // SAFETY: world and output are borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return usize::MAX;
    };
    let Some(ids) =
        world.loaded_rotated_entities(bounding_box(volume.bounds), volume.yaw_degrees, except)
    else {
        return usize::MAX;
    };
    if !out.is_null() {
        // SAFETY: at most capacity IDs are copied to the caller's output.
        unsafe { std::ptr::copy_nonoverlapping(ids.as_ptr(), out, ids.len().min(capacity)) };
    }
    ids.len()
}

unsafe extern "C" fn inspect(
    raw: WorldRef,
    bounds: CollisionBox,
    ignored_blocks: *const Str,
    ignored_count: usize,
    out: *mut abi::LoadedVolumeResult,
) -> bool {
    // SAFETY: forward the same borrowed arguments to the rotated query.
    unsafe { inspect_rotated(raw, bounds, 0.0, ignored_blocks, ignored_count, out) }
}

unsafe extern "C" fn inspect_rotated(
    raw: WorldRef,
    bounds: CollisionBox,
    yaw_degrees: f64,
    ignored_blocks: *const Str,
    ignored_count: usize,
    out: *mut abi::LoadedVolumeResult,
) -> bool {
    // SAFETY: the world and output are borrowed for the call.
    let (Some(world), Some(out)) = (unsafe { crate::content::world(raw) }, unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    if ignored_count > 64 || (ignored_count != 0 && ignored_blocks.is_null()) {
        return false;
    }
    let ignored = if ignored_count == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies ignored_count live borrowed IDs.
        unsafe { std::slice::from_raw_parts(ignored_blocks, ignored_count) }
    };
    let mut ids = Vec::with_capacity(ignored.len());
    for id in ignored {
        // SAFETY: each string is borrowed for this call.
        let Some(block) = Block::from_registry_key(unsafe { id.str() }) else {
            return false;
        };
        ids.push(block.id);
    }
    let bounds = bounding_box(bounds);
    let Some(result) =
        world.loaded_rotated_volume(bounds, yaw_degrees, |id| ids.contains(&id.to_block().id))
    else {
        return false;
    };
    *out = abi::LoadedVolumeResult {
        blocked: result.blocked,
        water_volume: result.water_volume,
        water_surface: result.water_surface.unwrap_or_default(),
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_config::world::LevelConfig;
    use pumpkin_core::{block::registry::default_registry, world::World};
    use pumpkin_data::{block_properties::WaterCauldronLikeProperties, dimension::Dimension};
    use pumpkin_util::{math::vector2::Vector2, world_seed::Seed};
    use pumpkin_world::{chunk::ChunkData, level::Level, world_info::LevelData};
    use std::sync::{Arc, Weak};

    #[tokio::test]
    async fn conditional_cauldron_replacement_requires_exact_preimage() -> std::io::Result<()> {
        let folder =
            std::env::temp_dir().join(format!("moddedmc-cell-replace-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let chunk = ChunkData::empty_sync(0, 0);
        let empty = Block::CAULDRON.default_state.id;
        let mut properties = WaterCauldronLikeProperties::default(&Block::WATER_CAULDRON);
        properties.level = 1;
        let filled = properties.to_state_id(&Block::WATER_CAULDRON);
        properties.level = 2;
        let fuller = properties.to_state_id(&Block::WATER_CAULDRON);
        chunk.set_block_absolute_y(8, 64, 8, empty);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let pos = abi::Pos { x: 8, y: 64, z: 8 };
        let native_pos = BlockPos::new(pos.x, pos.y, pos.z);
        let cell = |state: BlockStateId| abi::VolumeCell {
            pos,
            state: state.as_u32(),
        };
        assert!(!replace_loaded_state(&world, cell(filled), fuller.as_u32()));
        assert_eq!(world.get_block_state_id_if_loaded(&native_pos), Some(empty));
        assert!(replace_loaded_state(&world, cell(empty), filled.as_u32()));
        assert_eq!(
            world.get_block_state_id_if_loaded(&native_pos),
            Some(filled)
        );
        assert!(!replace_loaded_state(&world, cell(empty), fuller.as_u32()));
        assert!(!replace_loaded_state(&world, cell(fuller), empty.as_u32()));
        assert_eq!(
            world.get_block_state_id_if_loaded(&native_pos),
            Some(filled)
        );
        assert!(replace_loaded_state(&world, cell(filled), empty.as_u32()));
        assert_eq!(world.get_block_state_id_if_loaded(&native_pos), Some(empty));
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }
}
