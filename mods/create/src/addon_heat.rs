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
        create_heat::{Heat, NAME, Table, VERSION},
    },
};

static HOST: OnceLock<Services> = OnceLock::new();
static DECLARED: Mutex<Option<HashMap<String, Heat>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Heat>>> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare_state,
    heat_for_state,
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

fn declare(map: &mut HashMap<String, Heat>, selector: &str, heat: Heat) -> bool {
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

fn resolve(
    declared: &HashMap<String, Heat>,
    mut state: impl FnMut(&str) -> Option<u32>,
) -> HashMap<u32, Option<Heat>> {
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
        crate::blaze_burner::heat_for_state(state).map_or(u8::MAX, |heat| heat as u8)
    }))
    .unwrap_or(u8::MAX)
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
}
