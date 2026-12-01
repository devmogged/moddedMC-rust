use moddedmc_api::abi::{self, CollisionBox, Str, WorldRef};
use pumpkin_data::Block;
use pumpkin_util::math::{boundingbox::BoundingBox, vector3::Vector3};

pub static LOADED_VOLUME: abi::LoadedVolumeV1 = abi::LoadedVolumeV1 {
    size: size_of::<abi::LoadedVolumeV1>(),
    inspect,
};

pub static ROTATED_VOLUME: abi::LoadedVolumeV2 = abi::LoadedVolumeV2 {
    size: size_of::<abi::LoadedVolumeV2>(),
    inspect,
    inspect_rotated,
};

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
    let [x0, y0, z0] = bounds.min;
    let [x1, y1, z1] = bounds.max;
    let bounds = BoundingBox {
        min: Vector3::new(x0, y0, z0),
        max: Vector3::new(x1, y1, z1),
    };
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
