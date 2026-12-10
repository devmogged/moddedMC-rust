//! Add-on pre-pickup hooks for the shared Create wrench.
use moddedmc_api::{
    RegistrationError, Registry, abi,
    interaction::UseOnBlock,
    services::{self, create_wrench::*},
};
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, PoisonError},
};

static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
};
static DECLARED: Mutex<Option<HashMap<String, Callback>>> = Mutex::new(None);

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable static service table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(block: abi::Str, callback: Callback) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if block.len > 256 {
            return false;
        }
        // SAFETY: the declaration lends the name for this call.
        let block = unsafe { block.str() };
        if !block.contains(':') || block.contains('[') {
            return false;
        }
        let mut hooks = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        match hooks.get_or_insert_with(HashMap::new).entry(block.into()) {
            Entry::Vacant(entry) => {
                entry.insert(callback);
                true
            }
            Entry::Occupied(entry) => std::ptr::fn_addr_eq(*entry.get(), callback),
        }
    }))
    .unwrap_or(false)
}

pub(crate) fn prepare(block: &str, context: &UseOnBlock<'_>) -> bool {
    let callback = DECLARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|hooks| hooks.get(block))
        .copied();
    callback.is_none_or(|hook| {
        context.player.is_some_and(|player| {
            // SAFETY: registration accepts the v1 hook contract and this is a live interaction.
            unsafe {
                invoke(
                    hook,
                    context.world,
                    player,
                    context.position,
                    context.creative,
                )
            }
        })
    })
}
