//! Released block states for the remaining building, automation and world blocks.
use moddedmc_api::{
    RegistrationError, Registry,
    abi::{CollisionBox, CollisionContext},
    block_fire, block_light,
    block_physics::{BlockPhysics, StatePredicates},
    content::{Block, BlockMaterial, Content, State},
    resources,
};

use crate::{
    IDENTITY, grate::ID as GRATE, gravisand::ID as GRAVISAND, module_enabled,
    monster_box::ID as MONSTER_BOX, rope::ID as ROPE, trough::ID as TROUGH,
};

const WATCHER: &str = "quark:ender_watcher";
const TROUGH_OUTLINE: [CollisionBox; 1] = [shape([0, 0, 0], [16, 8, 16])];

const ANIMAL_BARRIER: CollisionBox = shape([0, 0, 0], [16, 24, 16]);

unsafe extern "C" fn trough_collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends the context, world and actor for this callback.
    let Some((_, actor)) = (unsafe { context.as_ref().and_then(|c| c.world_and_entity()) }) else {
        return usize::MAX;
    };
    if actor.is_animal() != Some(true) || capacity == 0 || out.is_null() {
        return usize::MAX;
    }
    // SAFETY: the host supplied at least one writable box.
    unsafe { out.write(ANIMAL_BARRIER) };
    1
}

