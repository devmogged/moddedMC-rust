use moddedmc_api::{
    RegistrationError, Registry, abi::CollisionBox, block_physics::BlockPhysics, content::Content,
    items,
};

use crate::galena::{Material, register_block, whole_block};

const FACINGS: [(&str, i16); 4] = [("north", 0), ("east", 90), ("south", 180), ("west", 270)];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fuel = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": 300i32}},
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (wood, name, sound, physical, color) in [
        (
            "pewen",
            "Pewen",
            "minecraft:cherry_planks",
            "minecraft:cherry_fence_gate",
            "wood",
        ),
        (
            "thornwood",
            "Thornwood",
            "minecraft:oak_planks",
            "minecraft:oak_fence_gate",
            "color_gray",
        ),
    ] {
        let material = Material {
            template: physical,
            hardness: 2.0,
            blast_resistance: 3.0,
            map_color: Some("wood"),
            sound_from: sound,
            tool_required: false,
        };
        let gate = format!("{wood}_fence_gate");
        let gate_id = format!("alexscaves:{gate}");
        let mut variants = Vec::with_capacity(32);
        let mut shapes = Vec::with_capacity(32);
        for (facing, y) in FACINGS {
            for in_wall in [false, true] {
                for open in [false, true] {
                    let wall_suffix = if in_wall { "_wall" } else { "" };
                    let open_suffix = if open { "_open" } else { "" };
                    let model = format!("{gate}{wall_suffix}{open_suffix}");
                    for powered in [false, true] {
                        let props = format!(
                            "facing={facing},in_wall={in_wall},open={open},powered={powered}"
                        );
                        let mut variant = whole_block(&model, &format!("{physical}[{props}]"))
                            .with_properties(props);
                        variant.y = (y + 180) % 360;
                        variants.push(variant);
                        shapes.push((matches!(facing, "east" | "west"), in_wall, open));
                    }
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (&gate, &format!("{name} Fence Gate")),
            &variants,
            None,
            material,
        )?;
        content.set_block_entityless(registry, &gate_id)?;
        defaults.set(registry, &gate_id, &fuel)?;
        for (state, (sideways, in_wall, open)) in variants.iter().zip(shapes) {
            let (min, max) = if sideways {
                ([0.375, 0.0, 0.0], [0.625, 1.0, 1.0])
            } else {
                ([0.0, 0.0, 0.375], [1.0, 1.0, 0.625])
            };
            let mut outline = CollisionBox { min, max };
            let mut collision = outline;
            collision.max[1] = 1.5;
            if in_wall {
                outline.max[1] = 0.8125;
            }
            let boxes = [collision];
            let selector = format!("{gate_id}[{}]", state.properties);
            content.set_state_shapes(
                registry,
                &selector,
                if open { &[] } else { &boxes },
                &[outline],
                None,
            )?;
        }

        let trapdoor = format!("{wood}_trapdoor");
        let trapdoor_id = format!("alexscaves:{trapdoor}");
        let mut variants = Vec::with_capacity(64);
        for (facing, y) in FACINGS {
            for half in ["bottom", "top"] {
                for open in [false, true] {
                    let model = format!("{trapdoor}_{}", if open { "open" } else { half });
                    for powered in [false, true] {
                        for wet in [false, true] {
                            let props = format!(
                                "facing={facing},half={half},open={open},powered={powered},waterlogged={wet}"
                            );
                            let mut variant =
                                whole_block(&model, &format!("minecraft:iron_trapdoor[{props}]"))
                                    .with_properties(props);
                            (variant.x, variant.y) = if open && half == "top" {
                                (180, (y + 180) % 360)
                            } else {
                                (0, y)
                            };
                            variants.push(variant);
                        }
                    }
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (&trapdoor, &format!("{name} Trapdoor")),
            &variants,
            None,
            Material {
                template: if wood == "pewen" {
                    "minecraft:cherry_trapdoor"
                } else {
                    "minecraft:oak_trapdoor"
                },
                hardness: 3.0,
                blast_resistance: 3.0,
                map_color: Some(color),
                ..material
            },
        )?;
        content.set_block_entityless(registry, &trapdoor_id)?;
        defaults.set(registry, &trapdoor_id, &fuel)?;
    }
    Ok(())
}
