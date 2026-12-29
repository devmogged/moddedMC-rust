use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, SOUND_PLAYERS, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension, placement},
    effects, fluid_world,
    interaction::{self, InteractionExtension, PreUseRay},
    items, loaded_volume, tags,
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
        if !matches!(
            id.as_str(),
            crate::volcanic_core::CORE | crate::amber_monolith::ID
        ) {
            content.set_block_entityless(registry, &id)?;
        }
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
    let interaction = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction
        .require_extension(InteractionExtension::UseRayExchange)
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction.on_pre_use_ray(registry, |ray| {
        bottle_radon(ray) || crate::marine_snow::pre_use(ray)
    })?;
    register_vents(content, physics, registry)
}

fn bottle_radon(ray: &PreUseRay<'_>) -> bool {
    let (Some(&content), Some((pos, _))) = (CONTENT.get(), ray.block) else {
        return false;
    };
    // Bottling is an inventory exchange, not a block edit. Occupied secondary
    // use bypasses the released vent; the native exchange still admits the ray.
    if ray.sneaking || ray.stack_nbt.is_empty() {
        return false;
    }
    let mut state = [UNLOADED_STATE];
    if !ray.world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
        return false;
    }
    let Some(selector) = content.describe_state(state[0]) else {
        return false;
    };
    let Some((_, properties)) = vent_properties(&selector) else {
        return false;
    };
    if property(properties, "smoke_type") != Some("3")
        || property(properties, "spawning_particles") != Some("true")
    {
        return false;
    }
    let Ok(stack) =
        fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(ray.stack_nbt)
    else {
        return false;
    };
    if !matches!(stack.get("id"), Some(fastnbt::Value::String(id)) if id == "minecraft:glass_bottle")
    {
        return false;
    }
    let Ok(result) = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "alexscaves:radon_bottle",
        "count": 1i32,
    })) else {
        return false;
    };
    // The release attempts inventory insertion before shrinking the bottle.
    // The host performs that order with the exact wire hand and clicked state.
    if !ray.exchange(pos, state[0], &result) {
        return false;
    }
    if let (Ok(effects), Some(actor)) = (effects::require(), ray.player.view()) {
        effects.play_sound(
            ray.world,
            actor.position,
            "minecraft:item.bottle.fill",
            SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
    true
}

fn register_vents(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    content
        .require_extension(WorldExtension::BlockSolid)
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let ticks = block_ticks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    ticks
        .require_neighbor()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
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
        ticks.register::<Vent>(registry, &id)?;
        // Retain the thin variants' existing waterlogged-neighbor scheduling.
        placement.set(registry, &id, crate::native_place, crate::can_replace, thin)?;
        if !thin {
            continue;
        }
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
    let (id, _) = vent_properties(&state)?;
    let wet = (id != "alexscaves:geothermal_vent").then_some(context.hit.water_source);
    vent_state(content, context.world, context.hit.position, id, wet)
}

struct Vent;

impl ScheduledBlock for Vent {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(update_vent);
    fn tick(_: World<'_>, _: Pos, _: u32) {}
}

fn update_vent(world: World<'_>, pos: Pos, expected: u32) {
    let (Some(&content), Ok(cells)) = (CONTENT.get(), loaded_volume::require_cell_replace()) else {
        return;
    };
    let Some(state) = content.describe_state(expected) else {
        return;
    };
    let Some((id, properties)) = vent_properties(&state) else {
        return;
    };
    let wet = property(properties, "waterlogged").map(|value| value == "true");
    if let Some(next) = vent_state(content, world, pos, id, wet)
        && next != expected
    {
        cells.replace_state(world, pos, expected, next);
    }
}

fn vent_properties(state: &str) -> Option<(&str, &str)> {
    let (id, properties) = state.split_once('[')?;
    matches!(
        id,
        "alexscaves:geothermal_vent"
            | "alexscaves:geothermal_vent_medium"
            | "alexscaves:geothermal_vent_thin"
    )
    .then_some((id, properties.strip_suffix(']')?))
}

fn property<'a>(properties: &'a str, name: &str) -> Option<&'a str> {
    properties
        .split(',')
        .filter_map(|entry| entry.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
}

// Both the released vanilla blocksMotion and current owner's blocks_movement
// predicate use legacy isSolid, except for cobweb and bamboo sapling. Air and
// the two ordinary vanilla liquids are explicitly open. Do not derive this
// predicate from collision shapes, occlusion, or fluid presence.
fn vanilla_cap_open(cap: &str, solid: Option<bool>) -> Option<bool> {
    if matches!(
        cap,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:cobweb"
            | "minecraft:bamboo_sapling"
    ) {
        Some(true)
    } else {
        solid.map(|solid| !solid)
    }
}

fn vent_state(
    content: Content,
    world: World<'_>,
    pos: Pos,
    id: &str,
    wet: Option<bool>,
) -> Option<u32> {
    let [below, above] = [
        Pos {
            y: pos.y.checked_sub(1)?,
            ..pos
        },
        Pos {
            y: pos.y.checked_add(1)?,
            ..pos
        },
    ];
    let mut states = [UNLOADED_STATE; 2];
    if !world.read(&[below, above], &mut states) || states.contains(&UNLOADED_STATE) {
        return None;
    }
    let below_state = content.describe_state(states[0])?;
    let above_state = content.describe_state(states[1])?;
    let inherited = vent_properties(&below_state)
        .and_then(|(_, properties)| property(properties, "smoke_type"))
        .and_then(|value| value.parse::<u8>().ok());
    let smoke = inherited.unwrap_or_else(|| {
        let Some(fluid) = world.fluid_id(below) else {
            return 0;
        };
        if matches!(
            fluid.as_str(),
            "alexscaves:acid" | "alexscaves:acid_flowing"
        ) {
            return 3;
        }
        let Ok(tags) = tags::require() else { return 0 };
        if tags.contains("fluid", "minecraft:water", &fluid) {
            1
        } else if tags.contains("fluid", "minecraft:lava", &fluid) {
            2
        } else {
            0
        }
    });
    let cap = above_state
        .split_once('[')
        .map_or(above_state.as_str(), |(id, _)| id);
    let open = if cap.starts_with("minecraft:") {
        // The current Host reads the actual generated legacy solid flag,
        // not a per-state premerge asset fragment. An unavailable solidity
        // read refuses this new classification; it does not alter prior state.
        vanilla_cap_open(cap, world.block_solid(above))?
    } else if vent_properties(&above_state).is_some() {
        // All three released vent shapes have a full block of vertical
        // extent and their legacy solid predicate blocks the vent below.
        false
    } else {
        // Preserve the existing registered-fluid block and waterlogged-cap
        // distinction. A dry logical nonfluid cap now uses the authoritative
        // loaded material predicate, not the old assumption that every logical
        // nonfluid block blocks motion. Refuse an unavailable or changed cell.
        let registered_fluid = world.fluid_id(above).is_some_and(|fluid| {
            fluid_world::require_placement()
                .ok()
                .and_then(|registry| registry.definition(&fluid))
                .is_some_and(|info| info.block == cap)
        });
        if registered_fluid {
            true
        } else {
            let cell = fluid_world::require().ok()?.inspect(world, above)?;
            if cell.state != states[1] {
                return None;
            }
            cell.fluid.is_none() && !cell.liquid_block && !cell.blocks_motion
        }
    };
    let waterlogged = wet.map_or_else(String::new, |wet| format!(",waterlogged={wet}"));
    content.state(&format!(
        "{id}[smoke_type={smoke},spawning_particles={open}{waterlogged}]"
    ))
}

#[cfg(test)]
mod vent_tests {
    use super::vanilla_cap_open;

    #[test]
    fn released_known_vanilla_vent_caps_do_not_confuse_solid_with_air() {
        assert_eq!(vanilla_cap_open("minecraft:torch", Some(false)), Some(true));
        assert_eq!(
            vanilla_cap_open("minecraft:smooth_stone", Some(true)),
            Some(false)
        );
        assert_eq!(vanilla_cap_open("minecraft:water", Some(false)), Some(true));
        assert_eq!(vanilla_cap_open("minecraft:lava", Some(false)), Some(true));
        assert_eq!(vanilla_cap_open("minecraft:cobweb", Some(true)), Some(true));
        assert_eq!(
            vanilla_cap_open("minecraft:bamboo_sapling", Some(true)),
            Some(true)
        );
        assert_eq!(vanilla_cap_open("minecraft:air", None), Some(true));
        assert_eq!(vanilla_cap_open("minecraft:stone", None), None);
    }
}
