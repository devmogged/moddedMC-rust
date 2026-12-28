//! Physical light acquisition and the 2.0.2 flying orbit.

mod idle;
mod repellent;
mod wingbeats;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::MobNavigator,
    content::World,
    effects,
    entities::Entity,
    equipment,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs::{self, MobMoveTarget},
};

use crate::{
    forlorn_light::{self, Scan, Search},
    underzealot::GLOOMOTH,
};

const TAG: &str = "alexscaves:gloomoth_light_sources";
const APPROACH_LIMIT: i64 = 1_200;

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if repellent::supported() || idle::supported() {
        let missing = |_| RegistrationError::InvalidDefinition;
        mob_ai::require().map_err(missing)?.configure_navigator(
            reg,
            GLOOMOTH,
            MobNavigator::Flying,
        )?;
        mobs::require_behavior()
            .map_err(missing)?
            .configure_move_control(reg, GLOOMOTH, crate::mob_catalog::move_control)?;
    }
    if repellent::supported() {
        repellent::register(reg)?;
    }
    if idle::supported() {
        idle::register(reg)?;
    }
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .require_entity_sound()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    goals.add::<wingbeats::Wingbeats>(
        reg,
        &Goal {
            kind: GLOOMOTH,
            key: 0x676c_6f6f_6d61_7564,
            priority: 6,
            controls: 0,
        },
    )?;
    goals.add::<OrbitLight>(
        reg,
        &Goal {
            kind: GLOOMOTH,
            key: 0x676c_6f6f_6d6c_6974,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

pub(crate) fn set_flying(moth: Entity<'_>, active: bool) {
    wingbeats::set_flying(moth, active);
}

#[derive(Default)]
struct OrbitLight {
    search: Option<Search>,
    next: i64,
    previous_candidate: Option<Pos>,
    active: Option<Flight>,
}

type Actor = [u8; 16];

fn acquired_lights<T>(f: impl FnOnce(&mut HashMap<Actor, Pos>) -> T) -> T {
    static ACTIVE: OnceLock<Mutex<HashMap<Actor, Pos>>> = OnceLock::new();
    let mut entries = ACTIVE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut entries)
}

/// The actual light a living moth has reached for its active orbit, not just
/// a luminous block a predator happens to find nearby.
pub(crate) fn selected_light(world: World<'_>, moth: Entity<'_>) -> Option<Pos> {
    let owner = mobs::require().ok()?.uuid(moth)?;
    let pos = acquired_lights(|entries| entries.get(&owner).copied())?;
    forlorn_light::eligible(world.block_state(pos)?, TAG).then_some(pos)
}

#[derive(Default)]
struct LightLease(Option<Actor>);

impl LightLease {
    fn acquire(&mut self, moth: Entity<'_>, light: Pos) {
        if let Some(id) = mobs::require().ok().and_then(|api| api.uuid(moth)) {
            acquired_lights(|active| active.insert(id, light));
            self.0 = Some(id);
        }
    }
}

impl Drop for LightLease {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            acquired_lights(|active| active.remove(&id));
        }
    }
}

struct Flight {
    lease: LightLease,
    light: Pos,
    acquired: bool,
    waypoint: Option<[f64; 3]>,
    until: i64,
}

pub(crate) fn steer(moth: Entity<'_>, target: Option<MobMoveTarget>) -> bool {
    if let Some(target) = target {
        crate::mob_catalog::approach(moth, target, f64::from(0.05_f32), 0.7);
        true
    } else {
        false
    }
}

