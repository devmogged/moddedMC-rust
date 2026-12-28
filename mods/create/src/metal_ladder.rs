//! Create's metal ladders and vertical placement assistance.
use std::{cell::Cell, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_physics::{self, BlockPhysics},
    content::{Block, BlockMaterial, BlockUpdate, Content, State, UPDATE_ALL},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult, dispatch_block_use},
    services::{self, create_ladders},
};

use crate::{
    CONTENT, EFFECTS, STATES, StateIds, TAGS, belt_tunnel::read, processing_recipes::item_id,
    server_settings,
};

const BLOCKS: [(&str, &str, &str); 3] = [
    ("create:andesite_ladder", "Andesite Ladder", "stone"),
    ("create:brass_ladder", "Brass Ladder", "terracotta_yellow"),
    ("create:copper_ladder", "Copper Ladder", "color_orange"),
];
const LADDER_HARDNESS: f32 = 0.4;

static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
thread_local! {
    static PLACEMENT: Cell<Option<(Pos, u32)>> = const { Cell::new(None) };
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = PHYSICS.set(block_physics::require()?);
    Ok(())
}

pub fn is_metal_ladder(id: &str) -> bool {
    BLOCKS.iter().any(|(block, ..)| *block == id)
        || TAGS
            .get()
            .is_some_and(|tags| tags.contains("block", "create:metal_ladders", id))
}

static SERVICE: create_ladders::Table = create_ladders::Table {
    size: std::mem::size_of::<create_ladders::Table>(),
    use_block: use_addon_ladder,
    assisted_state: addon_placement_state,
};

pub fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the table stays live and immutable for the process lifetime.
    unsafe {
        services.publish(
            registry,
            create_ladders::NAME,
            create_ladders::VERSION,
            (&raw const SERVICE).cast(),
        )
    }
}

unsafe extern "C" fn use_addon_ladder(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    args: *const abi::UseBlock,
) -> i32 {
    // SAFETY: this service borrows the caller's live block-use context for this call.
    unsafe {
        dispatch_block_use(world, player, stack, args, |context| {
            STATES
                .get()
                .and_then(|states| use_block(context, states))
                .unwrap_or(BlockUseResult::Pass)
        })
    }
}

extern "C" fn addon_placement_state(position: Pos) -> u32 {
    assisted_state(position).unwrap_or(abi::UNLOADED_STATE)
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, name, map_color) in BLOCKS {
        let path = id
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?
            .1;
        let model = format!("create:block/{path}");
        let variants = std::array::from_fn::<_, 8, _>(|index| {
            let (facing, y) =
                [("north", 0), ("east", 90), ("south", 180), ("west", 270)][index / 2];
            let wet = index % 2 != 0;
            let properties = format!("facing={facing},waterlogged={wet}");
            let physical = format!("minecraft:ladder[{properties}]");
            (properties, physical, y)
        });
        let states = variants.each_ref().map(|(properties, physical, y)| State {
            properties,
            physical,
            model: &model,
            rotating_model: "",
            x: 0,
            y: *y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        });
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:ladder",
                hardness: None,
                map_color: Some(map_color),
            },
        )?;
        physics.set(
            registry,
            id,
            LADDER_HARDNESS,
            LADDER_HARDNESS,
            false,
            "minecraft:copper_bars",
        )?;
    }
    Ok(())
}

pub fn assisted_state(target: Pos) -> Option<u32> {
    PLACEMENT
        .get()
        .filter(|&(position, _)| position == target)
        .map(|(_, state)| state)
}

// Inspect at most the configured number of consecutive vertical cells, stopping
// at unknown data or the first non-ladder; never let an extreme setting wrap Y.
fn assist_target(
    mut target: Pos,
    step: i32,
    range: i32,
    mut cell: impl FnMut(Pos) -> Option<(u32, bool)>,
) -> Option<(Pos, u32)> {
    for _ in 0..range {
        target.y = target.y.checked_add(step)?;
        let (state, ladder) = cell(target)?;
        if !ladder {
            return Some((target, state));
        }
    }
    None
}

