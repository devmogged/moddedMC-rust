use moddedmc_api::{
    RegistrationError, Registry, block_physics::BlockPhysics, content::Content, items,
};

use crate::galena::{Material, register_block, whole_block};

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
        "components": {"minecraft:cooking_fuel": {"burn_time": 200i32}},
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, label, template) in [
        ("pewen_door", "Pewen Door", "minecraft:cherry_door"),
        ("thornwood_door", "Thornwood Door", "minecraft:oak_door"),
    ] {
        let mut variants = Vec::with_capacity(64);
        for (facing, rotation) in [("north", 270), ("east", 0), ("south", 90), ("west", 180)] {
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
                            let props = format!(
                                "facing={facing},half={half},hinge={hinge},open={open},powered={powered}"
                            );
                            let mut variant = whole_block(&model, &format!("{template}[{props}]"))
                                .with_properties(props);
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
        defaults.set(registry, &id, &fuel)?;
    }
    Ok(())
}
