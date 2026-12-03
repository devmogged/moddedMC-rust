//! Add-on heaters in Create's real basin and boiler heat queries.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    services::{
        self, Services,
        create_heat::{BoilerTable, Heat, NAME, Table, VERSION},
    },
};

static HOST: OnceLock<Services> = OnceLock::new();
static DECLARED: Mutex<Option<HashMap<String, Heat>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Heat>>> = OnceLock::new();
static BOILER_DECLARED: Mutex<Option<HashMap<String, i32>>> = Mutex::new(None);
static BOILER_STATES: OnceLock<HashMap<u32, Option<i32>>> = OnceLock::new();
static TABLE: BoilerTable = BoilerTable {
    base: Table {
        size: std::mem::size_of::<BoilerTable>(),
        declare_state,
        heat_for_state,
    },
    declare_boiler_state,
    boiler_heat_for_state,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable table remains live until process exit.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn declare<T: Copy + PartialEq>(map: &mut HashMap<String, T>, selector: &str, heat: T) -> bool {
    if selector.is_empty()
        || !selector.contains(':')
        || !selector.contains('[')
        || !selector.ends_with(']')
    {
        return false;
    }
    match map.entry(selector.to_owned()) {
        Entry::Vacant(entry) => {
            entry.insert(heat);
            true
        }
        Entry::Occupied(entry) => *entry.get() == heat,
    }
}

unsafe extern "C" fn declare_state(selector: abi::Str, heat: u8) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(heat) = Heat::from_raw(heat) else {
            return false;
        };
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: the caller lends the selector for this synchronous call.
        let selector = unsafe { selector.str() };
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        declare(declared.get_or_insert_with(HashMap::new), selector, heat)
    }))
    .unwrap_or(false)
}

fn resolve<T: Copy + PartialEq>(
    declared: &HashMap<String, T>,
    mut state: impl FnMut(&str) -> Option<u32>,
) -> HashMap<u32, Option<T>> {
    let mut resolved = HashMap::new();
    for (selector, &heat) in declared {
        if let Some(id) = state(selector) {
            // Different selector spellings can resolve to the same state. Fail
            // closed if their heat disagrees, independent of iteration order.
            resolved
                .entry(id)
                .and_modify(|prior| {
                    if *prior != Some(heat) {
                        *prior = None;
                    }
                })
                .or_insert(Some(heat));
        }
    }
    resolved
}

pub(crate) fn declared_heat(state: u32) -> Option<Heat> {
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
            declared.as_ref().map_or_else(HashMap::new, |map| {
                resolve(map, |selector| content.state(selector))
            })
        })
        .get(&state)
        .copied()
        .flatten()
}

unsafe extern "C" fn heat_for_state(state: u32) -> u8 {
    catch_unwind(AssertUnwindSafe(|| {
        declared_heat(state)
            .map(|heat| heat as u8)
            .or_else(|| crate::blaze_burner::heat_for_state(state).map(|heat| heat as u8))
            .unwrap_or(u8::MAX)
    }))
    .unwrap_or(u8::MAX)
}

unsafe extern "C" fn declare_boiler_state(selector: abi::Str, heat: i32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 || !(-1..=18).contains(&heat) {
            return false;
        }
        // SAFETY: the selector is borrowed for this synchronous call.
        let selector = unsafe { selector.str() };
        let mut declared = BOILER_DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if BOILER_STATES.get().is_some() {
            return false;
        }
        declare(declared.get_or_insert_with(HashMap::new), selector, heat)
    }))
    .unwrap_or(false)
}

fn native_boiler_heat(heat: crate::blaze_burner::Heat) -> i32 {
    use crate::blaze_burner::Heat;
    match heat {
        Heat::None => -1,
        Heat::Smouldering => 0,
        Heat::Fading | Heat::Kindled => 1,
        Heat::Seething => 2,
    }
}

pub(crate) fn boiler_heat(state: u32) -> Option<i32> {
    let content = crate::CONTENT.get()?;
    let overrides = BOILER_STATES.get_or_init(|| {
        let declared = BOILER_DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        declared.as_ref().map_or_else(HashMap::new, |map| {
            resolve(map, |selector| content.state(selector))
        })
    });
    if let Some(heat) = overrides.get(&state) {
        // Conflicting aliases must not silently fall back to active heat.
        return Some(heat.unwrap_or(-1));
    }
    crate::blaze_burner::heat_for_state(state).map(native_boiler_heat)
}

unsafe extern "C" fn boiler_heat_for_state(state: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| boiler_heat(state).unwrap_or(i32::MIN))).unwrap_or(i32::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_are_idempotent_and_conflicts_fail_closed() {
        let mut map = HashMap::new();
        assert!(declare(&mut map, "addon:heater[blaze=none]", Heat::None));
        assert!(declare(&mut map, "addon:heater[blaze=none]", Heat::None));
        assert!(!declare(
            &mut map,
            "addon:heater[blaze=none]",
            Heat::Seething
        ));
        assert!(!declare(&mut map, "addon:heater", Heat::Kindled));
        assert!(declare(
            &mut map,
            "addon:heater[blaze=kindled]",
            Heat::Kindled
        ));
        assert!(declare(
            &mut map,
            "addon:heater[blaze=seething]",
            Heat::Seething
        ));
        let states = resolve(&map, |name| {
            if name.ends_with("none]") {
                Some(7)
            } else {
                Some(8)
            }
        });
        assert_eq!(states.get(&7), Some(&Some(Heat::None)));
        assert_eq!(states.get(&8), Some(&None));
        assert!(!states.contains_key(&9));
    }

    #[test]
    fn numeric_boiler_heat_is_independent_of_native_basin_mapping() {
        use crate::blaze_burner::Heat;
        assert_eq!(
            [
                Heat::None,
                Heat::Smouldering,
                Heat::Fading,
                Heat::Kindled,
                Heat::Seething
            ]
            .map(native_boiler_heat),
            [-1, 0, 1, 1, 2]
        );
        let mut map = HashMap::new();
        assert!(declare(&mut map, "addon:heater[blaze=kindled]", 2));
        assert!(declare(&mut map, "addon:heater[blaze=seething]", 3));
        assert!(!declare(&mut map, "addon:heater[blaze=seething]", 2));
        let resolved = resolve(&map, |selector| {
            Some(if selector.ends_with("kindled]") { 1 } else { 2 })
        });
        assert_eq!(resolved[&1], Some(2));
        assert_eq!(resolved[&2], Some(3));
        let conflict = resolve(&map, |_| Some(1));
        assert_eq!(conflict[&1], None);
    }
}
