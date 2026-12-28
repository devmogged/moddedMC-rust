//! RedstoneRandomizerModule's persistent output choice while the input stays high.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_physics::BlockPhysics,
    block_ticks::{self, BlockTicks, Priority, ScheduledBlock},
    content::{Block, Content, Placement, State, World, WorldExtension},
    interaction::{self, InteractionExtension, RedstoneQuery},
    resources,
};

use crate::{CONTENT, IDENTITY, module_enabled};

const RECIPE_ADVANCEMENT: &str =
    "quark:advancement/recipes/redstone/automation/crafting/redstone_randomizer.json";
const ID: &str = "quark:redstone_randomizer";
const DIRECTIONS: [(&str, u8, i32, i32); 4] = [
    ("north", 2, 0, -1),
    ("east", 5, 1, 0),
    ("south", 3, 0, 1),
    ("west", 4, -1, 0),
];
static TICKS: OnceLock<BlockTicks> = OnceLock::new();

// Variants in the released Quark 4.1-489 blockstate.
const VARIANTS: [(&str, &str, i16); 12] = [
    (
        "facing=north,powered=off",
        "quark:block/randomizer_off",
        180,
    ),
    (
        "facing=east,powered=left",
        "quark:block/randomizer_on_left",
        270,
    ),
    ("facing=east,powered=off", "quark:block/randomizer_off", 270),
    (
        "facing=east,powered=right",
        "quark:block/randomizer_on_right",
        270,
    ),
    (
        "facing=north,powered=left",
        "quark:block/randomizer_on_left",
        180,
    ),
    (
        "facing=north,powered=right",
        "quark:block/randomizer_on_right",
        180,
    ),
    (
        "facing=south,powered=left",
        "quark:block/randomizer_on_left",
        0,
    ),
    ("facing=south,powered=off", "quark:block/randomizer_off", 0),
    (
        "facing=south,powered=right",
        "quark:block/randomizer_on_right",
        0,
    ),
    (
        "facing=west,powered=left",
        "quark:block/randomizer_on_left",
        90,
    ),
    ("facing=west,powered=off", "quark:block/randomizer_off", 90),
    (
        "facing=west,powered=right",
        "quark:block/randomizer_on_right",
        90,
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Power {
    Off,
    Left,
    Right,
}

impl Power {
    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Signal)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::CompareState)?;
    content.require_extension(WorldExtension::FaceSturdy)?;
    if module_enabled("redstone-randomizer.json") {
        let ticks = block_ticks::require()?;
        ticks.require_neighbor()?;
        ticks.require_priority()?;
        let _ = TICKS.set(ticks);
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let Some(ticks) = TICKS.get().copied() else {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        resources.disable_pack_item(reg, ID)?;
        return resources.disable_pack_resource(reg, RECIPE_ADVANCEMENT);
    };
    let states = VARIANTS.map(|(properties, model, y)| State {
        properties,
        physical: "minecraft:repeater",
        model,
        rotating_model: "",
        x: 0,
        y,
        orientation: IDENTITY,
        shape: &[],
    });
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Redstone Randomizer",
            entity: "",
            item_model: "quark:item/redstone_randomizer",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    content.set_block_entityless(reg, ID)?;
    physics.set(reg, ID, 0.0, 0.0, false, "minecraft:stone")?;
    ticks.register::<Randomizer>(reg, ID)
}

pub(crate) fn require_redstone() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::Redstone)
}

pub(crate) fn register_redstone(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_redstone(
            reg,
            |query| {
                crate::metal_buttons::output(query)
                    .or_else(|| crate::obsidian_plate::output(query))
                    .or_else(|| crate::ender_watcher::output(query.state))
                    .unwrap_or_else(|| signal(query))
            },
            |state, _| {
                state_at(state).is_some()
                    || crate::ender_watcher::output(state).is_some()
                    || crate::metal_buttons::is_button(state)
                    || crate::obsidian_plate::powered(state).is_some()
            },
        )
}

fn state_at(state: u32) -> Option<(usize, Power)> {
    let desc = CONTENT.get()?.describe_state(state)?;
    let properties = desc
        .strip_prefix("quark:redstone_randomizer[")?
        .strip_suffix(']')?;
    let (facing, power) = properties.split_once(",powered=")?;
    let facing = facing.strip_prefix("facing=")?;
    let direction = DIRECTIONS
        .iter()
        .position(|(name, _, _, _)| *name == facing)?;
    let power = match power {
        "off" => Power::Off,
        "left" => Power::Left,
        "right" => Power::Right,
        _ => return None,
    };
    Some((direction, power))
}

