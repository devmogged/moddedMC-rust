use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, placement},
    items,
};

use crate::{
    CONTENT,
    galena::{Material, Variant, register_block, whole_block},
};

const VENTS: [(&str, &str, u8); 3] = [
    ("geothermal_vent", "Geothermal Vent", 16),
    ("geothermal_vent_medium", "Medium Geothermal Vent", 12),
    ("geothermal_vent_thin", "Thin Geothermal Vent", 8),
];
const MAGMA: Material = Material {
    template: "minecraft:magma_block",
    hardness: 0.5,
    blast_resistance: 0.5,
    map_color: Some("nether"),
    sound_from: "minecraft:basalt",
    tool_required: true,
};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let mut strata = Vec::new();
    for active in [false, true] {
        for permanent in [false, true] {
            let model = if active {
                "primal_magma_active"
            } else {
                "primal_magma"
            };
            strata.push(
                whole_block(model, MAGMA.template)
                    .with_properties(format!("active={active},permanent={permanent}")),
            );
        }
    }
    let fissures: [Variant; 5] = std::array::from_fn(|height| {
        whole_block("primal_magma_active", MAGMA.template)
            .with_properties(format!("regen_height={height}"))
    });
    for (path, name, variants, material, emission) in [
        ("primal_magma", "Primal Magma", strata.as_slice(), MAGMA, 5),
        (
            "fissure_primal_magma",
            "Fissure Primal Magma",
            fissures.as_slice(),
            MAGMA,
            5,
        ),
        (
            "volcanic_core",
            "Volcanic Core",
            &[whole_block("volcanic_core", MAGMA.template)],
            Material {
                hardness: 55.0,
                blast_resistance: 1200.0,
                map_color: Some("color_red"),
                ..MAGMA
            },
            8,
        ),
        (
            "amber_monolith",
            "Amber Monolith",
            &[whole_block("amber_monolith", "minecraft:glass")],
            Material {
                template: "minecraft:glass",
                hardness: 3.0,
                blast_resistance: 12.0,
                map_color: Some("color_orange"),
                sound_from: "minecraft:amethyst_block",
                tool_required: true,
            },
            5,
        ),
        (
            "acidic_radrock",
            "Acidic Radrock",
            &[whole_block("acidic_radrock", "minecraft:stone")],
            Material {
                template: "minecraft:stone",
                hardness: 2.5,
                blast_resistance: 7.0,
                map_color: Some("color_light_green"),
                sound_from: "minecraft:tuff",
                tool_required: true,
            },
            0,
        ),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            variants,
            None,
            material,
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
        if emission > 0 {
            for variant in variants {
                let selector = if variant.properties.is_empty() {
                    id.clone()
                } else {
                    format!("{id}[{}]", variant.properties)
                };
                light.set_emission(registry, &selector, emission)?;
            }
        }
    }
    content.set_block_itemless(registry, "alexscaves:fissure_primal_magma", None)?;
    content.set_glass_render(registry, "alexscaves:amber_monolith", true)?;
    let volcanic_item = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:rarity": "uncommon",
            "minecraft:damage_resistant": {"types":"#minecraft:is_fire"},
        },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.set(registry, "alexscaves:volcanic_core", &volcanic_item)?;
    register_vents(content, physics, registry)
}

fn register_vents(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, label, width) in VENTS {
        let thin = width != 16;
        let mut variants = Vec::with_capacity(if thin { 16 } else { 8 });
        for smoke in 0..4 {
            for particles in [true, false] {
                let properties = format!("smoke_type={smoke},spawning_particles={particles}");
                if thin {
                    for wet in [false, true] {
                        variants.push(
                            whole_block(
                                path,
                                &format!("minecraft:cobblestone_wall[waterlogged={wet}]"),
                            )
                            .with_properties(format!("{properties},waterlogged={wet}")),
                        );
                    }
                } else {
                    variants.push(whole_block(path, "minecraft:tuff").with_properties(properties));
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
                template: "minecraft:tuff",
                hardness: 2.0,
                blast_resistance: 5.0,
                map_color: Some("stone"),
                sound_from: "minecraft:tuff",
                tool_required: true,
            },
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
        if !thin {
            continue;
        }
        placement.set(registry, &id, crate::native_place, crate::can_replace, true)?;
        let edge = f64::from(16 - width) / 32.0;
        let shape = CollisionBox {
            min: [edge, 0.0, edge],
            max: [1.0 - edge, 1.0, 1.0 - edge],
        };
        for variant in variants {
            let selector = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &selector, &[shape], &[shape], None)?;
            placement.set_water_fill(registry, &selector, true)?;
            physics.set_state_predicates(
                registry,
                &selector,
                StatePredicates {
                    piston: Some(PistonReaction::Destroy),
                    ..StatePredicates::default()
                },
            )?;
        }
    }
    Ok(())
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let state = content.describe_state(context.hit.default_state)?;
    let (id, _) = state.split_once('[')?;
    if !matches!(
        id,
        "alexscaves:geothermal_vent_medium" | "alexscaves:geothermal_vent_thin"
    ) {
        return None;
    }
    content.state(&format!(
        "{id}[smoke_type=0,spawning_particles=true,waterlogged={}]",
        context.hit.water_source
    ))
}
