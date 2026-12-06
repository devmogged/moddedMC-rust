//! IronRodModule's released states and End Rod placement.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry, block_light,
    block_physics::{BlockPhysics, StatePredicates},
    content::{Block, BlockMaterial, Content, Placement, State, UNLOADED_STATE},
};

use crate::{CONTENT, IDENTITY, module_enabled};

const ID: &str = "quark:iron_rod";
const DIRECTIONS: [(&str, i16, i16, [i32; 3]); 6] = [
    ("down", 180, 0, [0, -1, 0]),
    ("up", 0, 0, [0, 1, 0]),
    ("north", 90, 0, [0, 0, -1]),
    ("south", 90, 180, [0, 0, 1]),
    ("west", 90, 270, [-1, 0, 0]),
    ("east", 90, 90, [1, 0, 0]),
];
static STATES: OnceLock<[[Option<u32>; 2]; 6]> = OnceLock::new();

fn properties(facing: &str, connected: bool) -> String {
    format!("connected={connected},facing={facing}")
}

fn state_ids(content: Content) -> &'static [[Option<u32>; 2]; 6] {
    STATES.get_or_init(|| {
        DIRECTIONS.map(|(facing, _, _, _)| {
            [true, false]
                .map(|connected| content.state(&format!("{ID}[{}]", properties(facing, connected))))
        })
    })
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if !module_enabled("iron-rod.json") {
        return Ok(());
    }
    // EndRod defaults upward. The first released BooleanProperty value is true.
    let variants: Vec<_> = [1, 0, 2, 3, 4, 5]
        .into_iter()
        .flat_map(|index| {
            let (facing, x, y, _) = DIRECTIONS[index];
            [true, false].map(move |connected| {
                (
                    properties(facing, connected),
                    format!("minecraft:end_rod[facing={facing}]"),
                    if connected {
                        "quark:block/iron_rod_base"
                    } else {
                        "quark:block/iron_rod"
                    },
                    x,
                    y,
                )
            })
        })
        .collect();
    let states: Vec<_> = variants
        .iter()
        .map(|(properties, physical, model, x, y)| State {
            properties,
            physical,
            model,
            rotating_model: "",
            x: *x,
            y: *y,
            orientation: IDENTITY,
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Iron Rod",
            entity: "",
            item_model: "quark:item/iron_rod",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    content.set_block_entityless(registry, ID)?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(5.0),
            map_color: Some("color_gray"),
        },
    )?;
    physics.set(registry, ID, 5.0, 10.0, false, "minecraft:iron_block")?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (properties, _, _, _, _) in &variants {
        let selector = format!("{ID}[{properties}]");
        light.set_emission(registry, &selector, 0)?;
        physics.set_state_predicates(
            registry,
            &selector,
            StatePredicates {
                solid: Some(true),
                ..StatePredicates::default()
            },
        )?;
    }
    Ok(())
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let states = state_ids(*CONTENT.get()?);
    if states[1][0] != Some(args.state) {
        return None;
    }
    let facing = usize::from(args.face);
    let (_, _, _, [x, y, z]) = *DIRECTIONS.get(facing)?;
    let backing = Pos {
        x: args.position.x - x,
        y: args.position.y - y,
        z: args.position.z - z,
    };
    let mut state = [UNLOADED_STATE];
    let stacked =
        args.world.read(&[backing], &mut state) && states[facing].contains(&Some(state[0]));
    states[if stacked { facing ^ 1 } else { facing }][0]
}
