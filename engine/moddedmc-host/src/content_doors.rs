//! Shared placement, interaction and carrier states for registered two-block doors.

use std::sync::Arc;

use pumpkin_core::{
    block::{
        CanPlaceAtArgs, ExplodeArgs, GetStateForNeighborUpdateArgs, NormalUseArgs,
        OnNeighborUpdateArgs, OnPlaceArgs, OnScheduledTickArgs, PathComputationType, PlacedArgs,
        PlayerPlacedArgs, PlayerWillDestroyArgs,
        blocks::{doors::DoorBlock, redstone::block_receives_redstone_power},
        registry::BlockActionResult,
    },
    entity::EntityBase,
    world::{World, game_event::GameEventContext},
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId,
    block_properties::{
        BlockProperties, DoorHinge, DoubleBlockHalf, HorizontalFacing, OakDoorLikeProperties,
    },
    content,
    game_event::GameEvent,
    sound::{Sound, SoundCategory},
    tag::{self, Taggable},
};
use pumpkin_util::{
    math::position::BlockPos,
    random::{RandomImpl, get_seed, xoroshiro128::Xoroshiro},
};
use pumpkin_world::{tick::TickPriority, world::BlockFlags};

use crate::content::RegisteredState;

type Properties = OakDoorLikeProperties;

pub const CARRIERS: [(&Block, &Block); 3] = [
    (&Block::WAXED_COPPER_DOOR, &Block::COPPER_DOOR),
    (
        &Block::WAXED_EXPOSED_COPPER_DOOR,
        &Block::EXPOSED_COPPER_DOOR,
    ),
    (
        &Block::WAXED_WEATHERED_COPPER_DOOR,
        &Block::WEATHERED_COPPER_DOOR,
    ),
];

pub fn has_door_shape(states: &[RegisteredState]) -> bool {
    let Some(first) = states.first() else {
        return false;
    };
    let visible = first.properties.contains_key("visible");
    let windowed = first.properties.contains_key("windowed");
    let extra = usize::from(visible) + usize::from(windowed);
    let template = first.physical.id.to_block();
    let supported = if extra == 0 {
        template.has_tag(&tag::Block::MINECRAFT_WOODEN_DOORS)
    } else {
        template == &Block::IRON_DOOR
    };
    supported
        && states.len() == template.states.len() << extra
        && states.iter().all(|state| {
            state.physical.id.to_block() == template
                && state.properties.len() == 5 + extra
                && [("visible", visible), ("windowed", windowed)]
                    .into_iter()
                    .all(|(key, present)| {
                        !present
                            || state
                                .properties
                                .get(key)
                                .is_some_and(|v| matches!(v.as_str(), "true" | "false"))
                    })
                && Properties::from_state_id(state.physical.id)
                    .to_props()
                    .iter()
                    .all(|prop| {
                        state
                            .properties
                            .get(prop.key_str())
                            .is_some_and(|v| v == prop.value_str())
                    })
        })
}

pub fn allocate(
    state: &RegisteredState,
    powered_slot: bool,
    blocks: (&Block, &Block),
) -> (BlockStateId, BlockStateId) {
    let mut props = Properties::from_state_id(state.physical.id);
    props.powered = powered_slot;
    props.open |= state
        .properties
        .get("visible")
        .is_some_and(|v| v == "false");
    (props.to_state_id(blocks.0), props.to_state_id(blocks.1))
}

pub fn stock_model(block: &Block, state: BlockStateId) -> Option<(String, u16)> {
    let (_, replacement) = CARRIERS
        .into_iter()
        .find(|(carrier, _)| *carrier == block)?;
    let props = Properties::from_state_id(state);
    let half = if props.half == DoubleBlockHalf::Lower {
        "bottom"
    } else {
        "top"
    };
    let hinge = if props.hinge == DoorHinge::Left {
        "left"
    } else {
        "right"
    };
    let opening = if props.open { "_open" } else { "" };
    let model = format!(
        "minecraft:block/{}_{half}_{hinge}{opening}",
        replacement.name
    );
    let y = match props.facing {
        HorizontalFacing::North => 270,
        HorizontalFacing::East => 0,
        HorizontalFacing::South => 90,
        HorizontalFacing::West => 180,
    };
    let y = (y + if props.open {
        if props.hinge == DoorHinge::Left {
            90
        } else {
            270
        }
    } else {
        0
    }) % 360;
    Some((model, y))
}

