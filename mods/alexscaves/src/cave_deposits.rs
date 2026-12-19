use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_physics::BlockPhysics,
    content::{Content, placement},
    items,
};

use crate::{
    CONTENT,
    galena::{Material, register_block, whole_block},
};

const LAYER: &str = "alexscaves:guano_layer";
const GUANO: Material = Material {
    template: "minecraft:snow",
    hardness: 0.3,
    blast_resistance: 0.3,
    map_color: Some("color_brown"),
    sound_from: "minecraft:frogspawn",
    tool_required: false,
};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, label, material, height) in [
        ("guano_block", "Guano Block", GUANO, 0.875),
        (
            "muck",
            "Muck",
            Material {
                template: "minecraft:sand",
                hardness: 0.5,
                blast_resistance: 0.5,
                map_color: Some("color_light_gray"),
                ..GUANO
            },
            0.8125,
        ),
    ] {
        let id = format!("alexscaves:{path}");
        register_block(
            content,
            physics,
            registry,
            (path, label),
            &[whole_block(path, "minecraft:sand")],
            None,
            material,
        )?;
        content.set_block_entityless(registry, &id)?;
        let outline = CollisionBox {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let collision = CollisionBox {
            max: [1.0, height, 1.0],
            ..outline
        };
        if id == crate::muck::ID {
            crate::muck::register(content, registry)?;
        } else {
            content.set_state_shapes(registry, &id, &[collision], &[outline], None)?;
        }
        physics.set_falling(registry, &id)?;
    }

    let layers = (1..=8)
        .map(|layers| {
            let properties = format!("layers={layers}");
            let model = if layers == 8 {
                "guano_block".to_owned()
            } else {
                format!("guano_layer_height{}", layers * 2)
            };
            whole_block(&model, &format!("minecraft:snow[{properties}]"))
                .with_properties(properties)
        })
        .collect::<Vec<_>>();
    register_block(
        content,
        physics,
        registry,
        ("guano_layer", "Guano Layer"),
        &layers,
        None,
        GUANO,
    )?;
    content.set_block_entityless(registry, LAYER)?;
    physics.set_falling(registry, LAYER)?;
    placement.set(
        registry,
        LAYER,
        crate::native_place,
        crate::can_replace,
        false,
    )?;

    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name) in [
        ("guardian_pottery_sherd", "Guardian Pottery Sherd"),
        ("hero_pottery_sherd", "Hero Pottery Sherd"),
    ] {
        crate::static_materials::register_item(defaults, registry, path, name, fastnbt::nbt!({}))?;
    }
    Ok(())
}

fn layers(content: Content, state: u32) -> Option<u8> {
    let identifier = content.describe_state(state)?;
    identifier
        .strip_prefix("alexscaves:guano_layer[layers=")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    layers(content, context.hit.default_state)?;
    let count = layers(content, context.hit.existing_state).map_or(1, |layers| (layers + 1).min(8));
    content.state(&format!("{LAYER}[layers={count}]"))
}

pub(crate) fn can_replace(context: &placement::Context<'_>) -> bool {
    context.hit.replacing_same
        && CONTENT
            .get()
            .and_then(|content| layers(*content, context.hit.existing_state))
            .is_some_and(|layers| layers < 8)
}
