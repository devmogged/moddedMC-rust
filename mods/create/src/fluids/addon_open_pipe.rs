use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{self, create_open_pipe_effects::*},
};

static DECLARED: Mutex<Vec<(String, Consume)>> = Mutex::new(Vec::new());
static EFFECTS: OnceLock<HashMap<String, Consume>> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the service table has process lifetime.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(fluid: abi::Str, consume: Consume) -> bool {
    std::panic::catch_unwind(|| {
        if !(1..=256).contains(&fluid.len) {
            return false;
        }
        // SAFETY: the add-on lends the identifier for this call.
        let Ok(fluid) = std::str::from_utf8(unsafe { fluid.bytes() }) else {
            return false;
        };
        let mut pending = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if EFFECTS.get().is_some() || pending.iter().any(|(id, _)| id == fluid) {
            return false;
        }
        pending.push((fluid.to_owned(), consume));
        true
    })
    .unwrap_or(false)
}

pub(super) fn effect(fluid: &str) -> Option<Consume> {
    EFFECTS
        .get_or_init(|| {
            let mut pending = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
            pending.drain(..).collect()
        })
        .get(fluid)
        .copied()
}
