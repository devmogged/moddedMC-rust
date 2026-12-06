//! Owner riding input and attachment for the elephant.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    interaction::{UseMob, UseResult},
    mob_ai, mobs,
};

pub const KIND: &str = "alexsmobs:elephant";

pub fn mount(click: &UseMob<'_>, item: &str) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(lifecycle)) = (
        click.mob,
        click.player,
        mobs::require(),
        mobs::require_lifecycle(),
    ) else {
        return UseResult::Pass;
    };
    if click.sneaking
        || item == "minecraft:name_tag"
        || super::pack3::owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid))
        || lifecycle.age(mob).is_none_or(|age| age < 0)
    {
        return UseResult::Pass;
    }
    if !mobs.passengers(mob).is_empty() {
        return UseResult::Fail;
    }
    if let Some(body) = mob.body() {
        mobs.set_seat_offset(mob, 0, [0., body.max[1] - body.min[1] - 0.05, 0.5]);
    }
    if player.start_riding(mob.id(), false) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub(super) fn ridden_input(keys: i32) -> [f64; 3] {
    let axis = |positive, negative| {
        f64::from(i32::from(keys & positive != 0) - i32::from(keys & negative != 0))
    };
    let forward = axis(mobs::PLAYER_INPUT_FORWARD, mobs::PLAYER_INPUT_BACKWARD);
    if forward == 0. {
        return [0.; 3];
    }
    let strafe = axis(mobs::PLAYER_INPUT_LEFT, mobs::PLAYER_INPUT_RIGHT);
    [
        strafe * 0.25,
        0.,
        forward * if forward < 0. { 0.25 } else { 0.5 },
    ]
}

pub fn travel(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    rider_movement(world, mob, super::pack3::owner(mob)?, false)
}

pub(super) fn rider_movement(
    world: World<'_>,
    mob: Entity<'_>,
    owner: [u8; 16],
    sprint: bool,
) -> Option<[f64; 3]> {
    let (mobs, entities, ai) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
    );
    let rider = *mobs.passengers(mob).first()?;
    entities
        .with_entity(world, rider, |player| {
            if mobs.uuid(player) != Some(owner) || player.registry_id() != "minecraft:player" {
                return None;
            }
            let keys = mobs.player_input(player)?;
            let input = ridden_input(keys);
            ai.stop(mob);
            if sprint {
                ai.set_sprinting(mob, input[2] != 0.);
            }
            if keys
                & (mobs::PLAYER_INPUT_FORWARD
                    | mobs::PLAYER_INPUT_BACKWARD
                    | mobs::PLAYER_INPUT_LEFT
                    | mobs::PLAYER_INPUT_RIGHT)
                != 0
            {
                let view = player.view()?;
                mob.change(&entities::EntityChange {
                    mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                    yaw: view.yaw,
                    body_yaw: view.yaw,
                    head_yaw: view.yaw,
                    ..Default::default()
                });
                mob.set_pitch(view.pitch * 0.25);
                mob.set_step_height(1.);
                ai.set_target(world, mob, None);
            }
            Some(input)
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rider_input_matches_source_forward_reverse_and_strafe() {
        assert_eq!(ridden_input(mobs::PLAYER_INPUT_LEFT), [0.; 3]);
        assert_eq!(
            ridden_input(mobs::PLAYER_INPUT_FORWARD | mobs::PLAYER_INPUT_LEFT),
            [0.25, 0., 0.5]
        );
        assert_eq!(
            ridden_input(mobs::PLAYER_INPUT_BACKWARD | mobs::PLAYER_INPUT_RIGHT),
            [-0.25, 0., -0.25]
        );
        assert_eq!(
            ridden_input(mobs::PLAYER_INPUT_FORWARD | mobs::PLAYER_INPUT_BACKWARD),
            [0.; 3]
        );
    }
}
