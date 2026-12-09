//! ShearVinesModule replaces a vine tip and removes the hanging tail below it.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox, SOUND_PLAYERS, UNLOADED_STATE, UPDATE_ALL},
    block_fire,
    block_physics::BlockPhysics,
    content::{Block, Content, NeighborShape, State, World, WorldExtension},
    effects::{self, Effects},
    interaction::{UseOnBlock, UseResult},
    resources,
    stacks::{self, ItemStacks, StacksExtension},
};

use crate::{CONTENT, IDENTITY, module_enabled};

const ID: &str = "quark:cut_vine";
const VANILLA: &str = "minecraft:vine";
const FOLIAGE_ITEM_COLOR: u32 = 0x48b518;
const PROPERTIES: [&str; 5] = ["east", "north", "south", "up", "west"];
static HOST: OnceLock<(ItemStacks, Effects)> = OnceLock::new();

// Variants in the released Quark 4.1-489 blockstate.
const VARIANTS: [(&str, &str, i16); 32] = [
    (
        "east=false,north=false,south=false,up=false,west=false",
        "quark:block/cut_vine_1",
        0,
    ),
    (
        "east=false,north=false,south=true,up=false,west=false",
        "quark:block/cut_vine_1",
        0,
    ),
    (
        "east=false,north=false,south=false,up=false,west=true",
        "quark:block/cut_vine_1",
        90,
    ),
    (
        "east=false,north=true,south=false,up=false,west=false",
        "quark:block/cut_vine_1",
        180,
    ),
    (
        "east=true,north=false,south=false,up=false,west=false",
        "quark:block/cut_vine_1",
        270,
    ),
    (
        "east=true,north=true,south=false,up=false,west=false",
        "quark:block/cut_vine_2",
        0,
    ),
    (
        "east=true,north=false,south=true,up=false,west=false",
        "quark:block/cut_vine_2",
        90,
    ),
    (
        "east=false,north=false,south=true,up=false,west=true",
        "quark:block/cut_vine_2",
        180,
    ),
    (
        "east=false,north=true,south=false,up=false,west=true",
        "quark:block/cut_vine_2",
        270,
    ),
    (
        "east=true,north=false,south=false,up=false,west=true",
        "quark:block/cut_vine_2_opposite",
        0,
    ),
    (
        "east=false,north=true,south=true,up=false,west=false",
        "quark:block/cut_vine_2_opposite",
        90,
    ),
    (
        "east=true,north=true,south=true,up=false,west=false",
        "quark:block/cut_vine_3",
        0,
    ),
    (
        "east=true,north=false,south=true,up=false,west=true",
        "quark:block/cut_vine_3",
        90,
    ),
    (
        "east=false,north=true,south=true,up=false,west=true",
        "quark:block/cut_vine_3",
        180,
    ),
    (
        "east=true,north=true,south=false,up=false,west=true",
        "quark:block/cut_vine_3",
        270,
    ),
    (
        "east=true,north=true,south=true,up=false,west=true",
        "quark:block/cut_vine_4",
        0,
    ),
    (
        "east=false,north=false,south=false,up=true,west=false",
        "quark:block/cut_vine_u",
        0,
    ),
    (
        "east=false,north=false,south=true,up=true,west=false",
        "quark:block/cut_vine_1u",
        0,
    ),
    (
        "east=false,north=false,south=false,up=true,west=true",
        "quark:block/cut_vine_1u",
        90,
    ),
    (
        "east=false,north=true,south=false,up=true,west=false",
        "quark:block/cut_vine_1u",
        180,
    ),
    (
        "east=true,north=false,south=false,up=true,west=false",
        "quark:block/cut_vine_1u",
        270,
    ),
    (
        "east=true,north=true,south=false,up=true,west=false",
        "quark:block/cut_vine_2u",
        0,
    ),
    (
        "east=true,north=false,south=true,up=true,west=false",
        "quark:block/cut_vine_2u",
        90,
    ),
    (
        "east=false,north=false,south=true,up=true,west=true",
        "quark:block/cut_vine_2u",
        180,
    ),
    (
        "east=false,north=true,south=false,up=true,west=true",
        "quark:block/cut_vine_2u",
        270,
    ),
    (
        "east=true,north=false,south=false,up=true,west=true",
        "quark:block/cut_vine_2u_opposite",
        0,
    ),
    (
        "east=false,north=true,south=true,up=true,west=false",
        "quark:block/cut_vine_2u_opposite",
        90,
    ),
    (
        "east=true,north=true,south=true,up=true,west=false",
        "quark:block/cut_vine_3u",
        0,
    ),
    (
        "east=true,north=false,south=true,up=true,west=true",
        "quark:block/cut_vine_3u",
        90,
    ),
    (
        "east=false,north=true,south=true,up=true,west=true",
        "quark:block/cut_vine_3u",
        180,
    ),
    (
        "east=true,north=true,south=false,up=true,west=true",
        "quark:block/cut_vine_3u",
        270,
    ),
    (
        "east=true,north=true,south=true,up=true,west=true",
        "quark:block/cut_vine_4u",
        0,
    ),
];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_model_tint()?;
    content.require_extension(WorldExtension::FaceSturdy)?;
    if module_enabled("shear-vines.json") {
        content.require_state_shapes()?;
        let stacks = stacks::require()?;
        stacks.require_damage()?;
        stacks.require_extension(StacksExtension::Match)?;
        let _ = HOST.set((stacks, effects::require()?));
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if HOST.get().is_none() {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_item(reg, ID);
    }
    let physics_states = VARIANTS.map(|(props, _, _)| format!("{VANILLA}[{props}]"));
    let states: Vec<_> = VARIANTS
        .iter()
        .zip(&physics_states)
        .map(|(&(properties, model, y), physical)| State {
            properties,
            physical,
            model,
            rotating_model: "",
            x: 0,
            y,
            orientation: IDENTITY,
            shape: &[],
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Cut Vines",
            entity: "",
            item_model: "quark:item/cut_vine",
            states: &states,
        },
        None,
    )?;
    content.set_block_entityless(reg, ID)?;
    // Vine sheets have no collision and must not hide the wall behind them
    // when their models are presented on a full-block client carrier.
    for (properties, _, _) in VARIANTS {
        let outline = vine_outline(properties);
        content.set_state_shapes(reg, &format!("{ID}[{properties}]"), &[], &outline, None)?;
    }
    content.set_model_tint(reg, ID, 0, 2, FOLIAGE_ITEM_COLOR, FOLIAGE_ITEM_COLOR)?;
    physics.set(reg, ID, 0.2, 0.2, false, VANILLA)?;
    block_fire::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, ID, 5, 300, true, false)
}