#[derive(Clone, Copy)]
struct Extra {
    visible: Option<bool>,
    windowed: Option<bool>,
}

fn properties(block: &Block, state: BlockStateId) -> Option<(Properties, Extra)> {
    let entry = content::state(state.as_u32()).filter(|entry| entry.block == block)?;
    let raw = block.properties(state)?.to_props();
    Some((
        Properties::from_props(&raw, &Block::IRON_DOOR),
        Extra {
            visible: entry.properties.get("visible").map(|value| value == "true"),
            windowed: entry
                .properties
                .get("windowed")
                .map(|value| value == "true"),
        },
    ))
}

fn state_id(block: &Block, props: Properties, extra: Extra) -> BlockStateId {
    let raw = props.to_props();
    content::state_from_properties(
        block,
        raw.iter().map(|p| (p.key_str(), p.value_str())).chain(
            [("visible", extra.visible), ("windowed", extra.windowed)]
                .into_iter()
                .filter_map(|(key, value)| {
                    value.map(|value| (key, if value { "true" } else { "false" }))
                }),
        ),
    )
    .unwrap_or(block.default_state.id)
}

fn other_half(pos: BlockPos, half: DoubleBlockHalf) -> BlockPos {
    if half == DoubleBlockHalf::Lower {
        pos.up()
    } else {
        pos.down()
    }
}

fn pair(
    world: &World,
    pos: BlockPos,
    block: &Block,
    props: Properties,
) -> Option<(BlockPos, Properties)> {
    if !animated(block) {
        return None;
    }
    let dir = if props.hinge == DoorHinge::Left {
        props.facing.rotate_clockwise()
    } else {
        props.facing.rotate_counter_clockwise()
    };
    let pos = pos.offset(dir.to_offset());
    let (other, _) = properties(block, world.get_block_state_id(&pos))?;
    (other.hinge != props.hinge
        && other.facing == props.facing
        && other.open != props.open
        && other.half == props.half)
        .then_some((pos, other))
}

fn animated(block: &Block) -> bool {
    properties(block, block.default_state.id).is_some_and(|(_, extra)| extra.visible.is_some())
}

pub fn can_place_at(args: &CanPlaceAtArgs<'_>) -> bool {
    let above = args.position.up();
    if args.player.is_some() {
        return args
            .world
            .is_some_and(|world| world.is_in_build_limit(above))
            && args.block_accessor.get_block_state(&above).replaceable()
            && (animated(args.block)
                || args
                    .block_accessor
                    .get_block_state(&args.position.down())
                    .is_side_solid(BlockDirection::Up));
    }
    properties(args.block, args.state.id).is_some_and(|(props, _)| {
        props.half == DoubleBlockHalf::Lower
            || properties(
                args.block,
                args.block_accessor
                    .get_block_state(&args.position.down())
                    .id,
            )
            .is_some_and(|(props, _)| props.half == DoubleBlockHalf::Lower)
    })
}

pub fn on_place(args: &OnPlaceArgs<'_>) -> BlockStateId {
    let Some((_, extra)) = properties(args.block, args.block.default_state.id) else {
        return args.block.default_state.id;
    };
    let mut props = DoorBlock::placement_properties(args);
    if extra.visible.is_none() {
        props.powered = block_receives_redstone_power(args.world, args.position)
            || block_receives_redstone_power(args.world, &args.position.up());
        props.open = props.powered;
    }
    state_id(args.block, props, extra)
}