fn state_with(direction: usize, power: Power) -> Option<u32> {
    CONTENT.get()?.state(&format!(
        "{ID}[facing={},powered={}]",
        DIRECTIONS[direction].0,
        power.name()
    ))
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    state_at(args.state)?;
    let direction = ((args.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    state_with(direction, Power::Off)
}

fn offset(position: Pos, direction: usize) -> Pos {
    let (_, _, x, z) = DIRECTIONS[direction];
    Pos {
        x: position.x + x,
        z: position.z + z,
        ..position
    }
}

fn powered(world: World<'_>, position: Pos, direction: usize) -> bool {
    let input = offset(position, direction);
    if world.signal(input, DIRECTIONS[direction].1) != 0 {
        return true;
    }
    let mut state = [UNLOADED_STATE];
    world.read(&[input], &mut state)
        && CONTENT
            .get()
            .and_then(|content| content.describe_state(state[0]))
            .is_some_and(|desc| {
                desc.strip_prefix("minecraft:redstone_wire[")
                    .is_some_and(|properties| {
                        properties.trim_end_matches(']').split(',').any(|pair| {
                            pair.strip_prefix("power=")
                                .is_some_and(|value| value != "0")
                        })
                    })
            })
}

fn signal(query: &RedstoneQuery<'_>) -> u8 {
    let Some((facing, power)) = state_at(query.state) else {
        return 0;
    };
    let direction = match power {
        Power::Off => return 0,
        Power::Left => (facing + 3) % DIRECTIONS.len(),
        Power::Right => (facing + 1) % DIRECTIONS.len(),
    };
    if query.direction == DIRECTIONS[direction].1 {
        15
    } else {
        0
    }
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    state_at(state).is_none()
        || world.face_sturdy(
            Pos {
                y: pos.y - 1,
                ..pos
            },
            1,
        )
}

fn neighbor_changed(world: World<'_>, pos: Pos, state: u32) {
    let (Some(ticks), Some((direction, power))) = (TICKS.get().copied(), state_at(state)) else {
        return;
    };
    if !can_survive(world, pos, state) {
        world.destroy(pos, true);
    } else if powered(world, pos, direction) != (power != Power::Off) {
        let priority = if power == Power::Off {
            Priority::High
        } else {
            Priority::VeryHigh
        };
        ticks.schedule_with_priority(world, pos, 2, priority);
    }
}

struct Randomizer;

impl ScheduledBlock for Randomizer {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(neighbor_changed);

    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(|world, pos, state| {
        if let (Some((direction, _)), Some(ticks)) = (state_at(state), TICKS.get())
            && powered(world, pos, direction)
        {
            ticks.schedule(world, pos, 1);
        }
    });

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some((direction, previous)) = state_at(state) else {
            return;
        };
        let input = powered(world, pos, direction);
        if input == (previous != Power::Off) {
            return;
        }
        let next = if input {
            match world.random_int(2) {
                Some(0) => Power::Left,
                Some(_) => Power::Right,
                None => return,
            }
        } else {
            Power::Off
        };
        if let Some(next_state) = state_with(direction, next)
            && world.compare_state(pos, state, next_state)
        {
            let output = if next == Power::Off { previous } else { next };
            let turn = if output == Power::Left { 1 } else { 3 };
            world.update_neighbors(offset(pos, (direction + turn) % DIRECTIONS.len()));
        }
    }
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn disabled_module_excludes_its_released_recipe_advancement() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/quark")
            .join(RECIPE_ADVANCEMENT.strip_prefix("quark:").unwrap());
        let raw = std::fs::read_to_string(path).unwrap();
        let data: Value = serde_json::from_str(&raw).unwrap();
        let recipe = "quark:automation/crafting/redstone_randomizer";
        assert_eq!(
            data["neoforge:conditions"],
            json!([{"type": "zeta:flag", "flag": "redstone_randomizer"}])
        );
        assert_eq!(data["parent"], json!("minecraft:recipes/root"));
        assert_eq!(
            data["criteria"]["has_the_recipe"]["conditions"]["recipe"],
            json!(recipe)
        );
        assert_eq!(
            data["criteria"]["has_the_recipe"]["trigger"],
            json!("minecraft:recipe_unlocked")
        );
        assert_eq!(data["criteria"]["test"]["trigger"], json!("minecraft:tick"));
        assert_eq!(data["requirements"], json!([["has_the_recipe", "test"]]));
        assert_eq!(data["rewards"]["recipes"], json!([recipe]));
    }
}
