//! Physical light acquisition and the 2.0.2 flying orbit.

mod idle;
mod repellent;
mod wingbeats;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::MobNavigator,
    content::World,
    effects,
    entities::{self, EntitiesExtension, Entity},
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
    entities::require()
        .and_then(|api| api.require_extension(EntitiesExtension::CombatRandom))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require()
        .map_err(missing)?
        .configure_navigator(reg, GLOOMOTH, MobNavigator::Flying)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, GLOOMOTH, crate::mob_catalog::move_control)?;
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
    goals.add::<FindLight>(
        reg,
        &Goal {
            kind: GLOOMOTH,
            key: 0x676c_6f6f_6d6c_6974,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    goals.add::<AcquiredOrbit>(
        reg,
        &Goal {
            kind: GLOOMOTH,
            key: 0x676c_6f6f_6d6f_7262,
            priority: 3,
            controls: goal_control::MOVE,
        },
    )
}

pub(crate) fn set_flying(moth: Entity<'_>, active: bool) {
    wingbeats::set_flying(moth, active);
}

#[derive(Default)]
struct FindLight {
    search: Option<Search>,
    next: i64,
    previous_candidate: Option<Pos>,
    active: Option<Approach>,
    // This goal object lives with the actual moth instance. Stopping movement
    // does not end the released moth's remembered light.
    lease: LightLease,
}

type Actor = ([u8; 16], i32);
type SharedFocus = Arc<Mutex<LightFocus>>;

fn actor(moth: Entity<'_>) -> Option<Actor> {
    let id = moth.id();
    (id >= 0).then_some((mobs::require().ok()?.uuid(moth)?, id))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LightFocus {
    at: Option<Pos>,
    refresh: i32,
}

impl LightFocus {
    fn acquire(&mut self, at: Pos) -> bool {
        if self.at.is_some() {
            return false;
        }
        self.at = Some(at);
        true
    }

    // The release checks refreshLightPosIn-- < 0 only while lightPos exists.
    // No saved timestamp, world clock or idle wall time can advance this.
    fn due(&mut self) -> Option<Pos> {
        let at = self.at?;
        if self.refresh < 0 {
            Some(at)
        } else {
            self.refresh -= 1;
            None
        }
    }

    fn revalidate(&mut self, at: Pos, delay: i32, valid: bool) {
        if self.at == Some(at) && self.refresh < 0 {
            self.refresh = delay;
            if !valid {
                self.at = None;
            }
        }
    }
}

fn acquired_lights<T>(f: impl FnOnce(&mut HashMap<Actor, SharedFocus>) -> T) -> T {
    static ACTIVE: OnceLock<Mutex<HashMap<Actor, SharedFocus>>> = OnceLock::new();
    let mut entries = ACTIVE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut entries)
}

fn lookup(key: Actor) -> Option<SharedFocus> {
    acquired_lights(|entries| entries.get(&key).cloned())
}

fn remembered_light(moth: Entity<'_>) -> Option<Pos> {
    let focus = lookup(actor(moth)?)?;
    focus
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .at
}

/// An actually reached light retained by the same live moth through goal changes.
/// Preserve the existing loaded, still-emitting Vesper prey comparator; the
/// released stale-light death case is a separate unqualified scope.
pub(crate) fn selected_light(world: World<'_>, moth: Entity<'_>) -> Option<Pos> {
    let pos = remembered_light(moth)?;
    forlorn_light::eligible(world.block_state(pos)?, TAG).then_some(pos)
}

// Called by the live registered mob lifecycle after the native living tick.
pub(crate) fn refresh_focus(world: World<'_>, moth: Entity<'_>) {
    let Some(focus) = actor(moth).and_then(lookup) else {
        return;
    };
    let due = focus
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .due();
    let Some(at) = due else { return };
    let Some(view) = moth.view() else { return };
    let Some(random) = moth.combat_random_int(100) else {
        return;
    };
    let valid = distance_sq(view.position, at.center()) < 256.
        && world
            .block_state(at)
            .is_some_and(|state| forlorn_light::eligible(state, TAG));
    focus
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .revalidate(at, 40 + random, valid);
}

#[derive(Default)]
struct LightLease(Option<(Actor, SharedFocus)>);

impl LightLease {
    fn for_actor(&mut self, key: Actor) -> Option<SharedFocus> {
        if let Some((owned, focus)) = &self.0 {
            return (*owned == key
                && lookup(key).is_some_and(|current| Arc::ptr_eq(&current, focus)))
            .then(|| Arc::clone(focus));
        }
        let focus = Arc::new(Mutex::new(LightFocus::default()));
        let _ = acquired_lights(|active| active.insert(key, Arc::clone(&focus)));
        self.0 = Some((key, Arc::clone(&focus)));
        Some(focus)
    }

    fn remembered(&self, moth: Entity<'_>) -> Option<Pos> {
        let (owned, focus) = self.0.as_ref()?;
        let key = actor(moth)?;
        if *owned != key || !lookup(key).is_some_and(|current| Arc::ptr_eq(&current, focus)) {
            return None;
        }
        focus
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .at
    }

    fn acquire(&mut self, moth: Entity<'_>, at: Pos) -> bool {
        let Some(focus) = actor(moth).and_then(|key| self.for_actor(key)) else {
            return false;
        };
        focus
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .acquire(at)
    }
}

impl Drop for LightLease {
    fn drop(&mut self) {
        if let Some((key, focus)) = self.0.take() {
            acquired_lights(|active| {
                if active.get(&key).is_some_and(|old| Arc::ptr_eq(old, &focus)) {
                    let _ = active.remove(&key);
                }
            });
        }
    }
}

struct Approach {
    light: Pos,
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

// The released acquired flight generates one radial sample and asks its
// flying navigator to move. Unlike unlit flight, it has no collider ray
// from the moth's feet to the random destination.
fn orbit_position(moth: Entity<'_>, center: [f64; 3]) -> Option<[f64; 3]> {
    let radius = f64::from(moth.combat_random_float()? * 4. + 1.);
    let height = f64::from(moth.combat_random_float()? * 2.);
    let angle = f64::from((std::f64::consts::TAU * f64::from(moth.combat_random_float()?)) as f32);
    Some([
        center[0] + radius * angle.cos(),
        center[1] + height,
        center[2] - radius * angle.sin(),
    ])
}

impl StatefulGoal for FindLight {
    fn can_start(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), moth.view()) else {
            return false;
        };
        if !allowed(moth) || self.lease.remembered(moth).is_some() {
            self.search = None;
            return false;
        }
        if now < self.next {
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
        self.active = Some(Approach {
            light,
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
                && self.lease.remembered(moth).is_none()
                && world.game_time().is_some_and(|now| now < flight.until)
                && world
                    .block_state(flight.light)
                    .is_some_and(|state| forlorn_light::eligible(state, TAG))
        })
    }

    fn tick(&mut self, world: World<'_>, moth: Entity<'_>) {
        // Native full-selector and running-only passes alternate; acquisition
        // already ended the approach even before the next stop callback.
        if self.lease.remembered(moth).is_some() {
            return;
        }
        let (Some(flight), Some(view), Some(body)) =
            (self.active.as_mut(), moth.view(), moth.body())
        else {
            return;
        };
        let center = flight.light.center();
        let reach = body.max[0] - body.min[0] + 1.;
        if distance_sq(view.position, center) <= reach * reach
            && self.lease.acquire(moth, flight.light)
        {
            // The next selector pass stops FindLight, releasing MOVE/LOOK.
            // The independent Flight goal can now own MOVE at priority three.
            return;
        }
        if !forlorn_light::eye_position(moth, view.position)
            .is_some_and(|from| forlorn_light::visible(world, from, flight.light))
        {
            self.active = None;
            return;
        }
        crate::mob_catalog::approach(
            moth,
            MobMoveTarget {
                position: center,
                speed: 1.,
            },
            f64::from(0.05_f32),
            1.,
        );
    }

    fn stop(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.active = None;
        if self.lease.remembered(moth).is_none() && moth.vehicle().is_none() {
            set_flying(moth, false);
        }
    }
}

#[derive(Default)]
struct AcquiredOrbit {
    active: Option<(Pos, [f64; 3])>,
    flight_speed_set: bool,
}

impl StatefulGoal for AcquiredOrbit {
    fn can_start(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        let (Some(light), Some(view)) = (remembered_light(moth), moth.view()) else {
            return false;
        };
        if !idle::permitted(world, moth)
            || world.block_state(light).is_none()
            || view.on_ground
                && !wingbeats::is_flying(moth)
                && moth.combat_random_int(4) != Some(0)
        {
            return false;
        }
        self.active = orbit_position(moth, light.center()).map(|target| (light, target));
        self.active.is_some()
    }

    fn start(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.flight_speed_set = false;
        if let (Some((_, target)), Ok(ai)) = (self.active, mob_ai::require()) {
            set_flying(moth, true);
            ai.walk_to(moth, target, 1.);
        }
    }

    fn should_continue(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        self.active.zip(moth.view()).is_some_and(|((light, target), view)| {
            remembered_light(moth) == Some(light)
                && world.block_state(light).is_some()
                && idle::permitted(world, moth)
                && distance_sq(target, view.position) > 3.
                && mob_ai::require().is_ok_and(|ai| ai.navigating(moth))
        })
    }

    fn tick(&mut self, world: World<'_>, moth: Entity<'_>) {
        let (Some((light, mut target)), Some(view), Ok(ai)) =
            (self.active, moth.view(), mob_ai::require())
        else {
            return;
        };
        // The actual post-living refresh can invalidate memory between full
        // selector passes. Never renew an acquired route on a reduced pass.
        if remembered_light(moth) != Some(light)
            || world.block_state(light).is_none()
            || !idle::permitted(world, moth)
        {
            self.active = None;
            ai.stop(moth);
            return;
        }
        let bumped = moth.horizontal_collision() == Some(true)
            || !view.on_ground && moth.vertical_collision() == Some(true);
        if (bumped || distance_sq(target, view.position) > 100.)
            && let Some(next) = orbit_position(moth, light.center())
        {
            target = next;
            self.active = Some((light, target));
            self.flight_speed_set = false;
        }
        set_flying(moth, true);
        if !self.flight_speed_set {
            self.flight_speed_set = ai.walk_to(moth, target, 1.1);
        }
    }

    fn stop(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.active = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(moth);
        }
        // A route can stop while the same light remains remembered. Do not
        // lose the flight state during that handoff or to the higher Flee goal.
        // If focus was invalidated, preserve the previous unlit gravity reset.
        if remembered_light(moth).is_none() && moth.vehicle().is_none() {
            set_flying(moth, false);
        }
    }
}

