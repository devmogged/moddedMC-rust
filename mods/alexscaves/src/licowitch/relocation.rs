//! Pinned 2.0.2 combat relocation: selector-time pursuit, body-time windup and
//! a saved cooldown. This is not the separate idle teleport goal.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{NavigationQuery, Vec3},
    content::{Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, MobAi, MobAiExtension},
};

const COOLDOWN: &str = "alexscaves:licowitch_teleport_cooldown";
const WINDUP: i32 = 40;

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CollisionShape)?;
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    mob_ai::require()?.require_extension(MobAiExtension::BoundedRoutes)
}

#[derive(Clone, Copy)]
struct Jump {
    destination: [f64; 3],
    start: i32,
}

#[derive(Default)]
pub(super) struct Pursuit {
    elapsed: u32,
    check_in: i32,
    jump: Option<Jump>,
}

impl Pursuit {
    pub(super) fn charging(&self) -> bool {
        self.jump.is_some()
    }

    pub(super) fn interrupt(&mut self) {
        self.elapsed = 0;
        self.check_in = 0;
        self.jump = None;
    }

    pub(super) fn tick_jump(&mut self, world: World<'_>, witch: Entity<'_>, ai: MobAi) -> bool {
        let Some(jump) = self.jump else {
            return false;
        };
        self.check_in = self.check_in.saturating_sub(1).max(0);
        ai.stop(witch);
        ai.strafe(witch, 0., 0.);
        if witch
            .age()
            .is_some_and(|now| now.saturating_sub(jump.start) >= WINDUP)
        {
            self.jump = None;
            // Recheck the captured cell, never chase the quarry's updated
            // position mid-windup or move into a new physical obstruction.
            if landing_clear(world, witch, jump.destination)
                && let Some(extra) = witch.world_random_int(300)
            {
                witch.set_position(jump.destination);
                set_cooldown(witch, 200 + extra);
            }
        }
        true
    }

    pub(super) fn pursue(
        &mut self,
        world: World<'_>,
        witch: Entity<'_>,
        ai: MobAi,
        quarry: [f64; 3],
    ) -> bool {
        self.check_in = self.check_in.saturating_sub(1).max(0);
        let eligible = self.elapsed > 200 && self.check_in == 0;
        self.elapsed = self.elapsed.saturating_add(1);
        if !eligible {
            return false;
        }
        let (Some(jitter), Some(age)) = (witch.world_random_int(40), witch.age()) else {
            return false;
        };
        self.check_in = 100 + jitter;
        let feet = quarry.map(f64::floor);
        let center = [feet[0] + 0.5, feet[1], feet[2] + 0.5];
        if cooldown(witch) > 0 || !landing_clear(world, witch, center) {
            return false;
        }
        let reachable = ai
            .navigation_route(
                witch,
                NavigationQuery {
                    target: Vec3(center),
                    max_nodes: u16::MAX,
                    avoid_water: false,
                },
            )
            .is_some_and(|route| close_path_end(feet, route.endpoint.0.map(f64::floor)));
        if reachable {
            return false;
        }
        self.jump = Some(Jump {
            destination: center,
            start: age,
        });
        ai.stop(witch);
        ai.strafe(witch, 0., 0.);
        true
    }
}

fn close_path_end(target: [f64; 3], endpoint: [f64; 3]) -> bool {
    (0..3)
        .map(|i| (target[i] - endpoint[i]).powi(2))
        .sum::<f64>()
        <= 3.
}

fn landing_clear(world: World<'_>, witch: Entity<'_>, to: [f64; 3]) -> bool {
    let (Some(body), Some(view)) = (witch.body(), witch.view()) else {
        return false;
    };
    let min: [f64; 3] = std::array::from_fn(|i| to[i] + body.min[i] - view.position[i]);
    let max: [f64; 3] = std::array::from_fn(|i| to[i] + body.max[i] - view.position[i]);
    let [lx, ly, lz] = min.map(|v| v.floor() as i32);
    let [hx, hy, hz] = max.map(|v| v.ceil() as i32);
    for x in lx..hx {
        for y in ly..hy {
            for z in lz..hz {
                let Some(shape) = world.collision_shape(Pos { x, y, z }) else {
                    return false;
                };
                let origin = [f64::from(x), f64::from(y), f64::from(z)];
                if shape.into_iter().any(|b| {
                    (0..3).all(|i| min[i] < origin[i] + b.max[i] && max[i] > origin[i] + b.min[i])
                }) {
                    return false;
                }
            }
        }
    }
    true
}

fn cooldown(witch: Entity<'_>) -> i32 {
    witch
        .opaque_data(COOLDOWN)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes.as_slice()).ok())
        .map_or(0, i32::from_le_bytes)
}

fn set_cooldown(witch: Entity<'_>, remaining: i32) {
    if remaining > 0 {
        witch.set_opaque_data(COOLDOWN, &remaining.to_le_bytes());
    } else {
        witch.set_opaque_data(COOLDOWN, &[]);
    }
}

pub(super) fn tick_cooldown(witch: Entity<'_>) {
    let left = cooldown(witch);
    if left > 0 {
        set_cooldown(witch, left - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_path_uses_the_inclusive_three_axis_squared_error() {
        assert!(close_path_end([-2., 4., 5.], [-1., 5., 6.]));
        assert!(!close_path_end([-2., 4., 5.], [-2., 6., 5.]));
    }
}
