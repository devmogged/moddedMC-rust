//! VerticalSlabsModule's vanilla-derived slabs (Quark 4.1-489).
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire, block_physics,
    block_physics::BlockPhysics,
    content::{self, Block, BlockMaterial, Content, ShapeBox, State, placement},
    items, resources, weathering_copper,
};

use crate::{BlockSpec, IDENTITY, configure_block};

struct SlabSpec {
    parent: &'static str,
    name: &'static str,
    half_model: &'static str,
    double_model: &'static str,
}

include!("vertical_slab_specs.rs");
include!("vertical_slab_custom_specs.rs");

const TYPES: [&str; 5] = ["north", "south", "west", "east", "double"];
const FACES: [u8; 4] = [2, 3, 4, 5];
const ROTATIONS: [i16; 5] = [0, 180, 270, 90, 0];
const SUPPORT: [u8; 5] = [1 << 3, 1 << 2, 1 << 5, 1 << 4, 255];
// Quark's pane/wall rule adds connections perpendicular to the slab type's axis.
// The other sides retain native full-face support, including for double slabs.
const SIDE_CONNECTIONS: [u8; 5] = [0b1100, 0b1100, 0b0011, 0b0011, 0];
const SHAPES: [ShapeBox; 5] = [
    ShapeBox {
        min: [0, 0, 8],
        max: [16, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 16, 8],
    },
    ShapeBox {
        min: [8, 0, 0],
        max: [16, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [8, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 16, 16],
    },
];
const COPPER: [&str; 8] = [
    "quark:cut_copper_vertical_slab",
    "quark:exposed_cut_copper_vertical_slab",
    "quark:weathered_cut_copper_vertical_slab",
    "quark:oxidized_cut_copper_vertical_slab",
    "quark:waxed_cut_copper_vertical_slab",
    "quark:waxed_exposed_cut_copper_vertical_slab",
    "quark:waxed_weathered_cut_copper_vertical_slab",
    "quark:waxed_oxidized_cut_copper_vertical_slab",
];

// The registry is immutable after startup. Resolve each state once on first placement.
static STATE_IDS: OnceLock<HashMap<u32, [u32; 10]>> = OnceLock::new();

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::module_enabled("vertical-slabs.json"))
}

fn allow_side_connections() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::fs::read_to_string(moddedmc_api::data_dir().join("vertical-slabs.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|config| config.get("allowSideConnections")?.as_bool())
            .unwrap_or(true)
    })
}

fn selector(id: &str, index: usize) -> String {
    format!(
        "{id}[type={},waterlogged={}]",
        TYPES[index / 2],
        !index.is_multiple_of(2)
    )
}

fn state_ids(ctx: &placement::Context<'_>) -> Option<&'static [u32; 10]> {
    let api = content::require().ok()?;
    STATE_IDS
        .get_or_init(|| {
            VANILLA
                .iter()
                .chain(CUSTOM)
                .filter_map(|spec| {
                    let id = format!("quark:{}_vertical_slab", spec.parent);
                    let ids: Vec<_> = (0..10)
                        .map(|i| api.state(&selector(&id, i)))
                        .collect::<Option<_>>()?;
                    let ids: [u32; 10] = ids.try_into().ok()?;
                    Some((ids[0], ids))
                })
                .collect()
        })
        .get(&ctx.hit.default_state)
}

fn direction(hit: &moddedmc_api::abi::PlacementContext) -> usize {
    if let Some(index) = FACES.iter().position(|&face| face == hit.clicked_face) {
        return index;
    }
    // Java Direction.fromYRot(angle).getOpposite(), including its quadrant ties.
    let x = f64::from(hit.hit[0]) - 0.5;
    let z = f64::from(hit.hit[2]) - 0.5;
    let rotation = (-x.atan2(z).to_degrees() / 90.0 + 0.5).floor() as i32;
    [0, 3, 1, 2][rotation.rem_euclid(4) as usize]
}

pub(crate) fn replace(ctx: placement::Context<'_>) -> bool {
    let Some(ids) = state_ids(&ctx) else {
        return false;
    };
    let Some(index) = ids[..8].iter().position(|&id| id == ctx.hit.existing_state) else {
        return false;
    };
    let ty = index / 2;
    if ctx.hit.position == ctx.hit.clicked_position {
        ctx.hit.clicked_face == FACES[ty] && direction(&ctx.hit) == ty
    } else {
        ctx.hit.clicked_face != FACES[ty]
    }
}

pub(crate) fn select(ctx: placement::Context<'_>) -> Option<u32> {
    let Some(ids) = state_ids(&ctx) else {
        let description = crate::CONTENT
            .get()?
            .describe_state(ctx.hit.default_state)?;
        let (block, _) = description.split_once('[')?;
        return crate::furniture::place(&ctx, block)
            .or_else(|| crate::wooden_posts::place(&ctx, block))
            .or_else(|| crate::hedges::place(&ctx, block))
            .or_else(|| crate::corundum::place(ctx, block));
    };
    Some(if ctx.hit.replacing_same {
        ids[8]
    } else {
        ids[direction(&ctx.hit) * 2 + usize::from(ctx.hit.water_source)]
    })
}

fn combustible(parent: &str) -> bool {
    matches!(
        parent,
        "acacia"
            | "birch"
            | "dark_oak"
            | "jungle"
            | "oak"
            | "spruce"
            | "mangrove"
            | "cherry"
            | "bamboo"
            | "bamboo_mosaic"
    )
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    placement::require()?;
    weathering_copper::require()?;
    items::require_block_defaults()?;
    if enabled() && allow_side_connections() {
        block_physics::require()?.require_connection_overrides()?;
    }
    Ok(())
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !enabled() {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for spec in VANILLA.iter().chain(CUSTOM) {
            resources.disable_pack_item(reg, &format!("quark:{}_vertical_slab", spec.parent))?;
        }
        return Ok(());
    }
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fuel = items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": 150i32}}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;

    for spec in VANILLA {
        let material = format!("minecraft:{}_slab", spec.parent);
        let id = register_geometry(content, reg, spec, &material)?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template: &material,
                hardness: None,
                map_color: None,
            },
        )?;
        if combustible(spec.parent) {
            fire.set(reg, &id, 5, 20, true, false)?;
            fuel.set(reg, &id, &defaults)?;
        } else {
            fire.set(reg, &id, 0, 0, false, false)?;
        }
    }
    weathering_copper::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, COPPER)
}

