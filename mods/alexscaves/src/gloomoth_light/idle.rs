//! Ordinary (unlit) Gloomoth waypoints from the 2.0.2 flight goal.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    content::{World, WorldExtension},
    entities::{self, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs, worldgen_lookup,
};

use super::{GLOOMOTH, distance_sq, forlorn_light};

pub(super) fn supported() -> bool {
    worldgen_lookup::require().is_ok()
        && crate::CONTENT.get().is_some_and(|content| {
            [
                WorldExtension::BlockSolid,
                WorldExtension::FluidId,
                WorldExtension::Surface,
            ]
            .into_iter()
            .all(|ext| content.require_extension(ext).is_ok())
        })
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<FlyIdle>(
            reg,
            &Goal {
                kind: GLOOMOTH,
                key: 0x676c_6f6f_6d69_646c,
                priority: 3,
                controls: goal_control::MOVE,
            },
        )
}

#[derive(Clone, Copy)]
struct Destination {
    point: [f64; 3],
    landing: bool,
}

impl Destination {
    fn near_landing(self, at: [f64; 3]) -> bool {
        let [x, y, z] = self.point;
        self.landing
            && (-0.05..=3.).contains(&(at[1] - y))
            && (at[0] - x).powi(2) + (at[2] - z).powi(2) <= 0.75_f64.powi(2)
    }
}

#[derive(Default)]
struct FlyIdle {
    destination: Option<Destination>,
    path_grace: i64,
    next_choice: i64,
}

fn feet(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    Pos { x, y, z }
}

fn support_below(world: World<'_>, mut pos: Pos, bottom: i32) -> Option<Pos> {
    while pos.y > bottom && !world.block_solid(pos)? {
        pos.y -= 1;
    }
    Some(pos)
}

fn over_fluid_or_void(world: World<'_>, mut pos: Pos, bottom: i32) -> Option<bool> {
    static AIR: OnceLock<Option<[u32; 3]>> = OnceLock::new();
    let content = crate::CONTENT.get()?;
    let air = AIR
        .get_or_init(|| {
            Some([
                content.state("minecraft:air")?,
                content.state("minecraft:cave_air")?,
                content.state("minecraft:void_air")?,
            ])
        })
        .as_ref()?;
    // Sample the column in small loaded batches. Empty space does not require
    // any string lookups, even in a high chamber or in void.
    while pos.y > bottom {
        let len = usize::try_from((pos.y - bottom).min(16)).ok()?;
        let mut positions = [pos; 16];
        let mut states = [UNLOADED_STATE; 16];
        for (offset, p) in positions[..len].iter_mut().enumerate() {
            p.y -= offset as i32;
        }
        if !world.read(&positions[..len], &mut states[..len]) {
            return None;
        }
        for (&cell, &state) in positions[..len].iter().zip(&states) {
            if state == UNLOADED_STATE {
                return None;
            }
            if !air.contains(&state) {
                let desc = content.describe_state(state)?;
                return Some(
                    desc.split('[').next()? == "minecraft:vine"
                        || world.fluid_id(cell)? != "minecraft:empty",
                );
            }
        }
        pos.y -= len as i32;
    }
    Some(true)
}

