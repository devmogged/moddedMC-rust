//! Vanilla-derived families from MoreStoneVariantsModule (Quark 4.1-489).
//! Zeta's variants copy the brick's properties and inherit vanilla shape behavior.

use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    RegistrationError, Registry,
    abi::ContentModelPositionNoiseTint,
    block_fire,
    block_physics::BlockPhysics,
    content::{Block, Content, State},
    items, resources, villager_trades,
};

use crate::{
    BlockSpec, IDENTITY, configure_block, module_enabled, place_block, register_pillar,
    register_solid,
};

pub(crate) const PILLAR_IDS: [&str; 12] = [
    "quark:granite_pillar",
    "quark:diorite_pillar",
    "quark:andesite_pillar",
    "quark:calcite_pillar",
    "quark:dripstone_pillar",
    "quark:limestone_pillar",
    "quark:jasper_pillar",
    "quark:shale_pillar",
    "quark:iron_pillar",
    "quark:mud_pillar",
    "quark:midori_pillar",
    "quark:myalite_pillar",
];

const MYALITE: (BlockSpec, BlockSpec, &str) = (
    stone("myalite", "Myalite", "color_purple", false),
    stone(
        "polished_myalite",
        "Polished Myalite",
        "color_purple",
        false,
    ),
    "quark:block/myalite",
);

const MYALITE_BRICKS: Family = Family {
    name: "Myalite",
    bricks: stone("myalite_bricks", "Myalite Bricks", "color_purple", false),
    chiseled: stone(
        "chiseled_myalite_bricks",
        "Chiseled Myalite Bricks",
        "color_purple",
        false,
    ),
    pillar: stone("myalite_pillar", "Myalite Pillar", "color_purple", true),
};

const WOOD_PLANKS: [(&str, &str, BlockSpec, &str, &str); 3] = [
    (
        "ancient-wood.json",
        "ancient",
        wood_planks("ancient_planks", "Ashen Planks", "terracotta_white"),
        "vertical_ancient_planks",
        "Vertical Ashen Planks",
    ),
    (
        "azalea-wood.json",
        "azalea",
        wood_planks("azalea_planks", "Azalea Planks", "color_light_green"),
        "vertical_azalea_planks",
        "Vertical Azalea Planks",
    ),
    (
        "blossom-trees.json",
        "blossom",
        wood_planks("blossom_planks", "Trumpet Planks", "color_red"),
        "vertical_blossom_planks",
        "Vertical Trumpet Planks",
    ),
];

const fn wood_planks(
    path: &'static str,
    display_name: &'static str,
    map_color: &'static str,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: "minecraft:oak_planks",
        material_template: "minecraft:oak_planks",
        sound_from: "minecraft:oak_planks",
        map_color,
        hardness: 2.0,
        blast_resistance: 3.0,
        tool_required: false,
        pillar: false,
    }
}

pub(crate) fn tint_myalite(
    content: Content,
    registry: &mut Registry<'_>,
    id: &str,
) -> Result<(), RegistrationError> {
    content.set_model_position_noise_tint(
        registry,
        id,
        0,
        &ContentModelPositionNoiseTint {
            seed: 4_543_543,
            octave_count: 9,
            octaves: [-4, -3, -2, -1, 0, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0],
            position_scale: 0.15,
            domain_warp: 2.0,
            vertical_phase: std::f32::consts::FRAC_PI_4,
            hue_scale: 0.15,
            hue_offset: -0.25,
            saturation: 0.7,
            brightness: 0.8,
            item_fallback: 1,
            item_rgb: 0x72_3d_cc,
        },
    )
}

struct Family {
    name: &'static str,
    bricks: BlockSpec,
    chiseled: BlockSpec,
    pillar: BlockSpec,
}

struct ShapeBase<'a> {
    material: &'a BlockSpec,
    name: &'a str,
    double_model: &'a str,
}

const CALCITE: BlockSpec = BlockSpec {
    path: "calcite",
    display_name: "Calcite",
    physical: "minecraft:calcite",
    material_template: "minecraft:calcite",
    sound_from: "minecraft:calcite",
    map_color: "terracotta_white",
    hardness: 0.75,
    blast_resistance: 0.75,
    tool_required: true,
    pillar: false,
};

const DRIPSTONE: BlockSpec = BlockSpec {
    path: "dripstone_block",
    display_name: "Dripstone",
    physical: "minecraft:dripstone_block",
    material_template: "minecraft:dripstone_block",
    sound_from: "minecraft:dripstone_block",
    map_color: "terracotta_brown",
    hardness: 1.5,
    blast_resistance: 1.0,
    tool_required: true,
    pillar: false,
};

const EXPANSIONS: [(BlockSpec, BlockSpec, &str); 2] = [
    (
        CALCITE,
        BlockSpec {
            path: "polished_calcite",
            display_name: "Polished Calcite",
            ..CALCITE
        },
        "minecraft:block/calcite",
    ),
    (
        DRIPSTONE,
        BlockSpec {
            path: "polished_dripstone",
            display_name: "Polished Dripstone",
            ..DRIPSTONE
        },
        "minecraft:block/dripstone_block",
    ),
];

const fn stone(
    path: &'static str,
    display_name: &'static str,
    map_color: &'static str,
    pillar: bool,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: if pillar {
            "minecraft:quartz_pillar"
        } else {
            "minecraft:stone"
        },
        material_template: "minecraft:stone",
        sound_from: "minecraft:stone",
        map_color,
        hardness: 1.5,
        blast_resistance: 6.0,
        tool_required: true,
        pillar,
    }
}