pub(crate) fn register_custom(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
    material: &BlockSpec,
) -> Result<(), RegistrationError> {
    if !enabled() {
        return Ok(());
    }
    let spec = CUSTOM
        .iter()
        .find(|spec| spec.parent == material.path)
        .ok_or(RegistrationError::InvalidDefinition)?;
    let wood = material.material_template == "minecraft:oak_planks";
    let template = if wood {
        "minecraft:oak_slab"
    } else {
        "minecraft:stone_slab"
    };
    let id = register_geometry(content, reg, spec, template)?;
    configure_block(content, physics, reg, &id, material)?;
    if wood {
        return crate::vertical_planks::wood_properties(reg, &id, 150);
    }
    // VerticalSlabBlock delegates burn odds to its horizontal parent; thatch's
    // parent slab delegates to ThatchBlock. Its grass sound supplies zero spread.
    let burn = if material.path == "thatch" { 300 } else { 0 };
    block_fire::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, &id, 0, burn, false, false)
}

fn register_geometry(
    content: Content,
    reg: &mut Registry<'_>,
    spec: &SlabSpec,
    material: &str,
) -> Result<String, RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let path = format!("{}_vertical_slab", spec.parent);
    let id = format!("quark:{path}");
    let properties: Vec<_> = (0..10)
        .map(|i| format!("type={},waterlogged={}", TYPES[i / 2], i % 2 != 0))
        .collect();
    let physical: Vec<_> = (0..10)
        .map(|i| {
            format!(
                "{material}[type={},waterlogged={}]",
                if i < 8 { "bottom" } else { "double" },
                i % 2 != 0
            )
        })
        .collect();
    let states: Vec<_> = (0..10)
        .map(|i| State {
            properties: &properties[i],
            physical: &physical[i],
            model: if i < 8 {
                spec.half_model
            } else {
                spec.double_model
            },
            rotating_model: "",
            x: 0,
            y: ROTATIONS[i / 2],
            orientation: IDENTITY,
            shape: std::slice::from_ref(&SHAPES[i / 2]),
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: &id,
            display_name: spec.name,
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states: &states,
        },
        None,
    )?;
    placement.set(reg, &id, select, replace, true)?;
    let connections = if allow_side_connections() {
        Some(block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?)
    } else {
        None
    };
    for (ty, support) in SUPPORT.into_iter().enumerate() {
        for wet in [false, true] {
            let state = selector(&id, ty * 2 + usize::from(wet));
            placement.set_face_support(reg, &state, support)?;
            placement.set_water_fill(reg, &state, ty != 4 && !wet)?;
            if let Some(physics) = connections {
                let mask = SIDE_CONNECTIONS[ty];
                if mask != 0 {
                    physics.set_connection_overrides(reg, &state, mask, mask, mask, mask)?;
                }
            }
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_vanilla_families_and_copper_stages() {
        assert_eq!(VANILLA.len(), 59);
        assert_eq!(CUSTOM.len(), 63);
        for id in COPPER {
            assert!(
                VANILLA
                    .iter()
                    .any(|spec| format!("quark:{}_vertical_slab", spec.parent) == id)
            );
        }
        assert_eq!(VANILLA.iter().filter(|s| combustible(s.parent)).count(), 10);
        assert!(!combustible("crimson"));
        assert!(!combustible("warped"));
    }
}
