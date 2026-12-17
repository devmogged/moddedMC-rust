use fastnbt::nbt;
use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{Content, Placement},
    items,
};

use crate::{
    CONTENT,
    galena::{Material, facing_away_from_view, register_passive_block, whole_block},
    static_materials::register_item,
};

const DRUM: &str = "alexscaves:waste_drum";
const WASTE: &str = "alexscaves:unrefined_waste";
const FACES: [(&str, i16, i16); 6] = [
    ("north", 90, 0),
    ("south", 90, 180),
    ("east", 90, 90),
    ("west", 90, 270),
    ("up", 0, 0),
    ("down", 180, 0),
];

#[derive(Clone, Copy)]
struct Solid {
    path: &'static str,
    label: &'static str,
    map_color: &'static str,
    sound_from: &'static str,
    hardness: f32,
    resistance: f32,
    tool_required: bool,
    emission: u8,
}

const HAZMAT: Solid = Solid {
    path: "hazmat_block",
    label: "Hazmat Block",
    map_color: "metal",
    sound_from: "minecraft:iron_block",
    hardness: 3.5,
    resistance: 12.0,
    tool_required: true,
    emission: 0,
};
const SOLIDS: [Solid; 6] = [
    HAZMAT,
    Solid {
        path: "hazmat_warning_block",
        label: "Hazmat Warning Block",
        ..HAZMAT
    },
    Solid {
        path: "hazmat_skull_block",
        label: "Hazmat Skull Block",
        ..HAZMAT
    },
    Solid {
        path: "sulfur",
        label: "Sulfur",
        map_color: "color_yellow",
        sound_from: "minecraft:tuff",
        hardness: 2.0,
        resistance: 4.0,
        tool_required: false,
        emission: 0,
    },
    Solid {
        path: "block_of_uranium",
        label: "Block of Uranium",
        map_color: "color_light_green",
        sound_from: "minecraft:iron_block",
        hardness: 3.5,
        resistance: 3.5,
        tool_required: false,
        emission: 4,
    },
    Solid {
        path: "unrefined_waste",
        label: "Unrefined Waste",
        map_color: "color_light_green",
        sound_from: "minecraft:slime_block",
        hardness: 0.5,
        resistance: 0.5,
        tool_required: false,
        emission: 3,
    },
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name, rarity) in [
        ("uranium", "Uranium", "common"),
        ("uranium_shard", "Uranium Shard", "common"),
        ("fissile_core", "Fissile Core", "uncommon"),
        ("charred_remnant", "Charred Remnant", "common"),
    ] {
        register_item(
            defaults,
            registry,
            path,
            name,
            nbt!({"minecraft:rarity": rarity}),
        )?;
    }

    for solid in SOLIDS {
        let id = format!("alexscaves:{}", solid.path);
        const TEMPLATE: &str = "minecraft:stone";
        register_passive_block(
            content,
            physics,
            registry,
            (solid.path, solid.label),
            &[whole_block(solid.path, TEMPLATE)],
            None,
            Material {
                template: TEMPLATE,
                hardness: solid.hardness,
                blast_resistance: solid.resistance,
                map_color: Some(solid.map_color),
                sound_from: solid.sound_from,
                tool_required: solid.tool_required,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        if solid.emission != 0 {
            light.set_emission(registry, &id, solid.emission)?;
        }
    }

    let shape = CollisionBox {
        min: [0.1 / 16.0; 3],
        max: [15.9 / 16.0, 14.0 / 16.0, 15.9 / 16.0],
    };
    let full = CollisionBox {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    content.set_state_shapes(registry, WASTE, &[shape], &[full], None)?;
    physics.set_falling(registry, WASTE)?;

    register_passive_block(
        content,
        physics,
        registry,
        ("waste_drum", "Waste Drum"),
        &FACES.map(|(facing, x, y)| {
            let mut variant = whole_block("waste_drum", "minecraft:iron_block")
                .with_properties(format!("facing={facing}"));
            variant.x = x;
            variant.y = y;
            variant
        }),
        Some(crate::place),
        Material {
            template: "minecraft:iron_block",
            hardness: 3.5,
            blast_resistance: 3.5,
            map_color: Some("color_yellow"),
            sound_from: "minecraft:iron_block",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, DRUM)
}

pub(crate) fn place(placement: &Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let state = content.describe_state(placement.state)?;
    if state.split_once('[')?.0 != DRUM {
        return None;
    }
    let facing = facing_away_from_view(placement.yaw, placement.pitch);
    content.state(&format!("{DRUM}[facing={facing}]"))
}
