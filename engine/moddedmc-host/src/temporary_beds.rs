//! Permit the normal sleep transition on validated, temporary content beds.
use std::sync::Arc;

use moddedmc_api::abi::{PlayerRef, Pos, SleepingPlace, TemporaryBedsV1, WorldRef};
use pumpkin_core::{
    block::blocks::bed::BedBlock,
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_data::{Block, BlockDirection, entity::EntityPose};
use pumpkin_util::{
    GameMode,
    math::{boundingbox::BoundingBox, position::BlockPos},
};

use crate::{
    content::{self, block_pos},
    native,
};

pub static API: TemporaryBedsV1 = TemporaryBedsV1 {
    size: size_of::<TemporaryBedsV1>(),
    safe,
    start,
    occupied,
    wake,
};

fn facing(bed: SleepingPlace) -> Option<BlockDirection> {
    let head = bed.head;
    let foot = bed.foot;
    if head.y != foot.y
        || [head.x, head.y, head.z, foot.x, foot.z]
            .into_iter()
            .any(|v| v.unsigned_abs() > 30_000_000)
    {
        return None;
    }
    match (head.x - foot.x, head.z - foot.z) {
        (0, -1) => Some(BlockDirection::North),
        (0, 1) => Some(BlockDirection::South),
        (-1, 0) => Some(BlockDirection::West),
        (1, 0) => Some(BlockDirection::East),
        _ => None,
    }
}

fn supported(world: &World, pos: BlockPos, state: u32) -> Option<&'static Block> {
    let actual = world.get_block_state_id_if_loaded(&pos)?;
    if actual.as_u32() != state
        || !world
            .get_block_state_if_loaded(&pos.down())?
            .is_side_solid(BlockDirection::Up)
    {
        return None;
    }
    Some(Block::from_state_id(actual))
}

fn safe_for(player: &Player, bed: SleepingPlace) -> bool {
    let Some(direction) = facing(bed) else {
        return false;
    };
    let world = player.world();
    let head = block_pos(bed.head);
    let Some(block) = supported(&world, head, bed.head_state) else {
        return false;
    };
    if content::block_owner(block).is_none()
        || supported(&world, block_pos(bed.foot), bed.foot_state) != Some(block)
    {
        return false;
    }
    let entity = player.get_entity();
    let dimensions = entity.get_dimensions(EntityPose::Sleeping);
    let base = head.to_f64();
    [0.6875, 0.25].into_iter().all(|height| {
        world.is_space_empty(BoundingBox::new_from_pos(
            base.x,
            base.y + height,
            base.z,
            &dimensions,
        ))
    }) && BedBlock::find_stand_up_position(
        entity.entity_type,
        &world,
        &head,
        direction,
        entity.yaw.load(),
    )
    .is_some()
}

fn sleeper(world: &World, head: BlockPos) -> Option<Arc<Player>> {
    world
        .players
        .load()
        .iter()
        .find(|p| p.sleeping_bed_pos.load() == Some(head))
        .cloned()
}

unsafe extern "C" fn safe(raw: PlayerRef, bed: SleepingPlace) -> bool {
    // SAFETY: the player is borrowed for this call.
    unsafe { native::player(raw) }.is_some_and(|player| safe_for(player, bed))
}

unsafe extern "C" fn start(raw: PlayerRef, bed: SleepingPlace) -> bool {
    // SAFETY: the player is borrowed for this call.
    let Some(player) = (unsafe { native::player(raw) }) else {
        return false;
    };
    let world = player.world();
    let Some(live) = world.get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    let head = block_pos(bed.head);
    let available = || {
        std::ptr::eq(player, live.as_ref())
            && Arc::ptr_eq(&world, &player.world())
            && !player.living_entity.is_dead_or_dying()
            && player.gamemode.load() != GameMode::Spectator
            && !player.is_sleeping()
            && !player.get_entity().has_vehicle()
            && sleeper(&world, head).is_none()
            && safe_for(player, bed)
    };
    available() && BedBlock::sleep_without_spawn(&live, head, block_pos(bed.foot), available)
}

unsafe extern "C" fn occupied(raw: WorldRef, head: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    unsafe { content::world(raw) }.is_some_and(|world| sleeper(world, block_pos(head)).is_some())
}

unsafe extern "C" fn wake(raw: WorldRef, head: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(player) =
        (unsafe { content::world(raw) }).and_then(|world| sleeper(world, block_pos(head)))
    else {
        return false;
    };
    player.stop_sleep_in_bed(true, true);
    true
}
