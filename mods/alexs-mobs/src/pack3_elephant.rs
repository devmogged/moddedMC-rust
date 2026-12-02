//! Owner riding input and attachment for the elephant.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    interaction::{UseItem, UseMob, UseResult},
    mob_ai, mobs,
};

pub const KIND: &str = "alexsmobs:elephant";
const RIDER_CHARGE: &str = "alexsmobs:elephant_rider_charge";
const RIDER_FLING: &str = "alexsmobs:elephant_rider_fling";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Charge {
    prepare: u8,
    charging: u8,
    cooldown: u16,
}

impl Charge {
    fn load(mob: Entity<'_>) -> Self {
        match mob.data(RIDER_CHARGE).as_deref() {
            Some([prepare @ 0..=20, charging @ 0..=51, lo, hi]) => Self {
                prepare: *prepare,
                charging: *charging,
                cooldown: u16::from_le_bytes([*lo, *hi]),
            },
            _ => Self::default(),
        }
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let [lo, hi] = self.cooldown.to_le_bytes();
        mob.set_data(RIDER_CHARGE, &[self.prepare, self.charging, lo, hi])
    }

    fn advance(mut self, mounted: bool, hit: bool) -> Self {
        self.cooldown = self.cooldown.saturating_sub(1);
        if !mounted {
            if self.charging > 0 || self.prepare > 0 {
                self.cooldown = self.cooldown.max(200);
            }
            self.prepare = 0;
            self.charging = 0;
        } else if self.prepare > 0 {
            self.prepare -= 1;
            if self.prepare == 0 {
                self.charging = 1;
            }
        } else if self.charging > 0 {
            if hit {
                self.charging = 0;
                self.cooldown = 400;
            } else if self.charging >= 51 {
                self.charging = 0;
                self.cooldown = 200;
            } else {
                self.charging += 1;
            }
        }
        self
    }
}

pub(super) fn charge_pose(mob: Entity<'_>) -> bool {
    let state = Charge::load(mob);
    state.prepare > 0 || state.charging > 0
}

pub(super) fn cooling_down(mob: Entity<'_>) -> bool {
    Charge::load(mob).cooldown > 0
}

fn fling_elapsed(mob: Entity<'_>) -> Option<u8> {
    match mob.data(RIDER_FLING).as_deref() {
        Some([tick @ 0..=24]) => Some(*tick),
        _ => None,
    }
}

pub(super) fn fling_pose(mob: Entity<'_>) -> bool {
    fling_elapsed(mob).is_some()
}

fn fling_step(elapsed: u8) -> (Option<u8>, bool) {
    let next = elapsed + 1;
    ((next < 25).then_some(next), next == 15)
}

fn start_charge(world: World<'_>, mob: Entity<'_>, rider: Entity<'_>) -> bool {
    let (Ok(mobs), Some(now)) = (mobs::require(), world.game_time()) else {
        return false;
    };
    let state = Charge::load(mob);
    if state != Charge::default()
        || fling_pose(mob)
        || mobs.passengers(mob).first() != Some(&rider.id())
        || super::pack3::owner(mob).is_none_or(|owner| mobs.uuid(rider) != Some(owner))
        || super::pack3::variant(mob, "Tusked") == 0
        || !super::pack3::elephant_charge_available(mob, now)
    {
        return false;
    }
    if !(Charge {
        prepare: 20,
        ..state
    })
    .save(mob)
    {
        return false;
    }
    mobs.heal(mob, 2.);
    super::pack3_pouch::feed_sound(world, mob, "minecraft:entity.generic.eat");
    true
}