pub fn placed(args: &PlacedArgs<'_>) {
    if properties(args.block, args.state_id)
        .is_some_and(|(props, _)| props.half == DoubleBlockHalf::Lower)
    {
        args.world
            .schedule_block_tick(args.block, *args.position, 1, TickPriority::Normal);
    }
}

pub fn player_placed(args: &PlayerPlacedArgs<'_>) {
    let Some((mut props, extra)) =
        properties(args.block, args.world.get_block_state_id(args.position))
    else {
        return;
    };
    props.half = DoubleBlockHalf::Upper;
    args.world.set_block_state(
        &args.position.up(),
        state_id(args.block, props, extra),
        BlockFlags::NOTIFY_ALL | BlockFlags::SKIP_BLOCK_ADDED_CALLBACK,
    );
}

pub fn player_will_destroy(args: &PlayerWillDestroyArgs<'_>) {
    if args.player.is_creative()
        && properties(args.block, args.state.id)
            .is_some_and(|(props, _)| props.half == DoubleBlockHalf::Upper)
        && properties(
            args.block,
            args.world.get_block_state_id(&args.position.down()),
        )
        .is_some_and(|(props, _)| props.half == DoubleBlockHalf::Lower)
    {
        args.world.set_block_state(
            &args.position.down(),
            BlockStateId::AIR,
            BlockFlags::NOTIFY_ALL | BlockFlags::UPDATE_KNOWN_SHAPE | BlockFlags::SKIP_DROPS,
        );
    }
}

pub fn neighbor_shape(args: &GetStateForNeighborUpdateArgs<'_>) -> BlockStateId {
    let Some((props, extra)) = properties(args.block, args.state_id) else {
        return args.state_id;
    };
    let counterpart = if props.half == DoubleBlockHalf::Lower {
        BlockDirection::Up
    } else {
        BlockDirection::Down
    };
    if args.direction != counterpart {
        if extra.visible.is_none()
            && props.half == DoubleBlockHalf::Lower
            && args.direction == BlockDirection::Down
            && !args
                .world
                .get_block_state(&args.position.down())
                .is_side_solid(BlockDirection::Up)
        {
            return BlockStateId::AIR;
        }
        return args.state_id;
    }
    let Some((mut other, extra)) = properties(args.block, args.neighbor_state_id)
        .filter(|(other, _)| props.half != other.half)
    else {
        return BlockStateId::AIR;
    };
    other.half = props.half;
    state_id(args.block, other, extra)
}

pub fn normal_use(args: &NormalUseArgs<'_>) -> BlockActionResult {
    let Some((mut props, extra)) =
        properties(args.block, args.world.get_block_state_id(args.position))
    else {
        return BlockActionResult::Pass;
    };
    let player = Some(args.player.as_ref() as &dyn EntityBase);
    let pos = *args.position;
    props.open = !props.open;
    write(args.world, pos, args.block, props);
    emit_event(args.world, pos, props.open, player);
    if extra.visible.is_none() {
        play_sound(args.world, pos, props.open, 1.0, random_pitch());
        return BlockActionResult::SuccessServer;
    }
    let last = if let Some((other_pos, mut other)) = pair(args.world, pos, args.block, props) {
        other.open = props.open;
        write(args.world, other_pos, args.block, other);
        emit_event(args.world, other_pos, props.open, player);
        other_pos
    } else {
        pos
    };
    if props.open {
        play_sound(args.world, last, true, 1.0, random_pitch());
        emit_event(args.world, last, true, player);
    }
    BlockActionResult::SuccessServer
}

pub fn set_open(world: &Arc<World>, pos: BlockPos, block: &Block, open: bool) {
    let Some((mut props, _)) =
        properties(block, world.get_block_state_id(&pos)).filter(|(props, _)| props.open != open)
    else {
        return;
    };
    props.open = open;
    write(world, pos, block, props);
    if let Some((other_pos, mut other)) = pair(world, pos, block, props) {
        other.open = open;
        write(world, other_pos, block, other);
        play_sound(world, other_pos, open, 1.0, random_pitch());
        emit_event(world, other_pos, open, None);
    }
    play_sound(world, pos, open, 1.0, random_pitch());
    emit_event(world, pos, open, None);
}

