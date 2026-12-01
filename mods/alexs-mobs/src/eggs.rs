//! Spawn eggs registered by AMItemRegistry in the 1.22.9 release.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, WorldExtension},
    interaction::{self, UseOnBlock, UseResult},
    items::{self, Item},
    mobs,
};

const EGGS: &[(&str, &str, &str, &str)] = &[
    (
        "alexsmobs:spawn_egg_orca",
        super::pack6a::ORCA,
        "Orca Spawn Egg",
        "minecraft:item/dolphin_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_sunbird",
        super::pack6a::SUNBIRD,
        "Sunbird Spawn Egg",
        "minecraft:item/parrot_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_endergrade",
        super::pack6a::ENDERGRADE,
        "Endergrade Spawn Egg",
        "minecraft:item/pig_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_hammerhead_shark",
        super::pack6a::SHARK,
        "Hammerhead Shark Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_lobster",
        super::pack6a::LOBSTER,
        "Lobster Spawn Egg",
        "minecraft:item/cod_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_jerboa",
        super::jerboa::JERBOA,
        "Jerboa Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_gazelle",
        super::GAZELLE,
        "Gazelle Spawn Egg",
        "minecraft:item/sheep_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_roadrunner",
        super::desert::ROADRUNNER,
        "Roadrunner Spawn Egg",
        "minecraft:item/chicken_spawn_egg",
    ),
    (
        "alexsmobs:spawn_egg_rattlesnake",
        super::desert::RATTLESNAKE,
        "Rattlesnake Spawn Egg",
        "minecraft:item/rabbit_spawn_egg",
    ),
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    interaction::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    for &(id, _, display_name, model) in EGGS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_use_on_block(reg, use_egg)
}

fn use_egg(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(&(_, kind, _, _)) = EGGS.iter().find(|egg| egg.0 == context.item) else {
        return UseResult::Pass;
    };
    if context.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(context.face)) else {
        return UseResult::Fail;
    };
    let clicked = context.position;
    let adjacent = Pos {
        x: clicked.x + dx,
        y: clicked.y + dy,
        z: clicked.z + dz,
    };
    let empty = |pos| {
        context
            .world
            .collision_shape(pos)
            .is_some_and(|shape| shape.is_empty())
    };
    // An unavailable clicked shape is not evidence of a solid block.
    let Some(clicked_shape) = context.world.collision_shape(clicked) else {
        return UseResult::Fail;
    };
    let pos = if clicked_shape.is_empty() {
        clicked
    } else if empty(adjacent) {
        adjacent
    } else {
        return UseResult::Fail;
    };
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    if mobs::require()
        .ok()
        .and_then(|mobs| mobs.spawn(context.world, kind, at))
        .is_none()
    {
        return UseResult::Fail;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}
