//! Registry definitions for the remaining Create 6.0.10 items and block states.

#[rustfmt::skip]
#[path = "release_catalog_data.rs"]
mod data;

use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_light,
    content::{Block, BlockMaterial, Content, Placement, State, placement},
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
    CopycatPanel,
    CopycatStep,
    Girder,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    placement::require()?;
    Ok(())
}

pub(super) struct ReleasedItem {
    pub id: &'static str,
    pub name: &'static str,
    pub stack_size: i32,
    pub rarity: &'static str,
    pub foil: bool,
}

#[derive(serde::Deserialize)]
struct ReleaseItemMesh {
    fallback: String,
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let item_meshes: HashMap<String, ReleaseItemMesh> = serde_json::from_str(include_str!(
        "../resources/assets/create/moddedmc/item_meshes.json"
    ))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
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
        let item_model = item_meshes
            .get(path)
            .map_or(item_model.as_str(), |mesh| &mesh.fallback);
        content.add_block(
            registry,
            &Block {
                id: block.id,
                display_name: block.name,
                // Paid Cart Assemblers need a live entity before the first native
                // cart passes after chunk load, even with no custom settings yet.
                entity: if matches!(
                    block.id,
                    crate::weighted_ejector::ID
                        | crate::cart_assembler_rail::ID
                        | crate::schematic::cannon::ID
                        | crate::schematic::table::ID
                ) {
                    block.id
                } else {
                    ""
                },
                item_model: if block.itemless {
                    "minecraft:item/air"
                } else {
                    item_model
                },
                states: &states,
            },
            match block.placement {
                PlacementKind::Default | PlacementKind::CopycatStep => None,
                _ => Some(crate::placed_state),
            },
        )?;
        if matches!(block.placement, PlacementKind::CopycatStep) {
            placement::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, block.id, place_copycat_step, |_| false, true)?;
        }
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
        if block.id == crate::cart_assembler_rail::ID {
            for state in &states {
                crate::cart_assembler_rail::register_shape(content, registry, state.properties)?;
            }
        }
        if matches!(block.id, "create:fake_track" | "create:minecart_anchor") {
            for state in &states {
                let selector = format!("{}[{}]", block.id, state.properties);
                content.set_state_shapes(registry, &selector, &[], &[], None)?;
            }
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
        if let Some((key, value)) = crate::release_item_maps::item_fuel_component(item.id) {
            components.insert(key, value);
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
    if matches!(block.placement, PlacementKind::Girder) {
        let axis = face_axis(args.face);
        let name = ["x", "y", "z"][usize::from(axis)];
        return content.state(&format!(
            "{id}[axis={name},bottom=false,top=false,waterlogged={},x={},z={}]",
            waterlogged(),
            axis == 0,
            axis == 2,
        ));
    }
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
        PlacementKind::Default
        | PlacementKind::Girder
        | PlacementKind::Rail
        | PlacementKind::CopycatStep => return None,
        PlacementKind::ClickedFace => args.face ^ 1,
        PlacementKind::CopycatPanel => nearest_looking_direction(args.yaw, args.pitch) ^ 1,
        PlacementKind::OppositeHorizontal | PlacementKind::HorizontalWaterlogged => horizontal ^ 1,
    };
    let facing = DIRECTIONS.get(usize::from(facing))?;
    let selector = match block.placement {
        PlacementKind::HorizontalWaterlogged | PlacementKind::CopycatPanel => {
            format!("{id}[facing={facing},waterlogged={}]", waterlogged())
        }
        _ => format!("{id}[facing={facing}]"),
    };
    content.state(&selector)
}

fn place_copycat_step(context: placement::Context<'_>) -> Option<u32> {
    let hit = context.hit;
    let horizontal = nearest_looking_direction(hit.yaw, 0.0);
    let facing = DIRECTIONS.get(usize::from(horizontal))?;
    let half = match hit.clicked_face {
        0 => "top",
        1 => "bottom",
        _ if hit.hit[1] > 0.5 => "top",
        _ => "bottom",
    };
    CONTENT.get()?.state(&format!(
        "create:copycat_step[facing={facing},half={half},waterlogged={}]",
        hit.water_source
    ))
}

#[cfg(test)]
mod fuel_default_tests {
    use super::*;
    use crate::release_item_maps::{item_fuel, item_fuel_component, item_fuel_defaults};

    #[test]
    fn generated_fuel_defaults_preserve_create_native_component_values() -> Result<(), &'static str>
    {
        for (id, carrier, ticks) in [
            ("create:blaze_cake", "minecraft:paper", 6400),
            ("create:cardboard", "minecraft:paper", 1000),
            ("create:cardboard_boots", "minecraft:paper", 1000),
            ("create:cardboard_chestplate", "minecraft:paper", 1000),
            ("create:cardboard_helmet", "minecraft:paper", 1000),
            ("create:cardboard_leggings", "minecraft:paper", 1000),
            ("create:cardboard_sword", "minecraft:paper", 1000),
            ("create:creative_blaze_cake", "minecraft:paper", i32::MAX),
        ] {
            assert_eq!(item_fuel(id), Some(ticks));
            let expected = nbt!({"burn_time": ticks});
            assert_eq!(
                item_fuel_component(id),
                Some(("minecraft:cooking_fuel", expected.clone())),
            );
            let bytes = item_fuel_defaults(id, carrier)
                .map_err(|_| "fuel encode")?
                .ok_or("fuel absent")?;
            let actual: Value = fastnbt::from_bytes(&bytes).map_err(|_| "fuel decode")?;
            assert_eq!(
                actual,
                nbt!({"id": carrier, "components": {
                    "minecraft:cooking_fuel": {"burn_time": ticks}
                }})
            );
            let mut components =
                HashMap::from([("minecraft:rarity", Value::String("common".into()))]);
            let (key, value) = item_fuel_component(id).ok_or("fuel component absent")?;
            components.insert(key, value);
            assert_eq!(
                components,
                HashMap::from([
                    ("minecraft:rarity", Value::String("common".into())),
                    ("minecraft:cooking_fuel", expected),
                ])
            );
        }
        for ordinary in ["create:extendo_grip", "create:blaze_cake_base"] {
            assert_eq!(item_fuel_component(ordinary), None);
            assert!(
                item_fuel_defaults(ordinary, "minecraft:paper")
                    .map_err(|_| "ordinary encode")?
                    .is_none()
            );
        }
        Ok(())
    }
}
