//! The released idle Vesper flight and ceiling-seeking goal.

use moddedmc_api::{
    Pos,
    content::World,
    entities::Entity,
    mob_ai::{self, StatefulGoal},
    mobs::{self, MobMoveTarget},
    worldgen_lookup,
};

use super::{FLAP, Flight, play, retained};
use crate::forlorn_spawns::{
    can_roost_at, is_air, pose_ceiling, set_vesper_ceiling, vesper_is_roosting,
};

#[derive(Default)]
pub(super) struct Ambient {
    flight: Flight,
    airborne_since: Option<i64>,
    destination: Option<[f64; 3]>,
    roost: Option<Pos>,
    wants_to_hang: bool,
    next_hang_check: i64,
    next_flap: i64,
}

fn floor(world: World<'_>, origin: Pos, bottom: i32) -> Option<i32> {
    let mut pos = origin;
    let solid_or_fluid = |pos| -> Option<bool> {
        Some(world.block_solid(pos)? || world.fluid_id(pos)? != "minecraft:empty")
    };
    // An open origin makes Java scan up and then back down the same open
    // cells. The first support below it and the fact that it rose are enough.
    let risen = !solid_or_fluid(pos)?;
    if !risen {
        pos.y -= 1;
    }
    while pos.y > bottom && !solid_or_fluid(pos)? {
        pos.y -= 1;
    }
    Some(pos.y + if risen { 1 } else { -1 })
}

fn eyes(mob: Entity<'_>, mut position: [f64; 3]) -> Option<[f64; 3]> {
    position[1] += mob.eye_height()?;
    Some(position)
}

fn flight_destination(world: World<'_>, mob: Entity<'_>, origin: [f64; 3]) -> Option<[f64; 3]> {
    let (bottom, top) = worldgen_lookup::require().ok()?.height_bounds(world)?;
    let x = origin[0] + f64::from(mob.combat_random_int(26)? - 13);
    let z = origin[2] + f64::from(mob.combat_random_int(26)? - 13);
    let base = Pos::from_coords([x, origin[1].clamp(f64::from(bottom), f64::from(top - 1)), z]);
    let ground = f64::from(floor(world, base, bottom)?) + 0.5;
    let y = if world.can_see_sky(base) {
        ground + f64::from(4 + mob.combat_random_int(3)?)
    } else {
        let mut ceiling = Pos {
            y: ground.floor() as i32 + 2,
            ..base
        };
        while ceiling.y < top && !world.block_solid(ceiling)? {
            ceiling.y += 1;
        }
        ground + (f64::from(ceiling.y) - ground) * f64::from(0.3 + mob.combat_random_float()? * 0.5)
    };
    let choice = [x, y, z];
    let ray = world.clip_colliders(eyes(mob, origin)?, choice)?;
    Some(if ray.hit { ray.location.0 } else { choice })
}

fn roost_destination(world: World<'_>, mob: Entity<'_>, origin: [f64; 3]) -> Option<Pos> {
    let (_, top) = worldgen_lookup::require().ok()?.height_bounds(world)?;
    let start = Pos::from_coords(origin);
    let eye = eyes(mob, origin)?;
    let mut accepted = None;
    // The release constructs a separate random stream, samples 15 columns and
    // keeps the last admissible one rather than the closest ceiling.
    for _ in 0..15 {
        let mut ceiling = Pos {
            x: start.x + rand::random_range(-7..7),
            z: start.z + rand::random_range(-7..7),
            ..start
        };
        if is_air(world, ceiling) != Some(true) {
            continue;
        }
        while ceiling.y < top && is_air(world, ceiling) == Some(true) {
            ceiling.y += 1;
        }
        if f64::from(ceiling.y) <= origin[1] - 1. || !can_roost_at(world, ceiling) {
            continue;
        }
        let center = ceiling.center();
        // The ceiling itself may be the first collider.
        if world.clip_colliders(eye, center).is_some_and(|ray| {
            !ray.hit || ray.block == ceiling || is_air(world, ray.block) == Some(true)
        }) {
            accepted = Some(ceiling);
        }
    }
    accepted
}