// PermafrostModule: raw and brick blocks share the released 1.5/10 strength,
// light-blue stone material and ordinary slab/stair/wall shape behavior.
const PERMAFROST: [BlockSpec; 2] = [
    BlockSpec {
        blast_resistance: 10.0,
        ..stone("permafrost", "Permafrost", "color_light_blue", false)
    },
    BlockSpec {
        blast_resistance: 10.0,
        ..stone(
            "permafrost_bricks",
            "Permafrost Bricks",
            "color_light_blue",
            false,
        )
    },
];

const FAMILIES: [Family; 8] = [
    Family {
        name: "Granite",
        bricks: stone("granite_bricks", "Granite Bricks", "dirt", false),
        chiseled: stone(
            "chiseled_granite_bricks",
            "Chiseled Granite Bricks",
            "dirt",
            false,
        ),
        pillar: stone("granite_pillar", "Granite Pillar", "dirt", true),
    },
    Family {
        name: "Diorite",
        bricks: stone("diorite_bricks", "Diorite Bricks", "quartz", false),
        chiseled: stone(
            "chiseled_diorite_bricks",
            "Chiseled Diorite Bricks",
            "quartz",
            false,
        ),
        pillar: stone("diorite_pillar", "Diorite Pillar", "quartz", true),
    },
    Family {
        name: "Andesite",
        bricks: stone("andesite_bricks", "Andesite Bricks", "stone", false),
        chiseled: stone(
            "chiseled_andesite_bricks",
            "Chiseled Andesite Bricks",
            "stone",
            false,
        ),
        pillar: stone("andesite_pillar", "Andesite Pillar", "stone", true),
    },
    Family {
        name: "Calcite",
        bricks: BlockSpec {
            sound_from: "minecraft:calcite",
            ..stone(
                "calcite_bricks",
                "Calcite Bricks",
                "terracotta_white",
                false,
            )
        },
        chiseled: BlockSpec {
            sound_from: "minecraft:calcite",
            ..stone(
                "chiseled_calcite_bricks",
                "Chiseled Calcite Bricks",
                "terracotta_white",
                false,
            )
        },
        pillar: BlockSpec {
            sound_from: "minecraft:calcite",
            ..stone("calcite_pillar", "Calcite Pillar", "terracotta_white", true)
        },
    },
    Family {
        name: "Dripstone",
        bricks: BlockSpec {
            sound_from: "minecraft:dripstone_block",
            ..stone(
                "dripstone_bricks",
                "Dripstone Bricks",
                "terracotta_brown",
                false,
            )
        },
        chiseled: BlockSpec {
            sound_from: "minecraft:dripstone_block",
            ..stone(
                "chiseled_dripstone_bricks",
                "Chiseled Dripstone Bricks",
                "terracotta_brown",
                false,
            )
        },
        pillar: BlockSpec {
            sound_from: "minecraft:dripstone_block",
            ..stone(
                "dripstone_pillar",
                "Dripstone Pillar",
                "terracotta_brown",
                true,
            )
        },
    },
    Family {
        name: "Limestone",
        bricks: stone("limestone_bricks", "Limestone Bricks", "stone", false),
        chiseled: stone(
            "chiseled_limestone_bricks",
            "Chiseled Limestone Bricks",
            "stone",
            false,
        ),
        pillar: stone("limestone_pillar", "Limestone Pillar", "stone", true),
    },
    Family {
        name: "Jasper",
        bricks: stone("jasper_bricks", "Jasper Bricks", "terracotta_red", false),
        chiseled: stone(
            "chiseled_jasper_bricks",
            "Chiseled Jasper Bricks",
            "terracotta_red",
            false,
        ),
        pillar: stone("jasper_pillar", "Jasper Pillar", "terracotta_red", true),
    },
    Family {
        name: "Shale",
        bricks: stone("shale_bricks", "Shale Bricks", "ice", false),
        chiseled: stone(
            "chiseled_shale_bricks",
            "Chiseled Shale Bricks",
            "ice",
            false,
        ),
        pillar: stone("shale_pillar", "Shale Pillar", "ice", true),
    },
];

const NATIVE_EXPANSIONS: [(BlockSpec, BlockSpec, &str); 3] = [
    (
        stone("limestone", "Limestone", "stone", false),
        stone("polished_limestone", "Polished Limestone", "stone", false),
        "quark:block/limestone",
    ),
    (
        stone("jasper", "Jasper", "terracotta_red", false),
        stone(
            "polished_jasper",
            "Polished Jasper",
            "terracotta_red",
            false,
        ),
        "quark:block/jasper",
    ),
    (
        stone("shale", "Shale", "ice", false),
        stone("polished_shale", "Polished Shale", "ice", false),
        "quark:block/shale",
    ),
];

// RawMetalBricksModule copies the corresponding vanilla raw storage blocks.
const RAW_METAL_BRICKS: [BlockSpec; 3] = [
    raw_metal(
        "raw_iron_bricks",
        "Raw Iron Bricks",
        "minecraft:raw_iron_block",
        "raw_iron",
    ),
    raw_metal(
        "raw_gold_bricks",
        "Raw Gold Bricks",
        "minecraft:raw_gold_block",
        "gold",
    ),
    raw_metal(
        "raw_copper_bricks",
        "Raw Copper Bricks",
        "minecraft:raw_copper_block",
        "color_orange",
    ),
];

const fn raw_metal(
    path: &'static str,
    display_name: &'static str,
    parent: &'static str,
    map_color: &'static str,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: parent,
        material_template: parent,
        sound_from: parent,
        map_color,
        hardness: 5.0,
        blast_resistance: 6.0,
        tool_required: true,
        pillar: false,
    }
}

