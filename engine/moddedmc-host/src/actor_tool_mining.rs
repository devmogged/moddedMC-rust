//! Explicit actor-owned tool inspection and settlement in the ordinary native block pipeline.
use std::{mem::size_of, ptr};

use moddedmc_api::abi::{
    ActorToolMiningV1, ActorToolMiningView, EntityRef, Pos, Sink, Str, WorldRef,
};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::data_component_impl::ToolImpl;
use pumpkin_nbt::Nbt;
use pumpkin_util::GameMode;

use crate::{content, stacks};

pub static TABLE: ActorToolMiningV1 = ActorToolMiningV1 {
    size: size_of::<ActorToolMiningV1>(),
    inspect,
    mine,
};

unsafe extern "C" fn inspect(
    raw: WorldRef,
    owner: EntityRef,
    mover: EntityRef,
    position: Pos,
    tool: Str,
    view: *mut ActorToolMiningView,
) -> bool {
    // SAFETY: all handles are synchronously borrowed from this world's callback.
    let (Some(world), Some(owner), Some(mover), Some(tool), false) = (unsafe {
        (
            content::world(raw),
            content::entity(owner).and_then(EntityBase::get_player),
            content::entity(mover).map(EntityBase::get_entity),
            stacks::read_exact_stack(tool),
            view.is_null(),
        )
    }) else {
        return false;
    };
    if tool.item_count != 1
        || !ptr::eq(owner.world().as_ref(), world)
        || !ptr::eq(mover.world.load_full().as_ref(), world)
    {
        return false;
    }
    let Some(expected) = world.get_block_state_id_if_loaded(&content::block_pos(position)) else {
        return false;
    };
    let (block, state) = pumpkin_data::BlockState::from_id_with_block(expected);
    if state.is_air() || block.hardness < 0.0 {
        return false;
    }
    let sound = state.get_sound_type();
    let inspected = ActorToolMiningView {
        state: expected.as_u32(),
        hardness: block.hardness,
        sound_volume: sound.volume,
        sound_pitch: sound.pitch,
        speed: owner.actor_tool_mining_speed(mover, &tool, block),
    };
    // SAFETY: the caller supplied nonnull space for this initialized view.
    unsafe { view.write(inspected) };
    true
}

unsafe extern "C" fn mine(
    raw: WorldRef,
    owner: EntityRef,
    position: Pos,
    expected: u32,
    raw_tool: Str,
    postimage: Sink,
) -> bool {
    // SAFETY: the handles are only borrowed for this completed attempt.
    let (Some(world), Some(owner), Some(mut tool)) = (unsafe {
        (
            content::world(raw),
            content::entity(owner).and_then(EntityBase::get_player),
            stacks::read_exact_stack(raw_tool),
        )
    }) else {
        return false;
    };
    let live = owner.world();
    if tool.item_count != 1 || !ptr::eq(live.as_ref(), world) {
        return false;
    }
    let Some(player) = live.get_player_by_uuid(owner.gameprofile.id) else {
        return false;
    };
    if !ptr::eq(player.as_ref(), owner) {
        return false;
    }
    let Some(expected) = pumpkin_data::BlockStateId::from_runtime_id(expected) else {
        return false;
    };
    if live
        .mine_player_block_with_tool(&content::block_pos(position), &player, expected, &tool)
        .is_none()
    {
        return false;
    }
    if expected.to_block().hardness > 0.0 && owner.gamemode.load() != GameMode::Creative {
        let wear = tool
            .get_data_component::<ToolImpl>()
            .and_then(|tool| i32::try_from(tool.damage_per_block).ok())
            .unwrap_or(0);
        if wear > 0 {
            let _ = tool.damage_item(wear);
        }
    }
    if let Some(nbt) = tool.to_nbt().filter(|_| !tool.is_empty()) {
        let bytes = Nbt::from(nbt).write_canonical();
        // SAFETY: a successful empty output means that this very tool broke.
        unsafe { (postimage.put)(postimage.ctx, 0, Str::new(&bytes)) };
    }
    true
}
