//! HorizontalRotatableBlock uses the opposite of the placing player's look.
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, State},
};

use crate::{RUNTIME, station, utility};

// The four explicit states are ordered by player yaw. The last entry keeps
// the persistent ID of the unfaced station used in older worlds.
const STATES: [(&str, u8, i16); 5] = [
    ("facing=north", 2, 0),
    ("facing=east", 5, 90),
    ("facing=south", 3, 180),
    ("facing=west", 4, 270),
    ("", 2, 0),
];
const STRENGTH: f32 = 2.5;

#[derive(Clone, Copy)]
pub struct StationBlock {
    pub id: &'static str,
    pub facing: u8,
}

pub fn lookup(state: u32) -> Option<StationBlock> {
    static LOOKUP: OnceLock<HashMap<u32, StationBlock>> = OnceLock::new();
    let content = RUNTIME.get()?.content;
    LOOKUP
        .get_or_init(|| {
            let mut states = HashMap::new();
            for id in std::iter::once(station::BLOCK).chain(utility::BLOCKS) {
                for &(properties, facing, _) in &STATES[..4] {
                    if let Some(state) = content.state(&format!("{id}[{properties}]")) {
                        states.insert(state, StationBlock { id, facing });
                    }
                }
            }
            states
        })
        .get(&state)
        .copied()
        .or_else(|| {
            // A selector without properties resolves to the new default
            // state, so look up an old station by its saved selector.
            let bare = content.describe_state(state)?;
            let id = std::iter::once(station::BLOCK)
                .chain(utility::BLOCKS)
                .find(|&id| id == bare)?;
            Some(StationBlock {
                id,
                facing: STATES[0].1,
            })
        })
}

pub fn is_auto(state: u32) -> bool {
    lookup(state).is_some_and(|block| block.id == station::BLOCK)
}

fn place(ctx: Placement<'_>) -> Option<u32> {
    let id = lookup(ctx.state)?.id;
    let index = (ctx.yaw / 90.0 + 0.5).floor() as i32;
    let (properties, _, _) = STATES[index.rem_euclid(4) as usize];
    RUNTIME.get()?.content.state(&format!("{id}[{properties}]"))
}

pub fn register(
    content: Content,
    reg: &mut Registry<'_>,
    id: &str,
    title: &str,
) -> Result<(), RegistrationError> {
    let path = id
        .split_once(':')
        .ok_or(RegistrationError::InvalidDefinition)?
        .1;
    let model = format!("easy_villagers:block/{path}");
    let states = STATES.map(|(properties, _, y)| State {
        properties,
        physical: "minecraft:glass",
        model: &model,
        rotating_model: "",
        x: 0,
        y,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    });
    content.add_block(
        reg,
        &Block {
            id,
            display_name: title,
            entity: id,
            item_model: &model,
            states: &states,
        },
        Some(place),
    )?;
    content.set_block_material(
        reg,
        id,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: None,
            map_color: None,
        },
    )?;
    // The release sets metal sounds and strength, without requiring a tool.
    RUNTIME
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .physics
        .set(reg, id, STRENGTH, STRENGTH, false, "minecraft:iron_block")
}
