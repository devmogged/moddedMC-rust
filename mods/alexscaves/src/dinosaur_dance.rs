//! Native event-bound dance admission for the two existing ordinary dinosaur hunts.
//!
//! The release retains a jukebox position via Citadel's actual play/stop event.
//! Here a real native jukebox event establishes the same bounded gameplay gate;
//! the original client packet cadence and dance presentation are separate.
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity, GameEventObservation},
    mob_ai::{self, Goal, StatefulGoal},
    mobs::{self, MobsExtension},
};

const WATCH_KEY: u64 = 0x6469_6e6f_6461_6e63;
const PLAY: &str = "jukebox_play";
const STOP: &str = "jukebox_stop_play";
const RANGE: f64 = 15.;
type Actor = (&'static str, i32, [u8; 16]);
type Cell = Mutex<Playback>;

static WATCHES: LazyLock<Mutex<HashMap<Actor, Weak<Cell>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Playback {
    cursor: u64,
    at: Option<Pos>,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Dimension)?;
    content.require_extension(WorldExtension::PlayingJukebox)?;
    entities::require()?.require_extension(EntitiesExtension::Senses)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    for kind in ["alexscaves:tremorsaurus", "alexscaves:tremorzilla"] {
        // No MOVE, LOOK, TARGET or other controller ownership. The goal is
        // running only while a real event admitted the remembered jukebox.
        goals.add::<Watch>(
            registry,
            &Goal {
                kind,
                key: WATCH_KEY,
                priority: 0,
                controls: 0,
            },
        )?;
    }
    Ok(())
}

fn actor(world: World<'_>, mob: Entity<'_>) -> Option<Actor> {
    Some((
        world.dimension_id()?,
        mob.id(),
        mobs::require().ok()?.uuid(mob)?,
    ))
}

fn inside(feet: [f64; 3], at: Pos) -> bool {
    let center = at.center();
    (0..3)
        .map(|axis| (feet[axis] - center[axis]).powi(2))
        .sum::<f64>()
        < RANGE * RANGE
}

fn event_cell(event: &GameEventObservation) -> Option<Pos> {
    if !event.position.into_iter().all(f64::is_finite) {
        return None;
    }
    let at = Pos::from_coords(event.position);
    // Ordinary native jukebox events originate at this actual block center.
    (event.position == at.center()).then_some(at)
}

fn present(world: World<'_>, at: Pos) -> Option<bool> {
    let state = world.block_state(at)?;
    let content = *crate::CONTENT.get()?;
    let description = content.describe_state(state)?;
    Some(description.split('[').next() == Some("minecraft:jukebox"))
}

fn playing(world: World<'_>, at: Pos) -> Option<bool> {
    if !present(world, at)? {
        return Some(false);
    }
    // Validate only a real Play event at this loaded native jukebox entity.
    world.playing_jukebox_nearby(at, 0)
}

fn update(
    mut previous: Playback,
    feet: [f64; 3],
    cursor: u64,
    events: &[GameEventObservation],
    mut playing: impl FnMut(Pos) -> Option<bool>,
    mut present: impl FnMut(Pos) -> Option<bool>,
) -> Playback {
    previous.cursor = cursor;
    if previous.at.is_some_and(|at| !inside(feet, at)) {
        previous.at = None;
    }
    for event in events {
        if !matches!(event.kind.as_str(), PLAY | STOP) {
            continue;
        }
        match (event.kind.as_str(), event_cell(event)) {
            (PLAY, Some(at)) if inside(feet, at) && playing(at) == Some(true) => {
                previous.at = Some(at);
            }
            (STOP, Some(at)) if previous.at == Some(at) => previous.at = None,
            _ => {}
        }
    }
    // Like the release, a retained dance clears on its real Stop event,
    // strict range departure or confirmed removal/replacement of the block.
    // Do not guess receipt of a stop from a merely nonplaying same block,
    // or treat an unavailable/unloaded cell as a confirmed replacement.
    if previous.at.is_some_and(|at| present(at) == Some(false)) {
        previous.at = None;
    }
    previous
}

fn observe(world: World<'_>, mob: Entity<'_>, previous: Playback) -> Playback {
    let (Some(view), Ok(entities)) = (mob.view(), entities::require()) else {
        return previous;
    };
    let (cursor, events) = entities
        .game_events(world, mob, RANGE, previous.cursor)
        .unwrap_or((previous.cursor, Vec::new()));
    update(
        previous,
        view.position,
        cursor,
        &events,
        |at| playing(world, at),
        |at| present(world, at),
    )
}