fn approaching(ceiling: Pos, origin: [f64; 3]) -> bool {
    let [x, y, z] = ceiling.center();
    let dy = y - origin[1];
    (0.0..=4.).contains(&dy) && (x - origin[0]).powi(2) + (z - origin[2]).powi(2) < 4.
}

fn eligible(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.vehicle().is_none()
        && mob.controlling_passenger().is_none()
        && retained(mob).is_none()
        && !vesper_is_roosting(mob)
        && !super::is_grounded(world, mob)
}

impl StatefulGoal for Ambient {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), mob.view()) else {
            return false;
        };
        if !eligible(world, mob)
            || (self.airborne_since.is_none() && mob.combat_random_int(70) != Some(0))
        {
            return false;
        }
        self.wants_to_hang = self.airborne_since.is_some_and(|start| now - start > 300);
        self.roost = self
            .wants_to_hang
            .then(|| roost_destination(world, mob, view.position))
            .flatten();
        self.destination = self
            .roost
            .zip(mob.body())
            .map(|(ceiling, body)| {
                let [x, _, z] = ceiling.center();
                [
                    x,
                    f64::from(ceiling.y) - (body.max[1] - body.min[1]) - 0.02,
                    z,
                ]
            })
            .or_else(|| flight_destination(world, mob, view.position));
        self.destination.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        world.game_time().is_some_and(|_| {
            eligible(world, mob)
                && (self.wants_to_hang || self.airborne_since.is_some())
                && (mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
                    || self.roost.zip(mob.view()).is_some_and(|(ceiling, view)| {
                        approaching(ceiling, view.position) && can_roost_at(world, ceiling)
                    }))
        })
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Some(destination), Ok(ai)) =
            (world.game_time(), self.destination, mob_ai::require())
        else {
            return;
        };
        if self.airborne_since.is_none() {
            self.airborne_since = Some(now);
            self.next_flap = now;
        }
        self.next_hang_check = now;
        self.flight.set(mob, ai, true);
        ai.walk_to(mob, destination, 1.);
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Some(view), Ok(ai)) = (world.game_time(), mob.view(), mob_ai::require())
        else {
            return;
        };
        if self.wants_to_hang && now > self.next_hang_check {
            let Some(delay) = mob.combat_random_int(5) else {
                return;
            };
            self.next_hang_check = now + 6 + i64::from(delay);
            if let Some(ceiling) = pose_ceiling(mob).filter(|&cell| can_roost_at(world, cell)) {
                self.flight.set(mob, ai, false);
                ai.stop(mob);
                set_vesper_ceiling(mob, ceiling);
                if let Ok(native) = mobs::require() {
                    native.set_no_gravity(mob, true);
                }
                self.airborne_since = None;
                return;
            }
        }
        if let Some(ceiling) = self.roost
            && approaching(ceiling, view.position)
            && can_roost_at(world, ceiling)
        {
            // The native path ends at a discrete air node below the block.
            // On the last short approach request the same ceiling center as
            // the release; collision and posAbove decide actual attachment.
            ai.stop(mob);
            super::move_control(
                mob,
                Some(MobMoveTarget {
                    position: ceiling.center(),
                    speed: 1.,
                }),
            );
        }
        if view.on_ground && self.airborne_since.is_some_and(|start| now - start > 40) {
            self.flight.set(mob, ai, false);
            self.airborne_since = None;
        } else if now >= self.next_flap {
            self.next_flap = now + 10;
            play(world, mob, FLAP, 1.);
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            if self.wants_to_hang {
                ai.stop(mob);
            }
            if world
                .game_time()
                .is_some_and(|_| !eligible(world, mob) && !vesper_is_roosting(mob))
            {
                self.flight.set(mob, ai, false);
                self.airborne_since = None;
            }
        }
        self.wants_to_hang = false;
        self.destination = None;
        self.roost = None;
    }
}