pub fn use_block(context: &mut UseBlock<'_>, states: &StateIds) -> Option<BlockUseResult> {
    if !context.with_item || context.sneaking {
        return None;
    }
    let content = CONTENT.get()?;
    let description = content.describe_state(context.state)?;
    let (block, properties) = description.split_once('[')?;
    if !is_metal_ladder(block) {
        return None;
    }
    let player = context.player.filter(|player| player.may_build())?;
    let facing = properties
        .strip_suffix(']')?
        .split(',')
        .find_map(|part| part.strip_prefix("facing="))?;
    let held: fastnbt::Value = fastnbt::from_bytes(&context.stack.read()?).ok()?;
    let held = item_id(&held).filter(|id| is_metal_ladder(id))?;
    let step = if player.view()?.pitch < 0.0 { 1 } else { -1 };

    let (target, state) = assist_target(
        context.position,
        step,
        server_settings::placement_assist_range(),
        |target| {
            let state = context.world.block_state(target)?;
            let description = content.describe_state(state)?;
            let name = description.split('[').next()?;
            Some((state, name == "minecraft:ladder" || is_metal_ladder(name)))
        },
    )?;
    if !states.replaceable.contains(&state)
        || context.world.can_survive(target, context.state) != Some(true)
    {
        return None;
    }
    let wet = content.state("minecraft:water[level=0]") == Some(state);
    let selected = content.state(&format!("{held}[facing={facing},waterlogged={wet}]"))?;
    if context.world.can_survive(target, selected) != Some(true) {
        return None;
    }
    let placed = PLACEMENT.with(|hint| {
        let previous = hint.replace(Some((target, selected)));
        let placed = context.place_held_block(target, context.face);
        hint.set(previous);
        placed
    });
    if placed {
        if !context.creative {
            context.stack.shrink(1);
        }
        return Some(BlockUseResult::Success);
    }
    None
}

pub fn rotate(context: &UseOnBlock<'_>) -> Option<UseResult> {
    if context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let content = CONTENT.get()?;
    let state = read(context.world, context.position);
    let description = content.describe_state(state)?;
    let (block, properties) = description.split_once('[')?;
    if !is_metal_ladder(block) {
        return None;
    }
    if context.face > 1 {
        return Some(UseResult::Success);
    }
    let properties = properties.strip_suffix(']')?;
    let facing = properties
        .split(',')
        .find_map(|part| part.strip_prefix("facing="))?;
    let wet = properties
        .split(',')
        .find_map(|part| part.strip_prefix("waterlogged="))?;
    let facing = match facing {
        "north" => "east",
        "east" => "south",
        "south" => "west",
        "west" => "north",
        _ => return None,
    };
    let next = content.state(&format!("{block}[facing={facing},waterlogged={wet}]"))?;
    if context.world.can_survive(context.position, next) != Some(true) {
        return None;
    }
    let changed = context.world.write_with_neighbor_shapes(&[BlockUpdate {
        position: context.position,
        state: next,
        flags: UPDATE_ALL,
    }]);
    if changed != 1 {
        return None;
    }
    if let Some(effects) = EFFECTS.get() {
        let pos = context.position;
        let coords = [pos.x, pos.y, pos.z];
        effects.play_sound(
            context.world,
            coords.map(|coord| f64::from(coord) + 0.5),
            "minecraft:block.wooden_trapdoor.close",
            SOUND_BLOCKS,
            0.25,
            1.25 * (0.5 + crate::decor::wrench_pitch(coords)),
        );
    }
    Some(UseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::assist_target;
    use moddedmc_api::Pos;

    #[test]
    fn placement_assist_obeys_range_in_both_directions() {
        let origin = Pos {
            x: 2,
            y: 60,
            z: 4,
        };
        for step in [-1, 1] {
            let mut visited = Vec::new();
            let (target, state) = assist_target(origin, step, 3, |pos| {
                visited.push(pos.y);
                Some((7, (pos.y - origin.y).abs() < 3))
            })
            .unwrap();
            assert_eq!([target.x, target.y, target.z], [2, 60 + step * 3, 4]);
            assert_eq!(state, 7);
            assert_eq!(visited, [60 + step, 60 + step * 2, 60 + step * 3]);

            let mut visited = Vec::new();
            let no_target = assist_target(origin, step, 3, |pos| {
                visited.push(pos.y);
                Some((7, (pos.y - origin.y).abs() < 4))
            });
            assert_eq!(no_target, None);
            assert_eq!(visited, [60 + step, 60 + step * 2, 60 + step * 3]);
        }
    }

    #[test]
    fn placement_assist_maximum_setting_stops_at_unloaded_or_overflow() {
        let origin = Pos {
            x: 2,
            y: 60,
            z: 4,
        };
        let mut visited = Vec::new();
        let result = assist_target(origin, 1, i32::MAX, |pos| {
            visited.push(pos.y);
            (pos.y < 63).then_some((7, true))
        });
        assert_eq!(result, None);
        assert_eq!(visited, [61, 62, 63]);

        for (y, step) in [(i32::MAX, 1), (i32::MIN, -1)] {
            let result = assist_target(Pos { y, ..origin }, step, i32::MAX, |_| {
                panic!("out-of-range coordinate must not be read");
            });
            assert_eq!(result, None);
        }
    }
}