fn vine_outline(properties: &str) -> Vec<CollisionBox> {
    const T: f64 = 1.0 / 16.0;
    let mut boxes: Vec<_> = [
        ("east=true", [1.0 - T, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ("west=true", [0.0, 0.0, 0.0], [T, 1.0, 1.0]),
        ("north=true", [0.0, 0.0, 0.0], [1.0, 1.0, T]),
        ("south=true", [0.0, 0.0, 1.0 - T], [1.0, 1.0, 1.0]),
        ("up=true", [0.0, 1.0 - T, 0.0], [1.0, 1.0, 1.0]),
    ]
    .into_iter()
    .filter(|(flag, _, _)| properties.split(',').any(|value| value == *flag))
    .map(|(_, min, max)| CollisionBox { min, max })
    .collect();
    if boxes.is_empty() {
        boxes.push(CollisionBox {
            min: [0.0; 3],
            max: [1.0; 3],
        });
    }
    boxes
}

fn at(world: World<'_>, content: Content, pos: Pos) -> Option<String> {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state).then_some(())?;
    content.describe_state(state[0])
}

fn selector<'a>(state: &'a str, id: &str) -> Option<&'a str> {
    state.strip_prefix(id)?.strip_prefix('[')?.strip_suffix(']')
}

pub(crate) fn neighbor_shape(args: &NeighborShape<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let state = content.describe_state(args.state)?;
    let properties = selector(&state, ID)?;
    let above = Pos {
        y: args.position.y + 1,
        ..args.position
    };
    let support = at(args.world, content, above);
    let vine_above = support
        .as_deref()
        .and_then(|state| selector(state, VANILLA));
    let supported = PROPERTIES.map(|property| {
        let yes = format!("{property}=true");
        let holds = if property == "up" {
            args.world.face_sturdy(above, 0)
        } else {
            vine_above.is_some_and(|state| state.split(',').any(|value| value == yes))
        };
        (
            property,
            holds && properties.split(',').any(|value| value == yes),
        )
    });
    if !supported.iter().any(|&(_, holds)| holds) {
        return content.state("minecraft:air");
    }
    let next = supported
        .map(|(name, holds)| format!("{name}={holds}"))
        .join(",");
    content.state(&format!("{ID}[{next}]"))
}

pub(crate) fn shear(args: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(content), Some((stacks, effects))) = (CONTENT.get().copied(), HOST.get().copied())
    else {
        return UseResult::Pass;
    };
    let Some(state) = at(args.world, content, args.position) else {
        return UseResult::Pass;
    };
    let Some(properties) = selector(&state, VANILLA) else {
        return UseResult::Pass;
    };
    let Some(original) = args.stack.read() else {
        return UseResult::Pass;
    };
    if !matches!(args.item, "shears" | "minecraft:shears")
        && stacks.in_tag(&original, "c:tools/shear") != Some(true)
    {
        return UseResult::Pass;
    }
    let Some(cut) = content.state(&format!("{ID}[{properties}]")) else {
        return UseResult::Fail;
    };
    if !args.creative {
        let Some(worn) = stacks.damage(&original, 1) else {
            return UseResult::Fail;
        };
        if !args.stack.write(&worn) {
            return UseResult::Fail;
        }
    }
    if args.world.write(&[BlockUpdate {
        position: args.position,
        state: cut,
        flags: UPDATE_ALL,
    }]) != 1
    {
        if !args.creative && !args.stack.write(&original) {
            moddedmc_api::error("quark: failed to restore shears after vine update failure");
        }
        return UseResult::Fail;
    }

    let mut pos = args.position;
    while let Some(y) = pos.y.checked_sub(1) {
        pos.y = y;
        let Some(state) = at(args.world, content, pos) else {
            break;
        };
        if (selector(&state, VANILLA).is_none() && selector(&state, ID).is_none())
            || !args.world.destroy(pos, false)
        {
            break;
        }
    }
    effects.play_sound(
        args.world,
        [args.position.x, args.position.y, args.position.z].map(|v| f64::from(v) + 0.5),
        "minecraft:entity.sheep.shear",
        SOUND_PLAYERS,
        0.5,
        1.0,
    );
    UseResult::Success
}