#[cfg(test)]
mod light_focus_tests {
    use super::*;

    #[test]
    fn refresh_counts_only_real_focused_ticks_and_pauses_in_absence() {
        let at = Pos { x: 1, y: 2, z: 3 };
        let mut focus = LightFocus::default();
        assert!(focus.acquire(at));
        assert_eq!(focus.due(), None);
        assert_eq!(focus.due(), Some(at));
        focus.revalidate(at, 40, true);
        for _ in 0..41 {
            assert_eq!(focus.due(), None);
        }
        assert_eq!(focus.due(), Some(at));
        focus.revalidate(at, 139, false);
        for _ in 0..200 {
            assert_eq!(focus.due(), None);
        }
        assert!(focus.acquire(at));
        for _ in 0..140 {
            assert_eq!(focus.due(), None);
        }
        assert_eq!(focus.due(), Some(at));
    }

    #[test]
    fn dropped_old_lease_cannot_remove_a_new_live_instance() -> Result<(), &'static str> {
        let key = ([123; 16], i32::MAX - 123);
        let mut old = LightLease::default();
        let mut replacement = LightLease::default();
        let first = old.for_actor(key).ok_or("first lease")?;
        let second = replacement.for_actor(key).ok_or("replacement lease")?;
        assert!(!Arc::ptr_eq(&first, &second));
        drop(old);
        assert!(lookup(key).is_some_and(|current| Arc::ptr_eq(&current, &second)));
        drop(replacement);
        assert!(lookup(key).is_none());
        Ok(())
    }
}