const fn soul_sandstone(path: &'static str, display_name: &'static str, bricks: bool) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: "minecraft:sandstone",
        material_template: "minecraft:sandstone",
        sound_from: "minecraft:stone",
        // MoreBrickTypesModule copies vanilla sandstone, unlike SoulSandstoneModule.
        map_color: if bricks { "sand" } else { "color_brown" },
        hardness: 0.8,
        blast_resistance: 0.8,
        tool_required: true,
        pillar: false,
    }
}

// Solid, slab, stair, wall flags follow SoulSandstoneModule/MoreBrickTypesModule.
const SOUL_SANDSTONE: [(BlockSpec, bool, bool, bool); 5] = [
    (
        soul_sandstone("soul_sandstone", "Soul Sandstone", false),
        true,
        true,
        true,
    ),
    (
        soul_sandstone("chiseled_soul_sandstone", "Chiseled Soul Sandstone", false),
        false,
        false,
        false,
    ),
    (
        soul_sandstone("cut_soul_sandstone", "Cut Soul Sandstone", false),
        true,
        false,
        false,
    ),
    (
        soul_sandstone("smooth_soul_sandstone", "Smooth Soul Sandstone", false),
        true,
        true,
        false,
    ),
    (
        soul_sandstone("soul_sandstone_bricks", "Soul Sandstone Bricks", true),
        true,
        true,
        true,
    ),
];

const fn copied_brick(
    path: &'static str,
    display_name: &'static str,
    parent: &'static str,
    map_color: &'static str,
    hardness: f32,
    blast_resistance: f32,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: parent,
        material_template: parent,
        sound_from: parent,
        map_color,
        hardness,
        blast_resistance,
        tool_required: true,
        pillar: false,
    }
}

// MoreBrickTypesModule copies these vanilla parents and requires a correct tool.
const MORE_BRICKS: [BlockSpec; 8] = [
    copied_brick(
        "blue_nether_bricks",
        "Blue Nether Bricks",
        "minecraft:nether_bricks",
        "nether",
        2.0,
        6.0,
    ),
    copied_brick(
        "sandstone_bricks",
        "Sandstone Bricks",
        "minecraft:sandstone",
        "sand",
        0.8,
        0.8,
    ),
    copied_brick(
        "red_sandstone_bricks",
        "Red Sandstone Bricks",
        "minecraft:red_sandstone",
        "color_orange",
        0.8,
        0.8,
    ),
    copied_brick(
        "cobblestone_bricks",
        "Cobblestone Bricks",
        "minecraft:cobblestone",
        "stone",
        2.0,
        6.0,
    ),
    copied_brick(
        "mossy_cobblestone_bricks",
        "Mossy Cobblestone Bricks",
        "minecraft:mossy_cobblestone",
        "stone",
        2.0,
        6.0,
    ),
    copied_brick(
        "blackstone_bricks",
        "Blackstone Bricks",
        "minecraft:blackstone",
        "color_black",
        1.5,
        6.0,
    ),
    copied_brick(
        "dirt_bricks",
        "Dirt Bricks",
        "minecraft:dirt",
        "dirt",
        0.5,
        0.5,
    ),
    copied_brick(
        "netherrack_bricks",
        "Netherrack Bricks",
        "minecraft:netherrack",
        "nether",
        0.4,
        0.4,
    ),
];

const fn shingle(
    path: &'static str,
    display_name: &'static str,
    material: &'static str,
    map_color: &'static str,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: material,
        material_template: material,
        sound_from: "minecraft:stone",
        map_color,
        hardness: 1.25,
        blast_resistance: 4.2,
        tool_required: true,
        pillar: false,
    }
}

// ShinglesModule copies each of the seventeen terracotta blocks, with Zeta slab/stair variants.
const SHINGLES: [BlockSpec; 17] = [
    shingle(
        "shingles",
        "Terracotta Shingles",
        "minecraft:terracotta",
        "color_orange",
    ),
    shingle(
        "white_shingles",
        "White Terracotta Shingles",
        "minecraft:white_terracotta",
        "terracotta_white",
    ),
    shingle(
        "orange_shingles",
        "Orange Terracotta Shingles",
        "minecraft:orange_terracotta",
        "terracotta_orange",
    ),
    shingle(
        "magenta_shingles",
        "Magenta Terracotta Shingles",
        "minecraft:magenta_terracotta",
        "terracotta_magenta",
    ),
    shingle(
        "light_blue_shingles",
        "Light Blue Terracotta Shingles",
        "minecraft:light_blue_terracotta",
        "terracotta_light_blue",
    ),
    shingle(
        "yellow_shingles",
        "Yellow Terracotta Shingles",
        "minecraft:yellow_terracotta",
        "terracotta_yellow",
    ),
    shingle(
        "lime_shingles",
        "Lime Terracotta Shingles",
        "minecraft:lime_terracotta",
        "terracotta_light_green",
    ),
    shingle(
        "pink_shingles",
        "Pink Terracotta Shingles",
        "minecraft:pink_terracotta",
        "terracotta_pink",
    ),
    shingle(
        "gray_shingles",
        "Gray Terracotta Shingles",
        "minecraft:gray_terracotta",
        "terracotta_gray",
    ),
    shingle(
        "light_gray_shingles",
        "Light Gray Terracotta Shingles",
        "minecraft:light_gray_terracotta",
        "terracotta_light_gray",
    ),
    shingle(
        "cyan_shingles",
        "Cyan Terracotta Shingles",
        "minecraft:cyan_terracotta",
        "terracotta_cyan",
    ),
    shingle(
        "purple_shingles",
        "Purple Terracotta Shingles",
        "minecraft:purple_terracotta",
        "terracotta_purple",
    ),
    shingle(
        "blue_shingles",
        "Blue Terracotta Shingles",
        "minecraft:blue_terracotta",
        "terracotta_blue",
    ),
    shingle(
        "brown_shingles",
        "Brown Terracotta Shingles",
        "minecraft:brown_terracotta",
        "terracotta_brown",
    ),
    shingle(
        "green_shingles",
        "Green Terracotta Shingles",
        "minecraft:green_terracotta",
        "terracotta_green",
    ),
    shingle(
        "red_shingles",
        "Red Terracotta Shingles",
        "minecraft:red_terracotta",
        "terracotta_red",
    ),
    shingle(
        "black_shingles",
        "Black Terracotta Shingles",
        "minecraft:black_terracotta",
        "terracotta_black",
    ),
];

