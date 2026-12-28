//! Quark variant and iron ladders, and EnhancedLaddersModule downward placement.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_fire,
    block_physics::{BlockPhysics, SoundProfile},
    content::{Block, Content, State, WorldExtension},
    effects::{self, SOUND_BLOCKS},
    interaction::PreUseRay,
    items, resources, tags, worldgen_lookup,
};

use crate::{CONTENT, IDENTITY, exchange, module_enabled};

static DROP_DOWN: OnceLock<()> = OnceLock::new();
static FREESTANDING: OnceLock<bool> = OnceLock::new();

const LADDER_MEMBERS: &str = "moddedmc:tags/block/freestanding_ladder_members.json";
const LADDER_ENABLED: &str = "moddedmc:tags/block/freestanding_ladders.json";
const RELEASED_BLOCK_TAG: &str = "quark:tags/block/ladders.json";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let config = std::fs::read(moddedmc_api::data_dir().join("enhanced-ladders.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    resources::require()?.require_pack_resource_filter()?;
    let disabled = |key| {
        config
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(serde_json::Value::as_bool)
            == Some(false)
    };
    let enabled = !disabled("enabled");
    let _ = FREESTANDING.set(enabled && !disabled("allowFreestanding"));
    if !enabled || disabled("allowDroppingDown") {
        return Ok(());
    }
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::Survival)?;
    exchange::require_placement()?;
    tags::require()?;
    effects::require()?;
    worldgen_lookup::require()?;
    let _ = DROP_DOWN.set(());
    Ok(())
}

pub(crate) fn click(ray: &PreUseRay<'_>) -> bool {
    let Some((pos, _)) = ray.block else {
        return false;
    };
    if DROP_DOWN.get().is_none() || !ray.may_build || ray.stack_nbt.is_empty() {
        return false;
    }
    let Some(item) = crate::item_id(ray.stack_nbt) else {
        return false;
    };
    if !tags::require().is_ok_and(|tags| tags.contains("item", "quark:ladders", &item)) {
        return false;
    }
    let Some(state) = ray.world.block_state(pos) else {
        return false;
    };
    if CONTENT.get().and_then(|c| c.block_item(state)).as_deref() != Some(&item) {
        return false;
    }
    // Quark cancels the matching interaction before it checks for room below.
    extend(ray, pos, state);
    true
}

fn extend(ray: &PreUseRay<'_>, mut pos: Pos, mut last: u32) -> Option<()> {
    let content = CONTENT.get()?;
    let first = content.describe_state(last)?;
    let (block, properties) = first.split_once('[')?;
    if !properties.contains("waterlogged=") {
        return None;
    }
    let (bottom, _) = worldgen_lookup::require().ok()?.height_bounds(ray.world)?;
    while pos.y > bottom {
        pos.y -= 1;
        let target = ray.world.block_state(pos)?;
        let selector = content.describe_state(target)?;
        let id = selector.split('[').next()?;
        if id == block {
            last = target;
            continue;
        }
        let wet = id == "minecraft:water";
        if (!wet && !crate::is_air(target)) || !ray.world.can_survive(pos, last)? {
            return None;
        }
        let next = exchange::with_water(last, wet)?;
        exchange::place_one(
            ray.world,
            ray.player,
            ray.main_hand,
            ray.stack_nbt,
            exchange::cell(pos, target, next),
        )?;
        effects::require().ok()?.play_sound(
            ray.world,
            [pos.x, pos.y, pos.z].map(f64::from),
            "minecraft:block.ladder.place",
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
        return Some(());
    }
    None
}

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
    let id = format!("quark:{path}");
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name,
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states: &states,
        },
        None,
    )?;
    content.set_block_entityless(registry, &id)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let variants = module_enabled("variant-ladders.json");
    let freestanding = *FREESTANDING
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !variants {
        // The released block tag belongs to the conditional Variant Ladders
        // pack. Preserve unopted native support behavior when that pack is off.
        for resource in [RELEASED_BLOCK_TAG, LADDER_MEMBERS, LADDER_ENABLED] {
            resources.disable_pack_resource(registry, resource)?;
        }
    } else if !freestanding {
        // The membership still selects ordinary backed-only support.
        resources.disable_pack_resource(registry, LADDER_ENABLED)?;
    }
    if variants {
        for (wood, display_name) in WOODS {
            register_wood(
                content,
                physics,
                registry,
                wood,
                display_name,
                &format!("minecraft:{wood}_planks"),
            )?;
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

pub(crate) fn register_wood(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    wood: &str,
    display_name: &str,
    sound: &str,
) -> Result<(), RegistrationError> {
    register_block(content, registry, wood, display_name)?;
    let id = format!("quark:{wood}_ladder");
    physics.set(registry, &id, 0.4, 0.4, false, sound)?;
    if !matches!(wood, "crimson" | "warped") {
        let unavailable = |_| RegistrationError::InvalidDefinition;
        let fuel = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {"minecraft:cooking_fuel": {"burn_time": 300i32}}
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        items::require_block_defaults()
            .map_err(unavailable)?
            .set(registry, &id, &fuel)?;
        // Zeta's 5/20 fire checks use exactly SoundType.WOOD.
        if !matches!(wood, "bamboo" | "cherry") {
            block_fire::require()
                .map_err(unavailable)?
                .set(registry, &id, 5, 20, false, false)?;
        }
    }
    Ok(())
}