fn refresh(world: World<'_>, mob: Entity<'_>, cell: &Cell) -> bool {
    let before = *cell.lock().unwrap_or_else(PoisonError::into_inner);
    let after = observe(world, mob, before);
    let mut current = cell.lock().unwrap_or_else(PoisonError::into_inner);
    if *current == before {
        *current = after;
    }
    current.at.is_some()
}

pub(crate) fn dancing(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(key) = actor(world, mob) else {
        return false;
    };
    let cell = WATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .and_then(Weak::upgrade);
    if let Some(cell) = cell {
        return refresh(world, mob, &cell);
    }
    // The attack selector can be asked before the observer's first start.
    // Read the same recent native event without creating an orphan registry
    // entry; the genuine observer then owns its lifetime.
    observe(world, mob, Playback::default()).at.is_some()
}

#[derive(Default)]
struct Watch {
    bound: Option<(Actor, Arc<Cell>)>,
}

impl Watch {
    fn release(&mut self) {
        if let Some((key, cell)) = self.bound.take() {
            let mut watches = WATCHES.lock().unwrap_or_else(PoisonError::into_inner);
            if watches
                .get(&key)
                .is_some_and(|entry| entry.ptr_eq(&Arc::downgrade(&cell)))
            {
                watches.remove(&key);
            }
        }
    }

    fn bind(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some(key) = actor(world, mob) else {
            return false;
        };
        if self.bound.as_ref().is_some_and(|(old, _)| *old == key) {
            return true;
        }
        self.release();
        let cell = Arc::new(Mutex::new(Playback::default()));
        WATCHES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Arc::downgrade(&cell));
        self.bound = Some((key, cell));
        true
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.release();
    }
}

impl StatefulGoal for Watch {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.bind(world, mob)
            && self
                .bound
                .as_ref()
                .is_some_and(|(_, cell)| refresh(world, mob, cell))
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        if self.bind(world, mob)
            && let Some((_, cell)) = &self.bound
        {
            refresh(world, mob, cell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, at: Pos) -> GameEventObservation {
        GameEventObservation {
            kind: kind.into(),
            position: at.center(),
            source: None,
            flags: 0,
            tick: 0,
        }
    }

    #[test]
    fn only_the_real_event_admits_the_remembered_source() {
        let at = Pos { x: 5, y: 100, z: 3 };
        let feet = at.center();
        let initial = Playback::default();
        assert_eq!(
            update(initial, feet, 1, &[], |_| Some(true), |_| Some(true)).at,
            None
        );
        assert_eq!(
            update(initial, feet, 2, &[event(PLAY, at)], |_| Some(false), |_| Some(true)).at,
            None
        );
        let active = update(
            initial,
            feet,
            3,
            &[event(PLAY, at)],
            |_| Some(true),
            |_| Some(true),
        );
        assert_eq!(active.at, Some(at));
        assert_eq!(active.cursor, 3);
        assert_eq!(
            update(active, feet, 4, &[], |_| None, |_| None).at,
            Some(at)
        );
        assert_eq!(
            update(active, feet, 5, &[event(STOP, at)], |_| Some(true), |_| Some(true)).at,
            None
        );
        assert_eq!(
            update(active, feet, 6, &[], |_| Some(false), |_| Some(true)).at,
            Some(at)
        );
        assert_eq!(
            update(active, feet, 7, &[], |_| Some(false), |_| Some(false)).at,
            None
        );
    }

    #[test]
    fn strict_release_range_and_the_same_position_control() {
        let at = Pos { x: 5, y: 100, z: 3 };
        let other = Pos { x: 5, y: 100, z: 4 };
        let [x, y, z] = at.center();
        assert!(inside([x + 14.9, y, z], at));
        assert!(!inside([x + 15., y, z], at));
        let before = Playback {
            at: Some(at),
            cursor: 1,
        };
        assert_eq!(
            update(before, [x, y, z], 2, &[event(STOP, other)], |_| Some(true), |_| Some(true)).at,
            Some(at)
        );
        assert_eq!(
            update(before, [x + 15., y, z], 3, &[], |_| Some(true), |_| Some(true)).at,
            None
        );
    }
}