const INDUSTRIAL_CONFIG: &str = "industrial-palette.json";
const INDUSTRIAL_PLATE_RECIPE_FILES: [&str; 21] = [
    "quark:advancement/recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab.json",
    "quark:advancement/recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab_revert.json",
    "quark:advancement/recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab.json",
    "quark:advancement/recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert.json",
    "quark:recipe/building/crafting/iron_pillar.json",
    "quark:recipe/building/crafting/iron_plate.json",
    "quark:recipe/building/crafting/rusty_iron_plate.json",
    "quark:recipe/building/crafting/rusty_iron_plate_from_iron_plate.json",
    "quark:recipe/building/crafting/slabs/iron_plate_slab.json",
    "quark:recipe/building/crafting/slabs/rusty_iron_plate_slab.json",
    "quark:recipe/building/crafting/stairs/iron_plate_stairs.json",
    "quark:recipe/building/crafting/stairs/rusty_iron_plate_stairs.json",
    "quark:recipe/building/crafting/vertslabs/iron_plate_vertical_slab.json",
    "quark:recipe/building/crafting/vertslabs/iron_plate_vertical_slab_revert.json",
    "quark:recipe/building/crafting/vertslabs/rusty_iron_plate_vertical_slab.json",
    "quark:recipe/building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert.json",
    "quark:recipe/building/stonecutting/iron_pillar_stonecutter.json",
    "quark:recipe/building/stonecutting/slabs/iron_plate_slab_stonecutter.json",
    "quark:recipe/building/stonecutting/slabs/rusty_iron_plate_slab_stonecutter.json",
    "quark:recipe/building/stonecutting/stairs/iron_plate_stairs_stonecutter.json",
    "quark:recipe/building/stonecutting/stairs/rusty_iron_plate_stairs_stonecutter.json",
];

fn industrial_plate_recipes_enabled(module_enabled: bool, options: &serde_json::Value) -> bool {
    module_enabled
        && options
            .get("enableIronPlates")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
}

fn gate_industrial_plate_recipes(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let options = fs::read_to_string(moddedmc_api::data_dir().join(INDUSTRIAL_CONFIG))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_default();
    if !industrial_plate_recipes_enabled(module_enabled(INDUSTRIAL_CONFIG), &options) {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        // Gate only the explicit iron_plates flag. Both release vertical-only
        // stonecutter recipes stay outside this list; existing blocks remain registered.
        for file in INDUSTRIAL_PLATE_RECIPE_FILES {
            resources.disable_pack_resource(registry, file)?;
        }
    }
    Ok(())
}

// IndustrialPaletteModule copies the vanilla iron block for all plate variants.
const IRON_PLATES: [BlockSpec; 2] = [
    raw_metal("iron_plate", "Iron Plate", "minecraft:iron_block", "metal"),
    raw_metal(
        "rusty_iron_plate",
        "Rusty Iron Plate",
        "minecraft:iron_block",
        "metal",
    ),
];
const IRON_PILLAR: BlockSpec = BlockSpec {
    path: "iron_pillar",
    display_name: "Iron Pillar",
    physical: "minecraft:quartz_pillar",
    pillar: true,
    ..IRON_PLATES[0]
};

// DuskboundBlocksModule copies purpur. A shroomlight supplies exactly the
// same full-cube flags (after the material's tool requirement) and light 15.
const DUSKBOUND: BlockSpec = BlockSpec {
    path: "duskbound_block",
    display_name: "Duskbound Block",
    physical: "minecraft:purpur_block",
    material_template: "minecraft:purpur_block",
    sound_from: "minecraft:purpur_block",
    map_color: "color_magenta",
    hardness: 1.5,
    blast_resistance: 6.0,
    tool_required: true,
    pillar: false,
};
const DUSKBOUND_LANTERN: BlockSpec = BlockSpec {
    path: "duskbound_lantern",
    display_name: "Duskbound Lantern",
    physical: "minecraft:shroomlight",
    ..DUSKBOUND
};

const CARVED_MUD: BlockSpec = BlockSpec {
    path: "carved_mud_bricks",
    display_name: "Carved Mud Bricks",
    physical: "minecraft:mud_bricks",
    material_template: "minecraft:mud_bricks",
    sound_from: "minecraft:mud_bricks",
    map_color: "terracotta_light_gray",
    hardness: 1.5,
    blast_resistance: 3.0,
    tool_required: true,
    pillar: false,
};
const MUD_PILLAR: BlockSpec = BlockSpec {
    path: "mud_pillar",
    display_name: "Mud Pillar",
    physical: "minecraft:quartz_pillar",
    pillar: true,
    ..CARVED_MUD
};
const MUD_LATTICE: BlockSpec = BlockSpec {
    path: "mud_brick_lattice",
    display_name: "Mud Brick Lattice",
    physical: "minecraft:waxed_copper_grate",
    ..CARVED_MUD
};

