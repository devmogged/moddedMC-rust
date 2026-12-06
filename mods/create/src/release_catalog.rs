//! Registry definitions for the remaining Create 6.0.10 items and block states.

#[rustfmt::skip]
#[path = "release_catalog_data.rs"]
mod data;

use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    RegistrationError, Registry, block_light,
    content::{Block, BlockMaterial, Content, Placement, State},
    items::{self, Item},
};

use crate::{
    CONTENT, DIRECTIONS, belt_tunnel::read, kinetics::face_axis, nearest_looking_direction,
};

pub(super) struct ReleasedBlock {
    pub id: &'static str,
    pub name: &'static str,
    pub physical: &'static str,
    pub map_color: &'static str,
    pub itemless: bool,
    pub placement: PlacementKind,
    pub states: &'static [State<'static>],
}

#[derive(Clone, Copy)]
pub(super) enum PlacementKind {
    Default,
    ClickedFace,
    OppositeHorizontal,
    HorizontalWaterlogged,
    Rail,
}

pub(super) struct ReleasedItem {
    pub id: &'static str,
    pub name: &'static str,
    pub stack_size: i32,
    pub rarity: &'static str,
    pub foil: bool,
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for block in data::BLOCKS {
        let states: Vec<_> = block
            .states
            .iter()
            .map(|state| State {
                properties: state.properties,
                physical: block.physical,
                model: state.model,
                rotating_model: "",
                x: state.x,
                y: state.y,
                orientation: state.orientation,
                shape: state.shape,
            })
            .collect();
        let path = block.id.trim_start_matches("create:");
        let item_model = format!("create:item/{path}");
        content.add_block(
            registry,
            &Block {
                id: block.id,
                display_name: block.name,
                entity: "",
                item_model: if block.itemless {
                    "minecraft:item/air"
                } else {
                    &item_model
                },
                states: &states,
            },
            match block.placement {
                PlacementKind::Default => None,
                _ => Some(crate::placed_state),
            },
        )?;
        content.set_block_material(
            registry,
            block.id,
            &BlockMaterial {
                template: block.physical,
                hardness: None,
                map_color: (block.map_color != "none").then_some(block.map_color),
            },
        )?;
        if block.itemless {
            content.set_block_itemless(registry, block.id, None)?;
        }
    }
    block_light::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set_emission(registry, "create:refined_radiance_casing", 12)?;

    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for item in data::ITEMS {
        let mut components = HashMap::from([
            ("minecraft:max_stack_size", Value::Int(item.stack_size)),
            ("minecraft:rarity", Value::String(item.rarity.into())),
        ]);
        if item.foil {
            components.insert("minecraft:enchantment_glint_override", Value::Byte(1));
        }
        if item.id == "create:cardboard_sword" {
            components.insert("minecraft:cooking_fuel", nbt!({"burn_time": 1000}));
        }
        if item.id == "create:extendo_grip" {
            components.insert("minecraft:max_damage", Value::Int(200));
            components.insert("minecraft:damage", Value::Int(0));
        }
        let bytes = fastnbt::to_bytes(&nbt!({"id": "minecraft:paper", "components": components}))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let path = item.id.trim_start_matches("create:");
        defaults.add_item(
            registry,
            &Item {
                id: item.id,
                display_name: item.name,
                carrier: "minecraft:paper",
                model: &format!("create:item/{path}"),
            },
            &bytes,
        )?;
    }
    Ok(())
}

pub(crate) fn placed(args: &Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let selector = content.describe_state(args.state)?;
    let (id, _) = selector.split_once('[')?;
    let block = data::BLOCKS.iter().find(|block| block.id == id)?;
    let horizontal = nearest_looking_direction(args.yaw, 0.0);
    let waterlogged = || content.state("minecraft:water") == Some(read(args.world, args.position));
    if matches!(block.placement, PlacementKind::Rail) {
        let shape = if face_axis(horizontal) == 0 {
            "east_west"
        } else {
            "north_south"
        };
        let waterlogged = waterlogged();
        let properties = if id == "create:cart_assembler" {
            format!(
                "backwards=false,powered=false,rail_type=regular,shape={shape},waterlogged={waterlogged}"
            )
        } else {
            format!("backwards=false,shape={shape},waterlogged={waterlogged}")
        };
        return content.state(&format!("{id}[{properties}]"));
    }
    let facing = match block.placement {
        PlacementKind::Default | PlacementKind::Rail => return None,
        PlacementKind::ClickedFace => args.face ^ 1,
        PlacementKind::OppositeHorizontal | PlacementKind::HorizontalWaterlogged => horizontal ^ 1,
    };
    let facing = DIRECTIONS.get(usize::from(facing))?;
    let selector = match block.placement {
        PlacementKind::HorizontalWaterlogged => {
            format!("{id}[facing={facing},waterlogged={}]", waterlogged())
        }
        _ => format!("{id}[facing={facing}]"),
    };
    content.state(&selector)
}