pub(super) fn use_wheat(context: &mut UseItem<'_>) -> UseResult {
    if context.item != "minecraft:wheat" || context.stack.count() == 0 {
        return UseResult::Pass;
    }
    let (Some(rider), Ok(mobs), Ok(entities)) =
        (context.player, mobs::require(), entities::require())
    else {
        return UseResult::Pass;
    };
    let Some(id) = rider.vehicle() else {
        return UseResult::Pass;
    };
    if entities.with_entity(context.world, id, |mob| {
        mobs.kind(mob) == Some(KIND) && start_charge(context.world, mob, rider)
    }) != Some(true)
    {
        return UseResult::Pass;
    }
    if mobs.game_mode(rider) != Some(1) {
        context.stack.shrink(1);
    }
    UseResult::Success
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(entities), Ok(ai), Ok(health)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mobs::require_health(),
    ) else {
        return;
    };
    let state = Charge::load(mob);
    if state == Charge::default() && !fling_pose(mob) {
        return;
    }
    let rider = mobs.passengers(mob).first().copied().and_then(|id| {
        entities
            .with_entity(world, id, |rider| {
                (rider.type_id() == "minecraft:player"
                    && super::pack3::owner(mob)
                        .is_some_and(|owner| mobs.uuid(rider) == Some(owner)))
                .then(|| mobs.last_hurt_mob(rider).map(|(id, _)| id))
            })
            .flatten()
    });
    let target = rider.flatten().filter(|id| *id != mob.id()).and_then(|id| {
        entities
            .with_entity(world, id, |target| {
                if mobs.health(target).is_some_and(|(hp, _)| hp > 0.)
                    && super::pack3::owner(mob).is_none_or(|owner| {
                        mobs.uuid(target) != Some(owner)
                            && super::pack3::owner(target) != Some(owner)
                    })
                {
                    let (a, b) = (mob.view()?, target.view()?);
                    Some((
                        id,
                        a.position
                            .into_iter()
                            .zip(b.position)
                            .map(|(x, y)| (x - y).powi(2))
                            .sum::<f64>(),
                    ))
                } else {
                    None
                }
            })
            .flatten()
    });
    let contact = target.filter(|(_, distance)| *distance < 2.1_f64.powi(2));
    let next = state.advance(rider.is_some(), contact.is_some());
    if !next.save(mob) {
        return;
    }
    if state.charging > 0
        && next.cooldown == 400
        && let Some((target, _)) = contact
    {
        super::pack3::launch_target(world, mob, target, 1., 0.7);
        let damage = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
            .unwrap_or(15.) as f32;
        ai.attack(world, mob, target, damage * 2.4);
    }
    if rider.is_none() {
        if fling_pose(mob) {
            mob.set_data(RIDER_FLING, &[]);
        }
    } else if let Some(elapsed) = fling_elapsed(mob) {
        let (next, strike) = fling_step(elapsed);
        let saved = match next {
            Some(tick) => mob.set_data(RIDER_FLING, &[tick]),
            None => mob.set_data(RIDER_FLING, &[]),
        };
        if saved
            && strike
            && let Some((target, _)) = target.filter(|(_, distance)| *distance < 8.5_f64.powi(2))
        {
            super::pack3::launch_target(world, mob, target, 1., 0.3);
            let damage = mobs::require_lifecycle()
                .ok()
                .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                .unwrap_or(15.) as f32;
            ai.attack(world, mob, target, damage);
        }
    } else if state.charging > 0 && target.is_some_and(|(_, distance)| distance < 100.) {
        mob.set_data(RIDER_FLING, &[0]);
    }
    if (state.charging > 0) != (next.charging > 0) {
        health.set_attribute(
            mob,
            "minecraft:movement_speed",
            if next.charging > 0 { 0.65 } else { 0.35 },
        );
    }
}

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

fn ridden_input(keys: i32) -> [f64; 3] {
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
    let (mobs, entities, ai) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
    );
    let owner = super::pack3::owner(mob)?;
    let rider = *mobs.passengers(mob).first()?;
    entities
        .with_entity(world, rider, |player| {
            if mobs.uuid(player) != Some(owner) || player.type_id() != "minecraft:player" {
                return None;
            }
            let keys = mobs.player_input(player)?;
            let input = ridden_input(keys);
            ai.stop(mob);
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
            Some(if Charge::load(mob).prepare > 0 {
                [0.; 3]
            } else {
                input
            })
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mounted_charge_prepares_then_times_out_or_hits() {
        let mut state = Charge {
            prepare: 20,
            ..Charge::default()
        };
        for _ in 0..19 {
            state = state.advance(true, false);
        }
        assert_eq!(state.prepare, 1);
        state = state.advance(true, false);
        assert_eq!(state.charging, 1);
        assert_eq!(state.advance(true, true).cooldown, 400);
        assert_eq!(state.advance(false, false).charging, 0);
        assert_eq!(state.advance(false, false).cooldown, 200);
        for _ in 0..50 {
            state = state.advance(true, false);
        }
        assert_eq!(state.charging, 51);
        assert_eq!(state.advance(true, false).cooldown, 200);
    }

    #[test]
    fn mounted_fling_strikes_once_at_source_tick() {
        assert_eq!(fling_step(13), (Some(14), false));
        assert_eq!(fling_step(14), (Some(15), true));
        assert_eq!(fling_step(15), (Some(16), false));
        assert_eq!(fling_step(24), (None, false));
    }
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
