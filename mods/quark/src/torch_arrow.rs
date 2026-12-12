//! Quark's TorchArrow uses ordinary arrow motion, pickup and enchantments.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_NEUTRAL},
    entities::Entity,
    items, mobs,
};

const ID: &str = "quark:torch_arrow";
const MODULE: &str = "torch-arrows.json";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled(MODULE) {
        items::require_arrow_ammo()?;
        effects::require()?.require_arrow_lifecycle()?;
        mobs::require()?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::ClipColliders)?;
        content.require_extension(WorldExtension::ReplaceForEntity)?;
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !crate::module_enabled(MODULE) {
        return Ok(());
    }
    items::require_arrow_ammo()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .bind(reg, ID, 1.0, 0.6, |_, _| {})?;
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .arrow_lifecycle(reg, ID, tick, impact)
}

fn impact(world: World<'_>, arrow: Entity<'_>, target: Option<Entity<'_>>) -> bool {
    if target.is_some() {
        // Let the native hit handle fire immunity, failed damage and knockback.
        if let Ok(mobs) = mobs::require() {
            mobs.set_on_fire(arrow, 20);
        }
        return false;
    }
    place(world, arrow).is_some()
}

fn place(world: World<'_>, arrow: Entity<'_>) -> Option<()> {
    let view = arrow.view()?;
    // The arrow is already at contact. Clip across that point for the exact
    // support face, including partial blocks and shallow-angle hits.
    let from = std::array::from_fn(|i| view.position[i] - view.motion[i] * 0.001);
    let to = std::array::from_fn(|i| view.position[i] + view.motion[i] * 0.001);
    let hit = world
        .clip_colliders(from, to)
        .filter(|hit| hit.hit && !hit.inside)?;
    let (pos, selector) = match hit.face {
        1 => (hit.block.offset(0, 1, 0), "minecraft:torch"),
        2 => (
            hit.block.offset(0, 0, -1),
            "minecraft:wall_torch[facing=north]",
        ),
        3 => (
            hit.block.offset(0, 0, 1),
            "minecraft:wall_torch[facing=south]",
        ),
        4 => (
            hit.block.offset(-1, 0, 0),
            "minecraft:wall_torch[facing=west]",
        ),
        5 => (
            hit.block.offset(1, 0, 0),
            "minecraft:wall_torch[facing=east]",
        ),
        _ => return None,
    };
    let state = crate::CONTENT.get()?.state(selector)?;
    let previous = world.block_state(pos)?;
    if !world.can_survive(pos, state)?
        || !world.replace_for_entity(arrow, pos, previous, state, false)
    {
        return None;
    }
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            view.position,
            "minecraft:block.wood.place",
            SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
    Some(())
}

fn tick(world: World<'_>, arrow: Entity<'_>, impacted: bool) {
    if impacted || arrow.age().is_none_or(|age| age <= 2) {
        return;
    }
    let (Some(view), Ok(effects)) = (arrow.view(), effects::require()) else {
        return;
    };
    let mut random = rand::rng();
    for i in 0..6 {
        let pos = std::array::from_fn(|axis| {
            view.position[axis] - view.motion[axis] * (f64::from(i) / 6.0)
                + rand::Rng::random_range(&mut random, -0.05..0.05)
        });
        let velocity = view
            .motion
            .map(|v| rand::Rng::random_range(&mut random, -0.015..0.015) - v * 0.08);
        effects.particles(world, "minecraft:flame", pos, velocity, 1.0, 0);
    }
}
