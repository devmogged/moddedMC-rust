use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Content, VanillaDoorSelectors},
};

use crate::galena::{Material, register_block, whole_block};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (path, label, template) in [
        ("pewen_door", "Pewen Door", "minecraft:cherry_door"),
        ("thornwood_door", "Thornwood Door", "minecraft:oak_door"),
    ] {
        let mut variants = Vec::with_capacity(64);
        for (facing, rotation) in [270, 0, 90, 180].into_iter().enumerate() {
            for (half, height) in [("lower", "bottom"), ("upper", "top")] {
                for hinge in ["left", "right"] {
                    for open in [false, true] {
                        let opening = if open { "_open" } else { "" };
                        let model = format!("{path}_{height}_{hinge}{opening}");
                        let rotation = (rotation
                            + if open {
                                if hinge == "left" { 90 } else { 270 }
                            } else {
                                0
                            })
                            % 360;
                        for powered in [false, true] {
                            let selectors = VanillaDoorSelectors::for_state(
                                facing,
                                half == "upper",
                                hinge == "right",
                                open,
                                powered,
                            );
                            let physical = match template {
                                "minecraft:cherry_door" => selectors.cherry_physical,
                                "minecraft:oak_door" => selectors.oak_physical,
                                _ => return Err(RegistrationError::InvalidDefinition),
                            };
                            let mut variant = whole_block(&model, physical)
                                .with_properties(selectors.properties.to_owned());
                            variant.y = rotation;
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
            (path, label),
            &variants,
            None,
            Material {
                template,
                hardness: 3.0,
                blast_resistance: 3.0,
                map_color: Some("wood"),
                sound_from: template,
                tool_required: false,
            },
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
    }
    Ok(())
}
