//! WoodSetHandler log and bark blocks for the three Quark woodsets.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire, block_physics::BlockPhysics,
    content::Content,
};

use crate::{BlockSpec, module_enabled, register_pillar, vertical_planks};

#[derive(Clone, Copy)]
struct Log {
    id: &'static str,
    name: &'static str,
}

struct WoodSet {
    module: &'static str,
    top: &'static str,
    bark: &'static str,
    // Each pair lists its original block followed by the stripped block.
    logs: [Log; 2],
    wood: [Log; 2],
}

const WOODS: [WoodSet; 3] = [
    WoodSet {
        module: "ancient-wood.json",
        top: "terracotta_white",
        bark: "terracotta_white",
        logs: [
            Log {
                id: "quark:ancient_log",
                name: "Ashen Log",
            },
            Log {
                id: "quark:stripped_ancient_log",
                name: "Stripped Ashen Log",
            },
        ],
        wood: [
            Log {
                id: "quark:ancient_wood",
                name: "Ashen Wood",
            },
            Log {
                id: "quark:stripped_ancient_wood",
                name: "Stripped Ashen Wood",
            },
        ],
    },
    WoodSet {
        module: "azalea-wood.json",
        top: "color_light_green",
        bark: "color_brown",
        logs: [
            Log {
                id: "quark:azalea_log",
                name: "Azalea Log",
            },
            Log {
                id: "quark:stripped_azalea_log",
                name: "Stripped Azalea Log",
            },
        ],
        wood: [
            Log {
                id: "quark:azalea_wood",
                name: "Azalea Wood",
            },
            Log {
                id: "quark:stripped_azalea_wood",
                name: "Stripped Azalea Wood",
            },
        ],
    },
    WoodSet {
        module: "blossom-trees.json",
        top: "color_red",
        bark: "color_brown",
        logs: [
            Log {
                id: "quark:blossom_log",
                name: "Trumpet Log",
            },
            Log {
                id: "quark:stripped_blossom_log",
                name: "Stripped Trumpet Log",
            },
        ],
        wood: [
            Log {
                id: "quark:blossom_wood",
                name: "Trumpet Wood",
            },
            Log {
                id: "quark:stripped_blossom_wood",
                name: "Stripped Trumpet Wood",
            },
        ],
    },
];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_block_entityless()?;
    content.require_state_map_color()?;
    content.require_axe_stripping()
}

pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    WOODS
        .into_iter()
        .flat_map(|wood| wood.logs.into_iter().chain(wood.wood))
        .map(|log| log.id)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for wood in WOODS {
        if !module_enabled(wood.module) {
            continue;
        }
        let [log, stripped_log] = wood.logs;
        let [bark, stripped_bark] = wood.wood;
        for (block, map_color) in [
            (log, wood.top),
            (stripped_log, wood.top),
            (bark, wood.bark),
            (stripped_bark, wood.top),
        ] {
            register_pillar(
                content,
                physics,
                registry,
                &BlockSpec {
                    path: block.id.trim_start_matches("quark:"),
                    display_name: block.name,
                    physical: "minecraft:oak_log",
                    material_template: "minecraft:oak_log",
                    sound_from: "minecraft:oak_log",
                    map_color,
                    hardness: 2.0,
                    blast_resistance: 2.0,
                    tool_required: false,
                    pillar: true,
                },
            )?;
            content.set_block_entityless(registry, block.id)?;
            // OldMaterials.wood() enables lava ignition. ZetaPillarBlock supplies no fire odds.
            fire.set(registry, block.id, 0, 0, true, false)?;
            vertical_planks::wood_fuel(registry, block.id, 300)?;
        }
        if wood.top != wood.bark {
            for axis in ["x", "z"] {
                content.set_state_map_color(
                    registry,
                    &format!("{}[axis={axis}]", log.id),
                    wood.bark,
                )?;
            }
        }
        content.set_axe_stripped(registry, log.id, stripped_log.id)?;
        content.set_axe_stripped(registry, bark.id, stripped_bark.id)?;
    }
    Ok(())
}
