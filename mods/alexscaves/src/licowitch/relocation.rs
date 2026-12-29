//! Pinned 2.0.2 Licowitch relocation: separate selector choices share the
//! same native body-time windup, landing and cooldown.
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
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::CollisionBox)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let ai = mob_ai::require()?;
    ai.require_native_panic_state()?;
    ai.require_extension(MobAiExtension::BoundedRoutes)
}

#[derive(Clone, Copy)]
pub(super) struct Jump {
    destination: [f64; 3],
    start: i32,
}

impl Jump {
    pub(super) fn new(witch: Entity<'_>, destination: [f64; 3]) -> Option<Self> {
        Some(Self {
            destination,
            start: witch.age()?,
        })
    }

    /// True when the body finishes at the captured point or refuses an unsafe landing.
    pub(super) fn step(self, world: World<'_>, witch: Entity<'_>, ai: MobAi) -> bool {
        ai.stop(witch);
        ai.strafe(witch, 0., 0.);
        if !witch.age().is_some_and(|now| self.ready(now)) {
            return false;
        }
        if landing_clear(world, witch, self.destination)
            && let Some(extra) = witch.world_random_int(300)
        {
            witch.set_position(self.destination);
            set_cooldown(witch, 200 + extra);
        }
        true
    }

    fn ready(self, age: i32) -> bool {
        age.saturating_sub(self.start) >= WINDUP
    }
}

pub(super) fn bowl_landing(bowl: Pos, side: i32) -> Option<[f64; 3]> {
    // ACMath.HORIZONTAL_DIRECTIONS: north, east, south, west. Choose
    // once per reach check; no searching for a more convenient side.
    let [dx, dz] = *[[0., -1.], [1., 0.], [0., 1.], [-1., 0.]].get(usize::try_from(side).ok()?)?;
    Some([
        f64::from(bowl.x) + 0.5 + dx,
        f64::from(bowl.y),
        f64::from(bowl.z) + 0.5 + dz,
    ])
}

pub(super) fn can_reach(witch: Entity<'_>, ai: MobAi, feet: [f64; 3]) -> bool {
    ai.navigation_route(
        witch,
        NavigationQuery {
            target: Vec3([feet[0] + 0.5, feet[1], feet[2] + 0.5]),
            max_nodes: u16::MAX,
            avoid_water: false,
        },
    )
    .is_some_and(|route| close_path_end(feet, route.endpoint.0.map(f64::floor)))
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
        if jump.step(world, witch, ai) {
            self.jump = None;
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
        let Some(jitter) = witch.world_random_int(40) else {
            return false;
        };
        self.check_in = 100 + jitter;
        let feet = quarry.map(f64::floor);
        let center = [feet[0] + 0.5, feet[1], feet[2] + 0.5];
        if cooldown(witch) > 0 || !landing_clear(world, witch, center) {
            return false;
        }
        if can_reach(witch, ai, feet) {
            return false;
        }
        self.jump = Jump::new(witch, center);
        if self.jump.is_none() {
            return false;
        }
        ai.stop(witch);
        ai.strafe(witch, 0., 0.);
        true
    }
}

fn raised_land(sample: [f64; 3]) -> Option<[f64; 3]> {
    let landing = [sample[0], sample[1] + 1., sample[2]];
    landing.into_iter().all(f64::is_finite).then_some(landing)
}

/// The idle cooking goal's released stop samples native LandRandomPos once
/// and raises the chosen point one block. Admit the ordinary empty landing
/// here; other entity obstruction classifications remain separate.
pub(super) fn idle_cook_landing(
    world: World<'_>,
    witch: Entity<'_>,
    ai: MobAi,
) -> Option<[f64; 3]> {
    let landing = raised_land(ai.sample_land_pos(witch, 12, 8, None)?)?;
    let body = witch.body()?;
    let view = witch.view()?;
    let min: [f64; 3] = std::array::from_fn(|i| landing[i] + body.min[i] - view.position[i]);
    let max: [f64; 3] = std::array::from_fn(|i| landing[i] + body.max[i] - view.position[i]);
    if !min.into_iter().chain(max).all(f64::is_finite)
        || !(0..3).all(|i| min[i] < max[i])
        || !landing_clear(world, witch, landing)
    {
        return None;
    }
    entities::require()
        .ok()?
        .entities_in(world, min, max, witch.id())
        .is_empty()
        .then_some(landing)
}

fn close_path_end(target: [f64; 3], endpoint: [f64; 3]) -> bool {
    (0..3)
        .map(|i| (target[i] - endpoint[i]).powi(2))
        .sum::<f64>()
        <= 3.
}

pub(super) fn landing_clear(world: World<'_>, witch: Entity<'_>, to: [f64; 3]) -> bool {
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

pub(super) fn cooldown(witch: Entity<'_>) -> i32 {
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
    fn idle_cooking_stop_raises_only_the_native_sample() {
        assert_eq!(raised_land([-2.5, 149., 7.5]), Some([-2.5, 150., 7.5]));
        assert_eq!(raised_land([f64::NAN, 149., 7.5]), None);
    }

    #[test]
    fn source_path_uses_the_inclusive_three_axis_squared_error() {
        assert!(close_path_end([-2., 4., 5.], [-1., 5., 6.]));
        assert!(!close_path_end([-2., 4., 5.], [-2., 6., 5.]));
    }

    #[test]
    fn released_route_landing_uses_one_cardinal_cell_and_exact_body_age() {
        let bowl = Pos { x: -3, y: 9, z: 8 };
        assert_eq!(bowl_landing(bowl, 0), Some([-2.5, 9., 7.5]));
        assert_eq!(bowl_landing(bowl, 1), Some([-1.5, 9., 8.5]));
        assert_eq!(bowl_landing(bowl, 2), Some([-2.5, 9., 9.5]));
        assert_eq!(bowl_landing(bowl, 3), Some([-3.5, 9., 8.5]));
        assert_eq!(bowl_landing(bowl, 4), None);
        let jump = Jump {
            destination: [-1.5, 9., 8.5],
            start: 190,
        };
        assert!(!jump.ready(229));
        assert!(jump.ready(230));
    }
}
