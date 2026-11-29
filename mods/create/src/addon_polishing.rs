//! Read-only recipe lookup for addon-driven instantaneous polishing.
use crate::processing_recipes::{self, Process};
use moddedmc_api::{RegistrationError, Registry, abi, services};

// create:polishing_recipe v1: saved stack in, first recipe result via sink.
// No inventory or world mutation; the caller owns the exchange.
#[repr(C)]
struct Table {
    size: usize,
    result: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
}

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    result,
};

unsafe extern "C" fn result(input: abi::Str, sink: abi::Sink) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: input is borrowed for the synchronous service call.
        let bytes = unsafe { input.bytes() };
        let Some(output) = (|| {
            let item = fastnbt::from_bytes(bytes).ok()?;
            let recipes = processing_recipes::current()?;
            let output = recipes
                .find(Process::Polishing, &item)?
                .outputs()
                .into_iter()
                .next()?;
            fastnbt::to_bytes(&output).ok()
        })() else {
            return false;
        };
        // SAFETY: the calling mod supplies a live sink which copies the bytes.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&output)) };
        true
    })
    .unwrap_or(false)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: process-lifetime immutable C table, version 1.
    unsafe { services.publish(reg, "create:polishing_recipe", 1, (&raw const TABLE).cast()) }
}