const MIDORI: BlockSpec = stone("midori_block", "Midori Block", "color_light_green", false);
const MIDORI_PILLAR: BlockSpec = stone("midori_pillar", "Midori Pillar", "color_light_green", true);
const STURDY_STONE: BlockSpec = BlockSpec {
    // Lodestone has full stone collision and an immovable piston reaction,
    // without obsidian's diamond-tool requirement.
    physical: "minecraft:lodestone",
    hardness: 4.0,
    blast_resistance: 10.0,
    ..stone("sturdy_stone", "Sturdy Stone", "stone", false)
};

// ThatchBlock has ordinary full-cube geometry and grass sounds. Do not borrow
// hay's fall-damage behavior: Thatch has its own configurable multiplier (#396).
const THATCH: BlockSpec = BlockSpec {
    path: "thatch",
    display_name: "Thatch",
    physical: "minecraft:moss_block",
    material_template: "minecraft:moss_block",
    sound_from: "minecraft:grass_block",
    map_color: "color_yellow",
    hardness: 0.5,
    blast_resistance: 0.5,
    tool_required: false,
    pillar: false,
};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let options = new_stone_options();
    let [variants, bricks, chiseled, pillar] = read_flags(
        "more-stone-variants.json",
        [
            "enabled",
            "enableBricks",
            "enableChiseledBricks",
            "enablePillar",
        ],
    );
    if crate::module_enabled("spiral-spires.json") {
        let dusky = BlockSpec {
            path: "dusky_myalite",
            display_name: "Dusky Myalite",
            map_color: "terracotta_purple",
            ..MYALITE.0
        };
        register_solid(content, physics, registry, &dusky)?;
        let crystal = BlockSpec {
            path: "myalite_crystal",
            display_name: "Myalite Crystal",
            physical: "minecraft:glass",
            material_template: "minecraft:glass",
            sound_from: "minecraft:glass",
            map_color: "color_purple",
            hardness: 0.5,
            blast_resistance: 1200.0,
            tool_required: true,
            pillar: false,
        };
        register_solid(content, physics, registry, &crystal)?;
        let id = "quark:myalite_crystal";
        content.set_glass_render(registry, id, false)?;
        tint_myalite(content, registry, id)?;
        moddedmc_api::block_light::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set_emission(registry, id, 14)?;
    }
    for family in FAMILIES.iter().chain(std::iter::once(&MYALITE_BRICKS)) {
        let enabled = variants && options.allows(family.name);
        let name = format!("{} Brick", family.name);
        let double_model = format!("quark:block/{}", family.bricks.path);
        let shape = ShapeBase {
            material: &family.bricks,
            name: &name,
            double_model: &double_model,
        };
        if enabled && bricks {
            register_solid(content, physics, registry, &family.bricks)?;
            register_wall(content, physics, registry, &shape)?;
            register_slab(content, physics, registry, &shape)?;
            register_stairs(content, physics, registry, &shape)?;
        } else {
            disable_items(
                registry,
                family.bricks.path,
                &["", "_wall", "_slab", "_stairs", "_vertical_slab"],
            )?;
        }
        if enabled && bricks && chiseled {
            register_solid(content, physics, registry, &family.chiseled)?;
        } else {
            disable_items(registry, family.chiseled.path, &[""])?;
        }
        if enabled && pillar {
            register_pillar(content, physics, registry, &family.pillar)?;
        } else {
            disable_items(registry, family.pillar.path, &[""])?;
        }
    }
    for (raw, _, _) in NATIVE_EXPANSIONS.iter().chain(std::iter::once(&MYALITE)) {
        if options.allows(raw.display_name) {
            register_solid(content, physics, registry, raw)?;
        } else {
            disable_items(registry, raw.path, &[""])?;
        }
    }
    for (raw, polished, raw_model) in EXPANSIONS
        .iter()
        .chain(&NATIVE_EXPANSIONS)
        .chain(std::iter::once(&MYALITE))
    {
        let enabled = match raw.path {
            "calcite" | "dripstone_block" => variants,
            _ => options.allows(raw.display_name),
        };
        if !enabled {
            disable_items(
                registry,
                raw.path,
                &["_slab", "_stairs", "_wall", "_vertical_slab"],
            )?;
            disable_items(
                registry,
                polished.path,
                &["", "_slab", "_stairs", "_vertical_slab"],
            )?;
            continue;
        }
        let shape = ShapeBase {
            material: raw,
            name: raw.display_name,
            double_model: raw_model,
        };
        register_slab(content, physics, registry, &shape)?;
        register_stairs(content, physics, registry, &shape)?;
        register_wall(content, physics, registry, &shape)?;
        register_solid(content, physics, registry, polished)?;
        let polished_model = format!("quark:block/{}", polished.path);
        let shape = ShapeBase {
            material: polished,
            name: polished.display_name,
            double_model: &polished_model,
        };
        register_slab(content, physics, registry, &shape)?;
        register_stairs(content, physics, registry, &shape)?;
    }
    let raw_metal_bricks = crate::module_enabled("raw-metal-bricks.json");
    if !raw_metal_bricks {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for spec in &RAW_METAL_BRICKS {
            disable_items(
                registry,
                spec.path,
                &["", "_slab", "_stairs", "_wall", "_vertical_slab"],
            )?;
            // Item exclusions filter recipes and tags. The released recipe
            // advancements have the same module condition, so filter them too.
            for (folder, suffix) in [
                ("", ""),
                ("", "_revert"),
                ("slabs/", "_slab"),
                ("stairs/", "_stairs"),
                ("walls/", "_wall"),
                ("vertslabs/", "_vertical_slab"),
                ("vertslabs/", "_vertical_slab_revert"),
            ] {
                resources.disable_pack_resource(
                    registry,
                    &format!(
                        "quark:advancement/recipes/building_blocks/building/crafting/{folder}{}{suffix}.json",
                        spec.path
                    ),
                )?;
            }
        }
    }
    for spec in RAW_METAL_BRICKS
        .iter()
        .filter(|_| raw_metal_bricks)
        .chain(&MORE_BRICKS)
        .chain(&PERMAFROST)
    {
        let name = spec.display_name.trim_end_matches('s');
        let double_model = format!("quark:block/{}", spec.path);
        let shape = ShapeBase {
            material: spec,
            name,
            double_model: &double_model,
        };
        register_solid(content, physics, registry, spec)?;
        register_slab(content, physics, registry, &shape)?;
        register_stairs(content, physics, registry, &shape)?;
        register_wall(content, physics, registry, &shape)?;
    }
    for (spec, slab, stairs, wall) in &SOUL_SANDSTONE {
        let double_model = format!("quark:block/{}", spec.path);
        let shape = ShapeBase {
            material: spec,
            name: spec.display_name.trim_end_matches('s'),
            double_model: &double_model,
        };
        register_solid(content, physics, registry, spec)?;
        if *slab {
            register_slab(content, physics, registry, &shape)?;
        }
        if *stairs {
            register_stairs(content, physics, registry, &shape)?;
        }
        if *wall {
            register_wall(content, physics, registry, &shape)?;
        }
    }
    gate_industrial_plate_recipes(registry)?;
    for spec in SHINGLES.iter().chain(&IRON_PLATES) {
        let double_model = format!("quark:block/{}", spec.path);
        let shape = ShapeBase {
            material: spec,
            name: spec.display_name.trim_end_matches('s'),
            double_model: &double_model,
        };
        register_solid(content, physics, registry, spec)?;
        register_slab(content, physics, registry, &shape)?;
        register_stairs(content, physics, registry, &shape)?;
    }
    register_pillar(content, physics, registry, &IRON_PILLAR)?;
    register_solid(content, physics, registry, &DUSKBOUND)?;
    let shape = ShapeBase {
        material: &DUSKBOUND,
        name: "Duskbound",
        double_model: "quark:block/duskbound_block",
    };
    register_slab(content, physics, registry, &shape)?;
    register_stairs(content, physics, registry, &shape)?;
    register_solid(content, physics, registry, &DUSKBOUND_LANTERN)?;
    register_solid(content, physics, registry, &CARVED_MUD)?;
    register_pillar(content, physics, registry, &MUD_PILLAR)?;
    let states = [
        state(
            "waterlogged=false",
            "minecraft:waxed_copper_grate[waterlogged=false]",
            "quark:block/mud_brick_lattice",
            0,
            0,
        ),
        state(
            "waterlogged=true",
            "minecraft:waxed_copper_grate[waterlogged=true]",
            "quark:block/mud_brick_lattice",
            0,
            0,
        ),
    ];
    content.add_block(
        registry,
        &Block {
            id: "quark:mud_brick_lattice",
            display_name: MUD_LATTICE.display_name,
            entity: "",
            item_model: "quark:item/mud_brick_lattice",
            states: &states,
        },
        Some(place_block),
    )?;
    configure_block(
        content,
        physics,
        registry,
        "quark:mud_brick_lattice",
        &MUD_LATTICE,
    )?;
    register_solid(content, physics, registry, &MIDORI)?;
    register_pillar(content, physics, registry, &MIDORI_PILLAR)?;
    let shape = ShapeBase {
        material: &MIDORI,
        name: "Midori",
        double_model: "quark:block/midori_block",
    };
    register_slab(content, physics, registry, &shape)?;
    register_stairs(content, physics, registry, &shape)?;
    if crate::thatch_landing::register_enabled(registry)? {
        register_solid(content, physics, registry, &THATCH)?;
        let shape = ShapeBase {
            material: &THATCH,
            name: "Thatch",
            double_model: "quark:block/thatch",
        };
        register_slab(content, physics, registry, &shape)?;
        register_stairs(content, physics, registry, &shape)?;
        // ThatchBlock overrides Zeta burn odds to 300; OldMaterials.grass() and
        // GRASS sound supply neither lava ignition nor spread odds. Zeta's slab
        // and stair overrides delegate burn odds to the parent.
        let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for id in ["quark:thatch", "quark:thatch_slab", "quark:thatch_stairs"] {
            fire.set(registry, id, 0, 300, false, false)?;
        }
        items::require_compostability()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(registry, "quark:thatch", 0.65)?;
    }
    register_solid(content, physics, registry, &STURDY_STONE)?;
    register_wood_planks(content, physics, registry)?;
    if options.enabled && options.add_mason_trades {
        register_mason_trades(registry, &options)?;
    }
    Ok(())
}