pub fn explode(args: &ExplodeArgs<'_>) {
    let pos = *args.position;
    if let Some((props, _)) = properties(args.block, args.world.get_block_state_id(&pos))
        && props.half == DoubleBlockHalf::Lower
        && !props.powered
    {
        set_open(args.world, pos, args.block, !props.open);
    }
}

pub fn neighbor_update(args: &OnNeighborUpdateArgs<'_>) {
    if args.source_block != args.block {
        let pos = *args.position;
        if let Some((props, _)) = properties(args.block, args.world.get_block_state_id(&pos)) {
            let lower = if props.half == DoubleBlockHalf::Lower {
                pos
            } else {
                pos.down()
            };
            if !args.world.is_block_tick_scheduled(&lower, args.block) {
                update_power(args.world, pos, args.block, props);
            }
        }
    }
}

pub fn scheduled_tick(args: &OnScheduledTickArgs<'_>) {
    if let Some((props, _)) = properties(args.block, args.world.get_block_state_id(args.position)) {
        update_power(args.world, *args.position, args.block, props);
    }
}

fn update_power(world: &Arc<World>, pos: BlockPos, block: &Block, mut props: Properties) {
    let has_signal = |pos, half| {
        block_receives_redstone_power(world, &pos)
            || block_receives_redstone_power(world, &other_half(pos, half))
    };
    let powered = has_signal(pos, props.half)
        || pair(
            world,
            pos,
            block,
            Properties {
                open: !props.open,
                ..props
            },
        )
        .is_some_and(|(other, props)| has_signal(other, props.half));
    if powered == props.powered {
        return;
    }
    props.powered = powered;
    if powered != props.open {
        props.open = powered;
        play_sound(world, pos, powered, 1.0, random_pitch());
        emit_event(world, pos, powered, None);
        if let Some((other_pos, mut other)) = pair(world, pos, block, props) {
            other.powered = powered;
            other.open = powered;
            write(world, other_pos, block, other);
        }
    }
    write(world, pos, block, props);
}

pub fn is_pathfindable(state: BlockStateId, computation: PathComputationType) -> bool {
    !matches!(computation, PathComputationType::Water)
        && properties(state.to_block(), state).is_some_and(|(props, _)| props.open)
}

fn write(world: &Arc<World>, pos: BlockPos, block: &Block, props: Properties) {
    let before = world.get_block_state_id(&pos);
    let Some((_, mut extra)) = properties(block, before) else {
        return;
    };
    extra.visible = extra.visible.map(|visible| !props.open && visible);
    let flags = if extra.visible.is_none() && extra.windowed.is_none() {
        // The vanilla counterpart update copies facing, hinge, open and powered.
        BlockFlags::NOTIFY_ALL
    } else {
        BlockFlags::NOTIFY_LISTENERS
    };
    world.set_block_state_if(&pos, state_id(block, props, extra), flags, |current| {
        current == before
    });
}

const FULL_PROGRESS: u8 = 20;
const PROGRESS_PER_TICK: u8 = 3;

pub struct Motion {
    progress: u8,
    pub(crate) open: bool,
}

impl Motion {
    /// Advances the release's 0.15 linear chaser in integer twentieths.
    pub(crate) fn tick(&mut self) -> bool {
        if self.open {
            self.progress = self
                .progress
                .saturating_add(PROGRESS_PER_TICK)
                .min(FULL_PROGRESS);
            self.progress == FULL_PROGRESS
        } else {
            self.progress = self.progress.saturating_sub(PROGRESS_PER_TICK);
            self.progress == 0
        }
    }
}