fn allowed(moth: Entity<'_>) -> bool {
    moth.vehicle().is_none()
        && equipment::require().is_ok_and(|eq| eq.living_held_item(moth, true).is_none())
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn orbit_position(world: World<'_>, center: [f64; 3], from: [f64; 3]) -> Option<[f64; 3]> {
    for _ in 0..8 {
        let radius = f64::from(world.random_float()? * 4. + 1.);
        let height = f64::from(world.random_float()? * 2.);
        let angle = f64::from((std::f64::consts::TAU * f64::from(world.random_float()?)) as f32);
        let destination = [
            center[0] + radius * angle.cos(),
            center[1] + height,
            center[2] - radius * angle.sin(),
        ];
        if world
            .clip_colliders(from, destination)
            .is_some_and(|hit| !hit.hit)
        {
            return Some(destination);
        }
    }
    None
}

impl StatefulGoal for OrbitLight {
    fn can_start(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), moth.view()) else {
            return false;
        };
        if now < self.next || !allowed(moth) {
            self.search = None;
            return false;
        }
        // The released target predicate reads the goal's previous blockPos,
        // before MoveToBlock stores the next selected position.
        let previous = self.previous_candidate.unwrap_or(Pos { x: 0, y: 0, z: 0 });
        let mut permits_light = None;
        let scan = self
            .search
            .get_or_insert_with(|| Search::new(view.position))
            .next(world, TAG, |_| {
                *permits_light
                    .get_or_insert_with(|| repellent::permits_light(world, view.position, previous))
            });
        if matches!(scan, Scan::Pending) {
            return false;
        }
        self.search = None;
        self.next = now + 50 + i64::from(moth.world_random_int(50).unwrap_or(0));
        let Scan::Light(light) = scan else {
            return false;
        };
        self.previous_candidate = Some(light);
        // MoveToBlockGoal selects first, then rejects that attempt if its
        // collider ray is blocked. It does not fall through to another lamp.
        if !forlorn_light::eye_position(moth, view.position)
            .is_some_and(|from| forlorn_light::visible(world, from, light))
        {
            return false;
        }
        self.active = Some(Flight {
            lease: LightLease::default(),
            light,
            acquired: false,
            waypoint: None,
            until: now + APPROACH_LIMIT,
        });
        true
    }

    fn start(&mut self, _: World<'_>, moth: Entity<'_>) {
        set_flying(moth, true);
    }

    fn should_continue(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        self.active.as_ref().is_some_and(|flight| {
            allowed(moth)
                && (flight.acquired || world.game_time().is_some_and(|now| now < flight.until))
                && world
                    .block_state(flight.light)
                    .is_some_and(|state| forlorn_light::eligible(state, TAG))
        })
    }

    fn tick(&mut self, world: World<'_>, moth: Entity<'_>) {
        let (Some(flight), Some(view), Some(body)) =
            (self.active.as_mut(), moth.view(), moth.body())
        else {
            return;
        };
        let center = flight.light.center();
        if !flight.acquired {
            let reach = body.max[0] - body.min[0] + 1.;
            if distance_sq(view.position, center) <= reach * reach {
                flight.acquired = true;
                flight.lease.acquire(moth, flight.light);
            }
        }
        let destination = if flight.acquired {
            if flight
                .waypoint
                .is_none_or(|p| distance_sq(view.position, p) < 1.)
                || flight.waypoint.is_some_and(|p| {
                    world
                        .clip_colliders(view.position, p)
                        .is_none_or(|hit| hit.hit)
                })
            {
                flight.waypoint = orbit_position(world, center, view.position);
            }
            flight.waypoint
        } else if forlorn_light::eye_position(moth, view.position)
            .is_some_and(|from| forlorn_light::visible(world, from, flight.light))
        {
            Some(center)
        } else {
            self.active = None;
            None
        };
        if let Some(position) = destination {
            crate::mob_catalog::approach(
                moth,
                MobMoveTarget {
                    position,
                    speed: if flight_acquired(&self.active) {
                        1.1
                    } else {
                        1.
                    },
                },
                f64::from(0.05_f32),
                1.,
            );
        }
    }

    fn stop(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.active = None;
        if moth.vehicle().is_none() {
            set_flying(moth, false);
        }
    }
}

fn flight_acquired(flight: &Option<Flight>) -> bool {
    flight.as_ref().is_some_and(|flight| flight.acquired)
}