fn register_wood_planks(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let vertical_planks = module_enabled("vertical-planks.json");
    let bookshelves = module_enabled("variant-bookshelves.json");
    let ladders = module_enabled("variant-ladders.json");
    for (module, wood, planks, vertical, vertical_name) in WOOD_PLANKS {
        if !module_enabled(module) {
            continue;
        }
        register_solid(content, physics, registry, &planks)?;
        crate::vertical_planks::wood_properties(registry, &format!("quark:{}", planks.path), 300)?;
        if vertical_planks {
            register_solid(
                content,
                physics,
                registry,
                &BlockSpec {
                    path: vertical,
                    display_name: vertical_name,
                    ..planks
                },
            )?;
            crate::vertical_planks::wood_properties(registry, &format!("quark:{vertical}"), 300)?;
        }
        let double_model = format!("quark:block/{}", planks.path);
        let shape = ShapeBase {
            material: &planks,
            name: planks.display_name.trim_end_matches(" Planks"),
            double_model: &double_model,
        };
        register_horizontal_slab(content, physics, registry, &shape, "minecraft:oak_slab")?;
        register_stairs(content, physics, registry, &shape)?;
        crate::vertical_planks::wood_properties(
            registry,
            &format!("quark:{}_slab", planks.path),
            150,
        )?;
        crate::vertical_planks::wood_properties(
            registry,
            &format!("quark:{}_stairs", planks.path),
            300,
        )?;
        crate::vertical_slabs::register_custom(content, physics, registry, &planks)?;
        if bookshelves {
            crate::bookshelves::register_woodset(content, physics, registry, wood, shape.name)?;
        }
        if ladders {
            crate::ladders::register_wood(
                content,
                physics,
                registry,
                wood,
                &format!("{} Ladder", shape.name),
                "minecraft:oak_planks",
            )?;
        }
    }
    Ok(())
}