const fn shape(min: [u8; 3], max: [u8; 3]) -> CollisionBox {
    CollisionBox {
        min: [
            min[0] as f64 / 16.0,
            min[1] as f64 / 16.0,
            min[2] as f64 / 16.0,
        ],
        max: [
            max[0] as f64 / 16.0,
            max[1] as f64 / 16.0,
            max[2] as f64 / 16.0,
        ],
    }
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, label, config, template, sound, color, hardness, blast) in [
        (
            GRATE,
            "Grate",
            "grate.json",
            "minecraft:iron_block",
            "minecraft:iron_block",
            "none",
            5.0,
            10.0,
        ),
        (
            ROPE,
            "Rope",
            "rope.json",
            "minecraft:brown_wool",
            "minecraft:brown_wool",
            "color_brown",
            0.5,
            0.5,
        ),
        (
            TROUGH,
            "Feeding Trough",
            "feeding-trough.json",
            "minecraft:oak_planks",
            "minecraft:oak_planks",
            "wood",
            0.6,
            0.6,
        ),
        (
            WATCHER,
            "Ender Watcher",
            "ender-watcher.json",
            "minecraft:iron_block",
            "minecraft:iron_block",
            "color_green",
            3.0,
            10.0,
        ),
        (
            GRAVISAND,
            "Gravisand",
            "gravisand.json",
            "minecraft:sand",
            "minecraft:sand",
            "sand",
            0.5,
            0.5,
        ),
        (
            MONSTER_BOX,
            "Monster Box",
            "monster-box.json",
            "minecraft:iron_block",
            "minecraft:iron_block",
            "metal",
            25.0,
            25.0,
        ),
    ] {
        if !module_enabled(config)
            || (id == ROPE && resources.packaged_mod_present("supplementaries") == Some(true))
        {
            resources.disable_pack_item(reg, id)?;
            continue;
        }
        let path = id
            .strip_prefix("quark:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let model = format!("quark:block/{path}");
        let watcher_properties = [false, true].map(|watched| {
            (0..=15)
                .map(|power| format!("power={power},watched={watched}"))
                .collect::<Vec<_>>()
        });
        let states = match id {
            GRATE => [
                (
                    "lavalogged=false,waterlogged=false",
                    "minecraft:iron_chain[axis=x,waterlogged=false]",
                ),
                (
                    "lavalogged=false,waterlogged=true",
                    "minecraft:iron_chain[axis=x,waterlogged=true]",
                ),
                (
                    "lavalogged=true,waterlogged=false",
                    "minecraft:iron_chain[axis=x,waterlogged=false]",
                ),
                (
                    "lavalogged=true,waterlogged=true",
                    "minecraft:iron_chain[axis=x,waterlogged=true]",
                ),
            ]
            .map(|(properties, physical)| state(properties, physical, &model))
            .into(),
            ROPE => [false, true]
                .map(|waterlogged| {
                    if waterlogged {
                        state(
                            "waterlogged=true",
                            "minecraft:iron_chain[axis=y,waterlogged=true]",
                            &model,
                        )
                    } else {
                        state(
                            "waterlogged=false",
                            "minecraft:iron_chain[axis=y,waterlogged=false]",
                            &model,
                        )
                    }
                })
                .into(),
            TROUGH => vec![
                state(
                    "full=false",
                    "minecraft:oak_slab[type=bottom,waterlogged=false]",
                    "quark:block/trough_empty",
                ),
                state(
                    "full=true",
                    "minecraft:oak_slab[type=bottom,waterlogged=false]",
                    "quark:block/trough_full",
                ),
            ],
            WATCHER => watcher_properties
                .iter()
                .zip(["quark:block/ender_watcher", "quark:block/ender_watcher_on"])
                .flat_map(|(properties, model)| {
                    properties
                        .iter()
                        .map(move |props| state(props, template, model))
                })
                .collect(),
            _ => vec![state("", template, &model)],
        };
        let entity = if matches!(id, WATCHER | TROUGH | MONSTER_BOX) {
            id
        } else {
            ""
        };
        content.add_block(
            reg,
            &Block {
                id,
                display_name: label,
                entity,
                item_model: &format!("quark:item/{path}"),
                states: &states,
            },
            matches!(id, ROPE | GRATE).then_some(crate::place_block),
        )?;
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template,
                hardness: None,
                map_color: Some(color),
            },
        )?;
        physics.set(reg, id, hardness, blast, false, sound)?;
        match id {
            GRATE => {
                for variant in &states {
                    let selector = format!("{id}[{}]", variant.properties);
                    let top = [shape([0, 15, 0], [16, 16, 16])];
                    content.set_state_shapes(
                        reg,
                        &selector,
                        &top,
                        &top,
                        Some(crate::grate::collision),
                    )?;
                    content.set_collision_envelope(
                        reg,
                        &selector,
                        &shape([0, 15, 0], [16, 32, 16]),
                    )?;
                    moddedmc_api::content::placement::require()
                        .map_err(|_| RegistrationError::InvalidDefinition)?
                        .set_water_fill(
                            reg,
                            &selector,
                            variant.properties == "lavalogged=false,waterlogged=false",
                        )?;
                    if variant.properties.starts_with("lavalogged=true,") {
                        light.set_emission(reg, &selector, 15)?;
                    }
                }
            }
            ROPE => {
                content.set_block_entityless(reg, id)?;
                crate::rope::register(reg)?;
                fire.set(reg, id, 60, 30, true, false)?;
                for variant in &states {
                    let outline = [shape([6, 0, 6], [10, 16, 10])];
                    content.set_state_shapes(
                        reg,
                        &format!("{id}[{}]", variant.properties),
                        &[],
                        &outline,
                        None,
                    )?;
                }
            }
            TROUGH => {
                crate::trough::register(reg)?;
                fire.set(reg, id, 0, 0, true, false)?;
                // Food changes the model. Non-animals always collide with the empty bowl.
                let bottom = 2;
                for full in [false, true] {
                    let collision = [
                        shape([0, 0, 0], [16, bottom, 16]),
                        shape([0, bottom, 0], [16, 8, 2]),
                        shape([0, bottom, 14], [16, 8, 16]),
                        shape([0, bottom, 2], [2, 8, 14]),
                        shape([14, bottom, 2], [16, 8, 14]),
                    ];
                    let selector = format!("{id}[full={full}]");
                    content.set_state_shapes(
                        reg,
                        &selector,
                        &collision,
                        &TROUGH_OUTLINE,
                        Some(trough_collision),
                    )?;
                    content.set_collision_envelope(reg, &selector, &ANIMAL_BARRIER)?;
                }
            }
            MONSTER_BOX => {
                let cube = [shape([0, 0, 0], [16, 16, 16])];
                content.set_state_shapes(reg, id, &cube, &cube, None)?;
                physics.set_state_predicates(
                    reg,
                    id,
                    StatePredicates {
                        solid_render: Some(false),
                        can_occlude: Some(false),
                        ..StatePredicates::default()
                    },
                )?;
            }
            _ => (),
        }
    }
    Ok(())
}
