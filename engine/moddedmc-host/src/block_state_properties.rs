//! Registry-only state properties for callers without a live world.
use moddedmc_api::abi::{
    BlockStateProperties, BlockStatePropertiesV1, BlockStatePropertiesV2, Str,
};
use pumpkin_data::{BlockDirection, BlockStateId, content};

pub static TABLE: BlockStatePropertiesV1 = BlockStatePropertiesV1 {
    size: size_of::<BlockStatePropertiesV1>(),
    read,
};

pub static TABLE_V2: BlockStatePropertiesV2 = BlockStatePropertiesV2 {
    base: BlockStatePropertiesV1 {
        size: size_of::<BlockStatePropertiesV2>(),
        read,
    },
    redstone_conductor,
};

unsafe extern "C" fn redstone_conductor(state: u32) -> i32 {
    BlockStateId::from_runtime_id(state).map_or(-1, |id| i32::from(id.to_state().is_solid_block()))
}

unsafe extern "C" fn read(state: u32, out: *mut BlockStateProperties) -> bool {
    let Some(id) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let block = id.to_state();
    let mut sturdy_faces = 0;
    for face in BlockDirection::all() {
        if block.is_side_solid(face) {
            sturdy_faces |= 1 << face as u8;
        }
    }
    let properties = BlockStateProperties {
        instrument: Str::from(id.to_block().instrument.to_value()),
        map_color: content::state_map_color(id).unwrap_or_else(|| id.to_block().map_color),
        sturdy_faces,
        replaceable: block.is_air() || block.replaceable(),
        liquid: block.is_liquid(),
    };
    // SAFETY: the caller supplies space for one value. The key has static storage.
    unsafe { out.write(properties) };
    true
}