pub(crate) struct NewStoneOptions {
    enabled: bool,
    enable_limestone: bool,
    enable_jasper: bool,
    enable_shale: bool,
    enable_myalite: bool,
    add_mason_trades: bool,
}

impl NewStoneOptions {
    pub(crate) fn allows(&self, name: &str) -> bool {
        match name {
            "Limestone" => self.enabled && self.enable_limestone,
            "Jasper" => self.enabled && self.enable_jasper,
            "Shale" => self.enabled && self.enable_shale,
            "Myalite" => self.enabled && self.enable_myalite,
            _ => true,
        }
    }
}

pub(crate) fn new_stone_options() -> NewStoneOptions {
    let [
        enabled,
        enable_limestone,
        enable_jasper,
        enable_shale,
        enable_myalite,
        add_mason_trades,
    ] = read_flags(
        "new-stone-types.json",
        [
            "enabled",
            "enableLimestone",
            "enableJasper",
            "enableShale",
            "enableMyalite",
            "addNewStonesToMasonTrades",
        ],
    );
    NewStoneOptions {
        enabled,
        enable_limestone,
        enable_jasper,
        enable_shale,
        enable_myalite,
        add_mason_trades,
    }
}

fn read_flags<const N: usize>(file: &str, names: [&str; N]) -> [bool; N] {
    match fs::read_to_string(moddedmc_api::data_dir().join(file)) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| {
                let options = value.as_object()?;
                let mut flags = [true; N];
                for (flag, name) in flags.iter_mut().zip(names) {
                    *flag = options
                        .get(name)
                        .map_or(Some(true), serde_json::Value::as_bool)?;
                }
                Some(flags)
            })
            .unwrap_or_else(|| {
                moddedmc_api::error(&format!("quark: invalid {file}"));
                [true; N]
            }),
        Err(error) if error.kind() == ErrorKind::NotFound => [true; N],
        Err(error) => {
            moddedmc_api::error(&format!("quark: cannot read {file}: {error}"));
            [true; N]
        }
    }
}

fn disable_items(
    registry: &mut Registry<'_>,
    path: &str,
    suffixes: &[&str],
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for suffix in suffixes {
        resources.disable_pack_item(registry, &format!("quark:{path}{suffix}"))?;
    }
    Ok(())
}

fn register_mason_trades(
    registry: &mut Registry<'_>,
    options: &NewStoneOptions,
) -> Result<(), RegistrationError> {
    const EMERALD: &str = "minecraft:emerald";
    let trades = villager_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (raw, polished, _) in &NATIVE_EXPANSIONS {
        if !options.allows(raw.display_name) {
            continue;
        }
        let raw = format!("quark:{}", raw.path);
        let polished = format!("quark:{}", polished.path);
        for (cost, cost_count, result, result_count, xp) in [
            (EMERALD, 1, raw.as_str(), 4, 10),
            (polished.as_str(), 16, EMERALD, 1, 20),
        ] {
            trades.register(
                registry,
                &villager_trades::Trade {
                    profession: "mason",
                    level: 3,
                    cost,
                    cost_count,
                    result,
                    result_count,
                    max_uses: 16,
                    xp,
                    price_multiplier: 0.05,
                },
            )?;
        }
    }
    Ok(())
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str, x: i16, y: i16) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x,
        y,
        orientation: IDENTITY,
        shape: &[],
    }
}

fn register_shape(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    shape: &ShapeBase<'_>,
    kind: &str,
    display_kind: &str,
    states: &[State<'_>],
) -> Result<(), RegistrationError> {
    let path = format!("{}_{kind}", shape.material.path);
    let id = format!("quark:{path}");
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &format!("{} {display_kind}", shape.name),
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states,
        },
        None,
    )?;
    configure_block(content, physics, registry, &id, shape.material)
}

fn register_slab(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    shape: &ShapeBase<'_>,
) -> Result<(), RegistrationError> {
    register_horizontal_slab(content, physics, registry, shape, "minecraft:stone_slab")?;
    crate::vertical_slabs::register_custom(content, physics, registry, shape.material)
}

fn register_horizontal_slab(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    shape: &ShapeBase<'_>,
    template: &str,
) -> Result<(), RegistrationError> {
    let base = shape.material.path;
    let bottom = format!("quark:block/{base}_slab");
    let top = format!("quark:block/{base}_slab_top");
    let variants = [
        ("type=bottom,waterlogged=false", bottom.as_str()),
        ("type=bottom,waterlogged=true", bottom.as_str()),
        ("type=top,waterlogged=false", top.as_str()),
        ("type=top,waterlogged=true", top.as_str()),
        ("type=double,waterlogged=false", shape.double_model),
        ("type=double,waterlogged=true", shape.double_model),
    ];
    let physical = variants.map(|(props, _)| format!("{template}[{props}]"));
    let states = std::array::from_fn::<_, 6, _>(|i| {
        let (props, model) = variants[i];
        state(props, &physical[i], model, 0, 0)
    });
    register_shape(content, physics, registry, shape, "slab", "Slab", &states)
}