fn choose(world: World<'_>, moth: Entity<'_>, at: [f64; 3]) -> Option<Destination> {
    let (bottom, top) = worldgen_lookup::require().ok()?.height_bounds(world)?;
    let [x, _, z] = at;
    let x = x + f64::from(moth.combat_random_int(10)? - 5);
    let z = z + f64::from(moth.combat_random_int(10)? - 5);
    let column = feet([x, at[1].clamp(f64::from(bottom), f64::from(top - 1)), z]);
    let floor = support_below(world, column, bottom)?;
    // The source takes the center of the block BELOW its downward solid lookup.
    let ground = f64::from(floor.y) - 0.5;
    let wanted_y = if world.can_see_sky(column) {
        ground + f64::from(4 + moth.combat_random_int(3)?)
    } else {
        let mut ceiling = Pos {
            y: floor.y + 1,
            ..floor
        };
        while ceiling.y < top && !world.block_solid(ceiling)? {
            ceiling.y += 1;
        }
        ground
            + (f64::from(ceiling.y) - ground) * f64::from(0.3 + moth.combat_random_float()? * 0.5)
    };
    let ray = world.clip_colliders(forlorn_light::eye_position(moth, at)?, [x, wanted_y, z])?;
    let point = if ray.hit {
        ray.location.0
    } else {
        [x, wanted_y, z]
    };
    if over_fluid_or_void(world, feet(at), bottom)? {
        let lift = f64::from(moth.combat_random_float()? * 8.);
        Some(Destination {
            point: [
                point[0],
                (point[1] + lift).min(f64::from(top - 1)),
                point[2],
            ],
            landing: false,
        })
    } else if moth.combat_random_int(20)? == 0 {
        let ground = support_below(world, feet(point), bottom)?;
        // A native flying path aims at the real standing surface, not the inside
        // of the full collision block addressed by Java's below-ground waypoint.
        let x = f64::from(ground.x) + 0.5;
        let z = f64::from(ground.z) + 0.5;
        let down = world.clip_colliders(
            [x, point[1].max(f64::from(ground.y + 1)), z],
            [x, f64::from(ground.y) - 0.1, z],
        )?;
        if !down.hit || down.face != 1 {
            return None;
        }
        Some(Destination {
            point: down.location.0,
            landing: true,
        })
    } else {
        Some(Destination {
            point,
            landing: false,
        })
    }
}

fn permitted(world: World<'_>, moth: Entity<'_>) -> bool {
    moth.vehicle().is_none()
        && moth.controlling_passenger().is_none()
        && mob_ai::require().is_ok_and(|ai| {
            ai.target(moth).is_none_or(|id| {
                entities::require()
                    .ok()
                    .and_then(|es| {
                        es.with_entity(world, id, |entity| mobs::require().ok()?.health(entity))
                            .flatten()
                    })
                    .is_none_or(|(health, _)| health <= 0.)
            })
        })
}

impl StatefulGoal for FlyIdle {
    fn can_start(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), moth.view()) else {
            return false;
        };
        if now < self.next_choice
            || !permitted(world, moth)
            || view.on_ground && moth.combat_random_int(4) != Some(0)
        {
            return false;
        }
        self.next_choice = now + 4;
        self.destination = choose(world, moth, view.position);
        self.destination.is_some()
    }

    fn start(&mut self, world: World<'_>, moth: Entity<'_>) {
        if let (Some(target), Ok(ai), Ok(mobs)) =
            (self.destination, mob_ai::require(), mobs::require())
        {
            mobs.set_no_gravity(moth, true);
            ai.walk_to(moth, target.point, 1.);
        }
        self.path_grace = world.game_time().unwrap_or(0) + 8;
    }

    fn should_continue(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        self.destination.zip(moth.view()).is_some_and(|(t, view)| {
            permitted(world, moth)
                && if t.landing {
                    !view.on_ground
                } else {
                    distance_sq(t.point, view.position) > 3.
                }
                && (t.near_landing(view.position)
                    || world.game_time().is_some_and(|now| now < self.path_grace)
                    || mob_ai::require().is_ok_and(|ai| ai.navigating(moth)))
        })
    }

    fn tick(&mut self, world: World<'_>, moth: Entity<'_>) {
        let (Some(t), Some(view), Ok(ai)) = (self.destination, moth.view(), mob_ai::require())
        else {
            return;
        };
        let distance = distance_sq(t.point, view.position);
        if t.landing
            && distance < 1.0
            && let Ok(mobs) = mobs::require()
        {
            // Let native gravity and collision own the final contact.
            ai.stop(moth);
            mobs.set_no_gravity(moth, false);
            return;
        }
        let bumped = moth.horizontal_collision() == Some(true)
            || !view.on_ground && moth.vertical_collision() == Some(true);
        if (bumped || distance > 100.)
            && let Some(now) = world.game_time().filter(|&now| now >= self.next_choice)
        {
            self.next_choice = now + 4;
            if let Some(next) = choose(world, moth, view.position) {
                self.destination = Some(next);
                self.path_grace = now + 8;
                if let Ok(mobs) = mobs::require() {
                    mobs.set_no_gravity(moth, true);
                }
                ai.walk_to(moth, next.point, 1.);
            }
        }
    }

    fn stop(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.destination = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(moth);
        }
        if moth.vehicle().is_none()
            && moth.view().is_some_and(|v| v.on_ground)
            && let Ok(mobs) = mobs::require()
        {
            mobs.set_no_gravity(moth, false);
        }
    }
}
