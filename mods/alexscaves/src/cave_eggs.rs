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

const EGGS: &[(&str, &str, u8, u8, bool)] = &[
    ("subterranodon_egg", "Subterranodon Egg", 8, 9, true),
    ("vallumraptor_egg", "Vallumraptor Egg", 8, 9, true),
    ("grottoceratops_egg", "Grottoceratops Egg", 8, 10, false),
    ("tremorsaurus_egg", "Tremorsaurus Egg", 10, 16, false),
    ("relicheirus_egg", "Relicheirus Egg", 14, 16, false),
    ("atlatitan_egg", "Atlatitan Egg", 16, 16, false),
    ("tremorzilla_egg", "Tremorzilla Egg", 10, 16, false),
];

fn properties(count: u8, hatch: u8, needs_player: bool, multiple: bool) -> String {
    if multiple {
        format!("eggs={count},hatch={hatch},needs_player={needs_player}")
    } else {
        format!("hatch={hatch},needs_player={needs_player}")
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(path, label, width, height, multiple) in EGGS {
        let mut variants = Vec::new();
        let mut shapes = Vec::new();
        let tremorzilla = path == "tremorzilla_egg";
        let id = format!("alexscaves:{path}");
        let template = "minecraft:turtle_egg";
        for count in 1..=if multiple { 4 } else { 1 } {
            let (width, height) = if count > 1 { (14, 7) } else { (width, height) };
            let edge = f64::from(16 - width) / 32.0;
            let shape = CollisionBox {
                min: [edge, 0.0, edge],
                max: [1.0 - edge, f64::from(height) / 16.0, 1.0 - edge],
            };
            for hatch in 0..=2 {
                let suffix = if hatch > 0 && !tremorzilla {
                    "_cracked"
                } else {
                    ""
                };
                let model = if multiple {
                    format!("{path}_{count}{suffix}")
                } else {
                    format!("{path}{suffix}")
                };
                for needs_player in [false, true] {
                    variants.push(
                        whole_block(&model, &format!("{template}[eggs={count},hatch={hatch}]"))
                            .with_properties(properties(count, hatch, needs_player, multiple)),
                    );
                    shapes.push(shape);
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
                hardness: if tremorzilla { 2.0 } else { 0.5 },
                blast_resistance: if tremorzilla { 5000.0 } else { 0.5 },
                map_color: Some(if tremorzilla {
                    "color_light_green"
                } else {
                    "terracotta_white"
                }),
                sound_from: "minecraft:iron_block",
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        if multiple {
            placement.set(
                registry,
                &id,
                crate::native_place,
                crate::can_replace,
                false,
            )?;
        }
        for (variant, shape) in variants.iter().zip(shapes) {
            content.set_state_shapes(
                registry,
                &format!("{id}[{}]", variant.properties),
                &[shape],
                &[shape],
                None,
            )?;
        }
        if tremorzilla {
            let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:custom_name": {"text": "Tremorzilla Egg", "color": "green", "italic": 0i8},
                    "minecraft:damage_resistant": {"types": "#minecraft:is_fire"},
                },
            })).map_err(|_| RegistrationError::InvalidDefinition)?;
            items::require_block_defaults()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set(registry, &id, &bytes)?;
        }
    }
    Ok(())
}

fn multiple(state: u32) -> Option<(String, u8, u8, bool)> {
    let described = CONTENT.get()?.describe_state(state)?;
    let (id, properties) = described.strip_suffix(']')?.split_once('[')?;
    if !matches!(
        id,
        "alexscaves:subterranodon_egg" | "alexscaves:vallumraptor_egg"
    ) {
        return None;
    }
    let mut values = properties.split(',');
    let count = values.next()?.strip_prefix("eggs=")?.parse().ok()?;
    let hatch = values.next()?.strip_prefix("hatch=")?.parse().ok()?;
    let needs_player = values.next()?.strip_prefix("needs_player=")?.parse().ok()?;
    Some((id.to_owned(), count, hatch, needs_player))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (id, ..) = multiple(context.hit.default_state)?;
    if context.hit.replacing_same
        && let Some((_, count, hatch, needs_player)) = multiple(context.hit.existing_state)
    {
        CONTENT.get()?.state(&format!(
            "{id}[{}]",
            properties((count + 1).min(4), hatch, needs_player, true)
        ))
    } else {
        Some(context.hit.default_state)
    }
}

pub(crate) fn can_replace(context: &placement::Context<'_>) -> bool {
    context.hit.replacing_same
        && !context.hit.sneak
        && multiple(context.hit.existing_state).is_some_and(|(_, count, ..)| count < 4)
        && multiple(context.hit.default_state).is_some()
}