pub fn track_motion(
    motions: &mut std::collections::HashMap<BlockPos, Motion>,
    pos: BlockPos,
    old: BlockStateId,
    state: BlockStateId,
    block: &Block,
) {
    let Some((
        now,
        Extra {
            visible: Some(visible),
            ..
        },
    )) = properties(block, state)
    else {
        motions.remove(&pos);
        return;
    };
    if now.half == DoubleBlockHalf::Upper {
        return;
    }
    if !now.open && visible {
        motions.remove(&pos);
        return;
    }
    let previous = properties(block, old).map(|(previous, _)| previous.open);
    if previous.is_none() && now.open {
        return;
    }
    if previous == Some(now.open) {
        return;
    }
    let motion = motions.entry(pos).or_insert(Motion {
        progress: if previous == Some(true) {
            FULL_PROGRESS
        } else {
            0
        },
        open: now.open,
    });
    motion.open = now.open;
}

pub fn finish_close(world: &Arc<World>, pos: BlockPos, state: BlockStateId) {
    let block = state.to_block();
    let Some((props, mut extra)) = properties(block, state)
        .filter(|(props, extra)| !props.open && extra.visible == Some(false))
    else {
        return;
    };
    extra.visible = Some(true);
    if world
        .set_block_state_if(
            &pos,
            state_id(block, props, extra),
            BlockFlags::NOTIFY_ALL,
            |current| current == state,
        )
        .is_some()
    {
        play_sound(world, pos, false, 0.5, 1.0);
    }
}

fn emit_event(world: &World, pos: BlockPos, open: bool, source_entity: Option<&dyn EntityBase>) {
    let event = if open {
        GameEvent::BlockOpen
    } else {
        GameEvent::BlockClose
    };
    world.emit_game_event_with_context(
        event.name(),
        pos.to_centered_f64(),
        &GameEventContext { source_entity },
    );
}

fn random_pitch() -> f32 {
    Xoroshiro::from_seed(get_seed()).next_f32() * 0.1 + 0.9
}

fn play_sound(world: &World, pos: BlockPos, open: bool, volume: f32, pitch: f32) {
    let state = world.get_block_state_id(&pos);
    let template = content::state(state.as_u32()).map(|state| state.physical_state.to_block());
    let (opening, closing) = match template {
        Some(block) if block == &Block::CHERRY_DOOR => (
            Sound::BlockCherryWoodDoorOpen,
            Sound::BlockCherryWoodDoorClose,
        ),
        Some(block) if block == &Block::BAMBOO_DOOR => (
            Sound::BlockBambooWoodDoorOpen,
            Sound::BlockBambooWoodDoorClose,
        ),
        Some(block) if block == &Block::CRIMSON_DOOR || block == &Block::WARPED_DOOR => (
            Sound::BlockNetherWoodDoorOpen,
            Sound::BlockNetherWoodDoorClose,
        ),
        Some(block) if block.has_tag(&tag::Block::MINECRAFT_WOODEN_DOORS) => {
            (Sound::BlockWoodenDoorOpen, Sound::BlockWoodenDoorClose)
        }
        _ => (Sound::BlockIronDoorOpen, Sound::BlockIronDoorClose),
    };
    let sound = if open { opening } else { closing };
    world.play_sound_fine(
        sound,
        SoundCategory::Blocks,
        &pos.to_centered_f64(),
        volume,
        pitch,
    );
}

#[cfg(test)]
mod tests {
    use super::Motion;

    #[test]
    fn reversing_an_opening_door_uses_the_progress_it_reached() {
        let mut motion = Motion {
            progress: 0,
            open: true,
        };
        for _ in 0..3 {
            assert!(!motion.tick());
        }
        motion.open = false;
        assert!(!motion.tick());
        assert!(!motion.tick());
        assert!(motion.tick());
    }

    #[test]
    fn a_fully_open_door_takes_seven_ticks_to_close() {
        let mut motion = Motion {
            progress: 20,
            open: false,
        };
        for _ in 0..6 {
            assert!(!motion.tick());
        }
        assert!(motion.tick());
    }
}
