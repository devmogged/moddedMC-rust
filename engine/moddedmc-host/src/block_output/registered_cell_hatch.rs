//! A resolving module may pay its own exact machine and one
//! plain vertical End Rod; it cannot pass an arbitrary cell list or position its output.
use crate::{
    content,
    menu_checkpoint::{self, DropPlan, transfer::block},
};
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{
    plugin::api::events::{
        block::block_break::BlockBreakEvent, entity::entity_spawn::EntitySpawnEvent,
    },
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{Block, BlockStateId};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use uuid::Uuid;

pub static TABLE: abi::VerticalCatalystHatchV1 = abi::VerticalCatalystHatchV1 {
    size: size_of::<abi::VerticalCatalystHatchV1>(),
    settle: hatch,
};

fn vertical_rod(state: BlockStateId) -> bool {
    let block = Block::from_state_id(state);
    block == &Block::END_ROD
        && block.properties(state).is_some_and(|properties| {
            properties
                .to_props()
                .iter()
                .any(|p| p.key_str() == "facing" && matches!(p.value_str(), "up" | "down"))
        })
}

fn plan(world: &World, pos: BlockPos, kind: &str, state: &[u8]) -> Option<DropPlan> {
    let shared = content::shared(world)?;
    let position = Vector3::new(
        f64::from(pos.0.x) + 0.5,
        f64::from(pos.0.y),
        f64::from(pos.0.z) + 0.5,
    );
    let actor = crate::mobs::create_with_uuid(kind, &shared, position, Uuid::new_v4())?;
    if actor.get_mob().is_none() || crate::mobs::registered_kind(actor.as_ref()) != Some(kind) {
        return None;
    }
    let payload = NbtTag::ByteArray(state.iter().map(|&b| b.cast_signed()).collect());
    actor
        .get_entity()
        .set_custom_data_preserving_host_tag("moddedmc", "state", payload);
    let mut record = NbtCompound::new();
    actor.write_nbt(&mut record);
    // This marks a journal publication; it does not set gameplay PersistenceRequired.
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    Some(DropPlan {
        dimension: menu_checkpoint::dimension_key(world)?,
        record,
    })
}

unsafe extern "C" fn hatch(
    raw: WorldRef,
    source: *const abi::OutputCellGuard,
    expected_catalyst: u32,
    kind: Str,
    initial_state: Str,
) -> bool {
    if !content::in_world_tick(raw)
        || source.is_null()
        || kind.ptr.is_null()
        || !(1..=128).contains(&kind.len)
        || initial_state.ptr.is_null()
        || !(1..=crate::MAX_STATE_BYTES).contains(&initial_state.len)
    {
        return false;
    }
    // SAFETY: the SDK lends all descriptors for this synchronous owner-tick call.
    let (Some(world), guard, kind, state) = (unsafe {
        (
            content::world(raw),
            &*source,
            kind.str(),
            initial_state.bytes(),
        )
    }) else {
        return false;
    };
    let (Some(payer), Some(support), Some(owner)) = (
        BlockStateId::from_runtime_id(guard.state),
        BlockStateId::from_runtime_id(expected_catalyst),
        crate::mobs::registration_owner(kind),
    ) else {
        return false;
    };
    if guard.incarnation == 0
        || guard.expected.len == 0
        || !content::owns_block_in_tick(raw, payer)
        || !content::in_named_owner_tick(raw, owner)
        || !vertical_rod(support)
    {
        return false;
    }
    let Some(y) = guard.position.y.checked_sub(1) else {
        return false;
    };
    let below = BlockPos::new(guard.position.x, y, guard.position.z);
    let above = BlockPos::new(guard.position.x, guard.position.y, guard.position.z);
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if !world.is_in_build_limit(below)
        || !world.is_in_build_limit(above)
        || !world.is_loaded(&below)
        || !world.is_loaded(&above)
        || !crate::lock(&world.worldborder).contains_block(below.0.x, below.0.z)
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        // The host always installs its own legacy block observer with source=None.
        // For either a real plugin observer or a legacy owned cell, refuse rather than
        // calling side-effecting break callbacks outside this journal decision.
        || server.plugin_manager.has_plugin_handlers::<BlockBreakEvent>()
        || crate::read_block_id(world, &above).is_some()
        || crate::read_block_id(world, &below).is_some()
    {
        return false;
    }
    let payment = abi::OutputCellEdit {
        position: guard.position,
        state: guard.state,
        incarnation: guard.incarnation,
        expected: guard.expected,
        replacement_state: BlockStateId::AIR.as_u32(),
        replacement: Str::EMPTY,
    };
    let (Some(payer_cell), Some(support_cell), Some(publication)) = (
        block::decode_removal(&payment),
        block::terrain_capture_cell(below, support),
        plan(world, below, kind, state),
    ) else {
        return false;
    };
    block::settle_break_output(world, &[payer_cell, support_cell], None, &[publication]).is_ok()
}
