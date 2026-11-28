//! Independently powered add-on pumps in Create's real fluid transport.

use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, Content, ContentEvent, World},
    services::{
        self, Services,
        create_fluid_pumps::{NAME, Placement, Table, VERSION},
    },
};

static HOST: OnceLock<Services> = OnceLock::new();
static DECLARED: Mutex<Option<HashMap<String, Placement>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Placement>> = OnceLock::new();
static SOURCES: Mutex<Option<HashMap<usize, HashMap<Pos, Source>>>> = Mutex::new(None);
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare_state,
    placement,
    set_speed,
    remove,
};

#[derive(Clone, Copy, Debug)]
struct Source {
    incarnation: u64,
    facing: u8,
    speed: f32,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable table remains live until process exit.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare_state(selector: abi::Str, facing: u8, waterlogged: bool) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if facing >= 6 || selector.len > 1024 {
            return false;
        }
        // SAFETY: the caller lends the selector for this synchronous call.
        let selector = unsafe { selector.str() };
        if selector.is_empty() || !selector.contains('[') || !selector.ends_with(']') {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        let declared = declared.get_or_insert_with(HashMap::new);
        match declared.entry(selector.to_owned()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Placement {
                    facing,
                    waterlogged,
                });
                true
            }
            std::collections::hash_map::Entry::Occupied(entry) => {
                *entry.get()
                    == Placement {
                        facing,
                        waterlogged,
                    }
            }
        }
    }))
    .unwrap_or(false)
}

pub(crate) fn states(api: Content) -> &'static HashMap<u32, Placement> {
    STATES.get_or_init(|| {
        let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        declared
            .iter()
            .flat_map(|states| states.iter())
            .filter_map(|(selector, &placement)| {
                api.state(selector).map(|state| (state, placement))
            })
            .collect()
    })
}

fn guarded(raw: abi::WorldRef, f: impl for<'a> FnOnce(World<'a>) -> bool) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: callers supply a live borrowed world for the callback.
        unsafe { services::with_borrowed_world(raw, f) }.unwrap_or(false)
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn placement(
    raw: abi::WorldRef,
    pos: Pos,
    look: u8,
    sneak: bool,
    out: *mut Placement,
) -> bool {
    if out.is_null() || look >= 6 {
        return false;
    }
    guarded(raw, |world| {
        let Some(result) = crate::fluids::runtime::addon_pump_placement(world, pos, look, sneak)
        else {
            return false;
        };
        // SAFETY: the caller supplied a live writable output.
        unsafe { out.write(result) };
        true
    })
}

fn valid_speed(speed: f32) -> bool {
    speed.is_finite() && (0.0..=crate::kinetics::MAX_ROTATION_SPEED).contains(&speed)
}

unsafe extern "C" fn set_speed(raw: abi::WorldRef, pos: Pos, speed: f32) -> bool {
    if !valid_speed(speed) {
        return false;
    }
    guarded(raw, |world| {
        let Some(api) = crate::CONTENT.get() else {
            return false;
        };
        let Some(snapshot) = world.entity_snapshot(pos) else {
            return false;
        };
        let Some(state) = states(*api).get(&snapshot.state) else {
            return false;
        };
        let mut all = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
        let sources = all
            .get_or_insert_with(HashMap::new)
            .entry(world.id())
            .or_default();
        if speed == 0.0 {
            sources.remove(&pos);
        } else {
            sources.insert(
                pos,
                Source {
                    incarnation: snapshot.incarnation,
                    facing: state.facing,
                    speed,
                },
            );
        }
        true
    })
}

unsafe extern "C" fn remove(raw: abi::WorldRef, pos: Pos) -> bool {
    guarded(raw, |world| {
        let mut all = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sources) = all.as_mut().and_then(|all| all.get_mut(&world.id())) {
            sources.remove(&pos);
        }
        true
    })
}

/// Snapshot active sources for the fluid tick. Only affected positions need
/// an identity check; unloaded and replaced sources are never force-loaded.
pub(crate) fn sources(world: World<'_>, events: &[ContentEvent]) -> Vec<(Pos, u8, f32)> {
    let Some(api) = crate::CONTENT.get() else {
        return Vec::new();
    };
    let states = states(*api);
    let mut all = SOURCES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(sources) = all.as_mut().and_then(|all| all.get_mut(&world.id())) else {
        return Vec::new();
    };
    for event in events {
        let pos = event.position;
        let Some(source) = sources.get_mut(&pos) else {
            continue;
        };
        if event.reason == content::UNLOADED {
            sources.remove(&pos);
        } else if matches!(
            event.reason,
            content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
        ) {
            let state = world.entity_snapshot(pos).and_then(|snapshot| {
                (snapshot.incarnation == source.incarnation)
                    .then(|| states.get(&snapshot.state))
                    .flatten()
            });
            if let Some(state) = state {
                source.facing = state.facing;
            } else {
                sources.remove(&pos);
            }
        }
    }
    sources
        .iter()
        .map(|(&pos, source)| (pos, source.facing, source.speed))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_speed_bounds() {
        assert!(valid_speed(0.0));
        assert!(valid_speed(256.0));
        for invalid in [-1.0, 257.0, f32::INFINITY, f32::NAN] {
            assert!(!valid_speed(invalid));
        }
    }
}
