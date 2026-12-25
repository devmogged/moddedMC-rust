//! Released Arm cooking point: both native Campfires are deposit-only.
use fastnbt::Value;
use moddedmc_api::{Pos, containers, content::World, multi_entity_cas::Participant};

use super::{Arm, Context, count, paid_hand, with_count};

pub(super) fn matches(state: u32) -> bool {
    containers::require_campfire_inputs().is_ok_and(|api| api.matches(state))
}

pub(super) fn offer(world: World<'_>, position: Pos, item: &Value) -> Option<Vec<u8>> {
    if count(item) <= 0 {
        return None;
    }
    let state = world.block_state(position)?;
    let Value::Compound(food) = with_count(item, 1) else {
        return None;
    };
    let ingredient = moddedmc_block_components::stack_images::native_image(food)?;
    containers::require_campfire_inputs()
        .ok()?
        .accepts(world, position, state, &ingredient)
        .then_some(ingredient)
}

pub(super) fn put(setup: &Context<'_>, target: Pos, item: &Value, next: &Arm) -> bool {
    let world = setup.world;
    let (Some(state), Some(ingredient), Some((expected, replacement)), Ok(api)) = (
        world.block_state(target),
        offer(world, target, item),
        paid_hand(setup, Some(item), next),
        containers::require_campfire_inputs(),
    ) else {
        return false;
    };
    api.insert(
        world,
        target,
        state,
        &ingredient,
        Participant {
            position: setup.pos,
            expected: &expected,
            replacement: &replacement,
        },
    )
}
