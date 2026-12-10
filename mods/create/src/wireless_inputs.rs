//! Create owns controller storage, comparison semantics and live network state.
use std::panic::{AssertUnwindSafe, catch_unwind};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    services::{self, create_wireless_inputs as api},
};

use crate::redstone_link::Frequency;

static TABLE: api::Table = api::Table {
    size: std::mem::size_of::<api::Table>(),
    controller,
    strengths,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable table has process lifetime and the published version.
    unsafe { host.publish(registry, api::NAME, api::VERSION, (&raw const TABLE).cast()) }
}

fn decode_controller(bytes: &[u8]) -> Option<Vec<u8>> {
    let stack = fastnbt::from_bytes::<Value>(bytes).ok()?;
    let samples = crate::linked_controller::frequency_samples(&stack)?;
    let keys = samples.map(|stack| Frequency::of(&stack).sample());
    api::encode(&keys)
}

unsafe extern "C" fn controller(stack: abi::Str, out: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if stack.ptr.is_null() || !(1..=abi::MAX_STACK_BYTES).contains(&stack.len) {
            return false;
        }
        // SAFETY: complete stack bytes are borrowed during this call.
        let Some(bindings) = decode_controller(unsafe { stack.bytes() }) else {
            return false;
        };
        // SAFETY: callback copies this local bounded value before returning.
        // No Create network lock is held while invoking the consumer.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&bindings)) };
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn strengths(
    raw: abi::WorldRef,
    pos: Pos,
    bindings: abi::Str,
    out: *mut u8,
    len: usize,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if out.is_null()
            || len != api::CHANNELS
            || bindings.ptr.is_null()
            || !(1..=api::MAX_BINDINGS_BYTES).contains(&bindings.len)
        {
            return false;
        }
        // SAFETY: the caller lends the bounded wire bytes during this call.
        let Some(samples) = api::decode(unsafe { bindings.bytes() }) else {
            return false;
        };
        let keys: [crate::linked_controller::Key; api::CHANNELS] = std::array::from_fn(|i| {
            (
                Frequency::from_sample(&samples[i * 2]),
                Frequency::from_sample(&samples[i * 2 + 1]),
            )
        });
        // SAFETY: caller borrows a live world; the closure only reads Create's network.
        let Some(values) = (unsafe {
            services::with_borrowed_world(raw, |world| {
                crate::with_world(world, |kinetics| {
                    crate::redstone_link::strengths(world, &kinetics.redstone_links, pos, &keys)
                })
            })
        }) else {
            return false;
        };
        // SAFETY: caller provides exactly six writable bytes; local source cannot alias.
        unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), out, len) };
        true
    }))
    .unwrap_or(false)
}
