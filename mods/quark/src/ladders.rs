//! Vanilla-wood VariantLaddersModule blocks and IndustrialPaletteModule's iron ladder.

use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::{BlockPhysics, SoundProfile},
    content::{Block, Content, State},
    items,
};

use crate::IDENTITY;

// Zeta 1.1-41's VanillaWoods.NON_OAK in registration order.
const WOODS: [(&str, &str); 10] = [
    ("spruce", "Spruce Ladder"),
    ("birch", "Birch Ladder"),
    ("jungle", "Jungle Ladder"),
    ("acacia", "Acacia Ladder"),
    ("dark_oak", "Dark Oak Ladder"),
    ("crimson", "Crimson Ladder"),
    ("warped", "Warped Ladder"),
    ("mangrove", "Mangrove Ladder"),
    ("bamboo", "Bamboo Ladder"),
    ("cherry", "Cherry Ladder"),
];

fn register_block(
    content: Content,
    registry: &mut Registry<'_>,
    material: &str,
    display_name: &str,
) -> Result<(), RegistrationError> {
    let path = format!("{material}_ladder");
    let model = format!("quark:block/{path}");
    let variants = std::array::from_fn::<_, 8, _>(|index| {
        let (facing, y) = [("north", 0), ("east", 90), ("south", 180), ("west", 270)][index / 2];
        let wet = index % 2 != 0;
        let properties = format!("facing={facing},waterlogged={wet}");
        let physical = format!("minecraft:ladder[{properties}]");
        (properties, physical, y)
    });
    let states = variants.each_ref().map(|(properties, physical, y)| State {
        properties,
        physical,
        model: &model,
        rotating_model: "",
        x: 0,
        y: *y,
        orientation: IDENTITY,
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: &format!("quark:{path}"),
            display_name,
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states: &states,
        },
        None,
    )
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let fire = block_fire::require().map_err(unavailable)?;
    let item_defaults = items::require_block_defaults().map_err(unavailable)?;
    let wood_fuel = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": 300i32}}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;

    for (wood, display_name) in WOODS {
        register_block(content, registry, wood, display_name)?;
        let id = format!("quark:{wood}_ladder");
        physics.set(
            registry,
            &id,
            0.4,
            0.4,
            false,
            &format!("minecraft:{wood}_planks"),
        )?;
        if !matches!(wood, "crimson" | "warped") {
            item_defaults.set(registry, &id, &wood_fuel)?;
            // Zeta's 5/20 fire checks use exactly SoundType.WOOD.
            if !matches!(wood, "bamboo" | "cherry") {
                fire.set(registry, &id, 5, 20, false, false)?;
            }
        }
    }

    const IRON_LADDER: &str = "quark:iron_ladder";
    register_block(content, registry, "iron", "Iron Ladder")?;
    physics.set(registry, IRON_LADDER, 0.8, 0.8, false, "minecraft:ladder")?;
    physics.set_sound_profile(
        registry,
        IRON_LADDER,
        SoundProfile {
            break_sound: "block.metal.break",
            step_sound: "block.ladder.step",
            place_sound: "block.metal.place",
            hit_sound: "block.metal.hit",
            fall_sound: "block.ladder.fall",
            volume: 1.0,
            pitch: 1.0,
        },
    )
}
