//! The release's five linked Gossamer regions belong to one physical worm.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, EntityView, MultipartRegion},
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
};

use crate::{
    aquatic_goals::AnimalRandomSwim,
    tripodfish_perch::{self as swimmers, SwimAlarm},
};

pub(crate) const ID: &str = "alexscaves:gossamer_worm";
const WIDTHS: [f32; 5] = [1.1, 1.1, 1.0, 0.8, 0.6];
const LINKS: [f32; 5] = [1.0, 0.9, 0.8, 0.7, 0.6];
const HEIGHT: f64 = 0.5;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::Dimension)?;
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    mobs::require()?.require_extension(MobsExtension::MultipartRegions)?;
    mobs::require_lifecycle()?;
    mobs::require_behavior()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_steering()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, abi::MobNavigator::Swimming)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, ID, crate::mob_catalog::move_control)?;
    entities::require().map_err(missing)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Escape>(
        reg,
        &Goal {
            kind: ID,
            key: 0x7da3_7bc0_6c05_8e91,
            priority: 0,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<AnimalRandomSwim<3, 12, 20>>(
        reg,
        &Goal {
            kind: ID,
            key: 0x30af_88eb_51b7_2fca,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )
}

type Bodies = HashMap<(&'static str, i32), (i64, Body)>;
static BODIES: LazyLock<Mutex<Bodies>> = LazyLock::new(Mutex::default);

struct Body {
    cursor: usize,
    history: [[f32; 2]; 128],
    pitch: f32,
    yaw: f32,
    body_yaw: f32,
}

impl Body {
    fn new(yaw: f32) -> Self {
        Self {
            cursor: 127,
            history: [[0.0, yaw]; 128],
            pitch: 0.0,
            yaw,
            body_yaw: yaw,
        }
    }

    fn update(&mut self, view: EntityView, wet: bool) -> [MultipartRegion; 5] {
        self.body_yaw = crate::mob_catalog::turn(view.head_yaw, self.body_yaw, 4.0);
        self.yaw = crate::mob_catalog::turn(self.yaw, self.body_yaw, 10.0);
        self.cursor = (self.cursor + 1) & 127;
        self.history[self.cursor] = [self.pitch, self.yaw];
        // The released body records the old fish pitch before approaching the new one.
        let target_pitch = if wet {
            (view.motion[1] as f32 * 25.0).clamp(-1.4, 1.4) * -57.295_776_f32
        } else {
            0.0
        };
        self.pitch = crate::mob_catalog::turn(self.pitch, target_pitch, 1.0);
        let angles = std::array::from_fn(|i| self.history[(self.cursor + 128 - (i + 1) * 5) & 127]);
        regions(angles)
    }
}

fn regions(angles: [[f32; 2]; 5]) -> [MultipartRegion; 5] {
    let mut center = [0.0, HEIGHT / 2.0, 0.0];
    std::array::from_fn(|i| {
        let [pitch, yaw] = angles[i];
        let (sin_p, cos_p) = (-f64::from(pitch)).to_radians().sin_cos();
        let (sin_y, cos_y) = (-f64::from(yaw)).to_radians().sin_cos();
        let link = f64::from(LINKS[i]);
        center[0] -= link * cos_p * sin_y;
        center[1] -= link * sin_p;
        center[2] -= link * cos_p * cos_y;
        let radius = f64::from(WIDTHS[i]) / 2.0;
        MultipartRegion {
            min: [
                center[0] - radius,
                center[1] - HEIGHT / 2.0,
                center[2] - radius,
            ],
            max: [
                center[0] + radius,
                center[1] + HEIGHT / 2.0,
                center[2] + radius,
            ],
            damage_multiplier: 1.0,
        }
    })
}

pub(crate) fn body_tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(dimension), Some(now), Ok(native)) =
        (world.dimension_id(), world.game_time(), mobs::require())
    else {
        return;
    };
    let key = (dimension, mob.id());
    // A rebuilt cold head owns a fresh trail; there are no separately saved parts.
    if mob.flags() & ENTITY_ALIVE == 0 {
        BODIES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        native.set_multipart_regions(mob, &[]);
        return;
    }
    let (Some(view), Some(head)) = (mob.view(), mob.body()) else {
        return;
    };
    let wet = mob.water_contact().is_some_and(|contact| contact.0);
    let parts = {
        let mut bodies = BODIES.lock().unwrap_or_else(PoisonError::into_inner);
        if now.rem_euclid(128) == 0 {
            bodies
                .retain(|(dim, _), (last, _)| *dim != dimension || now.saturating_sub(*last) < 160);
        }
        let (last, body) = bodies
            .entry(key)
            .or_insert_with(|| (now, Body::new(view.body_yaw)));
        if now.saturating_sub(*last) > 1 {
            *body = Body::new(view.body_yaw);
        }
        *last = now;
        body.update(view, wet)
    };
    // The native region route replaces the ordinary hitbox for a projectile.
    // Keep the real head first so adding a tail cannot make the head unhittable.
    let regions: [MultipartRegion; 6] = std::array::from_fn(|index| {
        if index == 0 {
            MultipartRegion {
                min: std::array::from_fn(|axis| head.min[axis] - view.position[axis]),
                max: std::array::from_fn(|axis| head.max[axis] - view.position[axis]),
                damage_multiplier: 1.0,
            }
        } else {
            parts[index - 1]
        }
    });
    native.set_multipart_regions(mob, &regions);
}

#[derive(Default)]
struct Escape {
    target: Option<[f64; 3]>,
}

impl StatefulGoal for Escape {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        swimmers::swim_alarm(world, mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.target = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(SwimAlarm { origin, .. }), Some(view), Ok(ai)) = (
            swimmers::swim_alarm(world, mob),
            mob.view(),
            mob_ai::require(),
        ) else {
            return;
        };
        if self
            .target
            .is_none_or(|goal| swimmers::dist_sq(goal, view.position) < 6.0)
        {
            self.target = swimmers::flee_target(world, view.position, origin);
        }
        if let Some(at) = self.target {
            ai.walk_to(mob, at, f64::from(1.6_f32));
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_declining_regions_link_through_each_prior_center() {
        let flat = regions([[0.0, 0.0]; 5]);
        assert!((flat[0].min[2] + 1.55).abs() < 1e-6);
        assert!((flat[4].max[2] + 3.7).abs() < 1e-6);
        let elbow = regions([[0.0, 90.0], [0.0, 0.0], [90.0, 0.0], [0.0, 0.0], [0.0, 0.0]]);
        assert!((elbow[1].min[0] - 0.45).abs() < 1e-6);
        assert!((elbow[2].min[1] - 0.8).abs() < 1e-6);
        assert!((elbow[4].min[1] - 0.8).abs() < 1e-6);
    }
}
