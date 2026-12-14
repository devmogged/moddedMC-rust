//! Spawn eggs registered by AMItemRegistry in the 1.22.9 release.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, WorldExtension},
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
};

use crate::release_eggs;

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
    release_eggs::require()
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    release_eggs::register_items(reg)?;
    release_eggs::bind(reg)?;
    let interaction = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction.on_pre_use_on_block(reg, guard_egg_placement)?;
    interaction.on_use_on_block(reg, use_item)
}

fn use_item(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item == super::anthill::PUPA {
        return super::anthill::use_pupa(context);
    }
    if context.item == super::skunk_spray::BOTTLE {
        return super::skunk_spray::bottle_place(context);
    }
    if context.item == super::flutter::POT {
        return super::flutter::empty_pot(context);
    }
    if context.item == super::mudskipper::BUCKET {
        return super::mudskipper::empty_bucket(context);
    }
    if super::catfish::is_bucket(context.item) {
        return super::catfish::empty_bucket(context);
    }
    if context.item == super::cosmic_cod::BUCKET {
        return super::cosmic_cod::empty_bucket(context);
    }
    if context.item == super::enderiophage_rocket::ITEM {
        return super::enderiophage_rocket::use_on_block(context);
    }
    if context.item == super::platypus::BUCKET {
        return super::platypus::empty_bucket(context);
    }
    if context.item == super::terrapin::BUCKET {
        return super::terrapin::empty_bucket(context);
    }
    if context.item == super::straddleboard::ITEM {
        return super::straddleboard::use_on_block(context);
    }
    UseResult::Pass
}

fn guard_egg_placement(context: &mut UseOnBlock<'_>) -> UseResult {
    if !release_eggs::EGGS
        .iter()
        .any(|egg| egg.item.id == context.item)
        || egg_position(context).is_some()
    {
        return UseResult::Pass;
    }
    // Native block use skips clearance, but reconfiguring a spawner needs no free space.
    let mut state = [content::UNLOADED_STATE];
    if context.world.read(&[context.position], &mut state)
        && content::require()
            .ok()
            .and_then(|content| content.describe_state(state[0]))
            .is_some_and(|state| {
                matches!(
                    state.split('[').next(),
                    Some("minecraft:spawner" | "minecraft:trial_spawner")
                )
            })
    {
        return UseResult::Pass;
    }
    UseResult::Fail
}

fn egg_position(context: &UseOnBlock<'_>) -> Option<Pos> {
    let &[dx, dy, dz] = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(context.face))?;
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
    if context.world.collision_shape(clicked)?.is_empty() {
        Some(clicked)
    } else {
        empty(adjacent).then_some(adjacent)
    }
}