type StairTemplate = (String, String, u8, i16, i16);

fn build_stair_templates(template: &str) -> Vec<StairTemplate> {
    let mut variants = Vec::with_capacity(80);
    for (facing, y) in [("north", 270i16), ("east", 0), ("south", 90), ("west", 180)] {
        for (half, x) in [("bottom", 0), ("top", 180)] {
            for (shape, suffix_idx, left) in [
                ("straight", 0u8, false),
                ("inner_left", 1, true),
                ("inner_right", 1, false),
                ("outer_left", 2, true),
                ("outer_right", 2, false),
            ] {
                let y = (y - if left { 90 } else { 0 }
                    + if x == 180 && suffix_idx != 0 { 90 } else { 0 })
                .rem_euclid(360);
                for wet in [false, true] {
                    let props =
                        format!("facing={facing},half={half},shape={shape},waterlogged={wet}");
                    let physical = format!("{template}[{props}]");
                    variants.push((props, physical, suffix_idx, x, y));
                }
            }
        }
    }
    variants
}

fn stair_templates(wood: bool) -> &'static [StairTemplate] {
    static STONE_STAIRS: OnceLock<Vec<StairTemplate>> = OnceLock::new();
    static OAK_STAIRS: OnceLock<Vec<StairTemplate>> = OnceLock::new();
    if wood {
        OAK_STAIRS.get_or_init(|| build_stair_templates("minecraft:oak_stairs"))
    } else {
        STONE_STAIRS.get_or_init(|| build_stair_templates("minecraft:stone_stairs"))
    }
}

fn register_stairs(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    shape: &ShapeBase<'_>,
) -> Result<(), RegistrationError> {
    let base = shape.material.path;
    let models = [
        format!("quark:block/{base}_stairs"),
        format!("quark:block/{base}_stairs_inner"),
        format!("quark:block/{base}_stairs_outer"),
    ];
    let templates = stair_templates(shape.material.material_template == "minecraft:oak_planks");
    let states: Vec<_> = templates
        .iter()
        .map(|(props, physical, suffix_idx, x, y)| {
            state(props, physical, &models[usize::from(*suffix_idx)], *x, *y)
        })
        .collect();
    register_shape(
        content, physics, registry, shape, "stairs", "Stairs", &states,
    )
}

fn wall_variants() -> &'static [(String, String)] {
    static WALL_VARIANTS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    WALL_VARIANTS.get_or_init(|| {
        const SIDES: [&str; 3] = ["none", "low", "tall"];
        let mut variants = Vec::with_capacity(324);
        for up in [true, false] {
            for wet in [false, true] {
                for north in SIDES {
                    for east in SIDES {
                        for south in SIDES {
                            for west in SIDES {
                                let props = format!(
                                    "east={east},north={north},south={south},up={up},waterlogged={wet},west={west}"
                                );
                                let physical = format!("minecraft:cobblestone_wall[{props}]");
                                variants.push((props, physical));
                            }
                        }
                    }
                }
            }
        }
        variants
    })
}

fn register_wall(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    shape: &ShapeBase<'_>,
) -> Result<(), RegistrationError> {
    let post = format!("quark:block/{}_wall_post", shape.material.path);
    let states: Vec<_> = wall_variants()
        .iter()
        .map(|(props, physical)| state(props, physical, &post, 0, 0))
        .collect();
    register_shape(content, physics, registry, shape, "wall", "Wall", &states)
}

#[cfg(test)]
mod industrial_recipe_tests {
    use super::*;
    use serde_json::{Value, json};

    fn recipe_conditions(id: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/quark")
            .join(id.strip_prefix("quark:").unwrap());
        let data: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        data["neoforge:conditions"].clone()
    }

    #[test]
    fn industrial_plate_recipes_require_module_and_independent_flag() {
        for options in [
            json!(null),
            json!({}),
            json!({"enableIronPlates": true}),
            json!({"enableIronLadder": false}),
            json!({"enableIronPlates": "false"}),
        ] {
            assert!(industrial_plate_recipes_enabled(true, &options));
            assert!(!industrial_plate_recipes_enabled(false, &options));
        }
        let off = json!({"enableIronPlates": false, "enableIronLadder": true});
        assert!(!industrial_plate_recipes_enabled(true, &off));
        assert!(!industrial_plate_recipes_enabled(false, &off));
    }

    #[test]
    fn explicit_plate_flag_list_does_not_exclude_vertical_only_stonecutters() {
        let direct = json!([{"type": "zeta:flag", "flag": "iron_plates"}]);
        let combined = json!([{
            "type": "neoforge:and",
            "values": [
                {"type": "zeta:flag", "flag": "vertical_slabs"},
                {"type": "zeta:flag", "flag": "iron_plates"}
            ]
        }]);
        let mut seen = std::collections::BTreeSet::new();
        let mut counts = [0, 0];
        for id in INDUSTRIAL_PLATE_RECIPE_FILES {
            assert!(seen.insert(id));
            let conditions = recipe_conditions(id);
            if conditions == direct {
                counts[0] += 1;
            } else {
                assert_eq!(conditions, combined, "{id}");
                counts[1] += 1;
            }
        }
        assert_eq!(counts, [13, 8]);
        for id in [
            "quark:recipe/building/stonecutting/vertslabs/iron_plate_vertical_slab_stonecutter.json",
            "quark:recipe/building/stonecutting/vertslabs/rusty_iron_plate_vertical_slab_stonecutter.json",
        ] {
            assert!(!seen.contains(id));
            assert_eq!(
                recipe_conditions(id),
                json!([{"type": "zeta:flag", "flag": "vertical_slabs"}])
            );
        }
    }
}
