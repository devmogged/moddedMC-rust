use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    services::{self, farmersdelight_pot_unpack as unpack},
};

fn bounded(nbt: abi::Str) -> bool {
    (1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&nbt.len)
}

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: unpack::Table = unpack::Table {
        size: size_of::<unpack::Table>(),
        read,
        compose,
        recipes,
        refresh,
    };
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: providers publish the immutable table for the lifetime of the process.
    unsafe {
        services.publish(
            registry,
            unpack::NAME,
            unpack::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn read(nbt: abi::Str, sink: abi::Sink) -> bool {
    if !bounded(nbt) {
        return false;
    }
    let slots = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends the complete bounded snapshot.
        super::pot::unpack_slots(unsafe { nbt.bytes() })
    }));
    let Ok(Some(slots)) = slots else { return false };
    for (i, bytes) in slots.iter().enumerate() {
        if let Some(bytes) = bytes {
            // SAFETY: the caller copies the saved stack before this callback returns.
            unsafe { (sink.put)(sink.ctx, i as u64, abi::Str::new(bytes)) };
        }
    }
    true
}

unsafe extern "C" fn compose(
    nbt: abi::Str,
    stacks: *const abi::Str,
    len: usize,
    sink: abi::Sink,
) -> bool {
    if !bounded(nbt) || stacks.is_null() || len != unpack::SLOTS {
        return false;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends the bounded NBT and six saved-stack descriptors for this call.
        unsafe {
            let stacks = slice::from_raw_parts(stacks, len);
            if stacks.iter().any(|stack| stack.len > abi::MAX_STACK_BYTES) {
                return None;
            }
            let additions = std::array::from_fn(|i| {
                if stacks[i].len == 0 {
                    &[]
                } else {
                    stacks[i].bytes()
                }
            });
            super::pot::compose_unpacking(nbt.bytes(), additions)
        }
    }));
    let Ok(Some(bytes)) = result else {
        return false;
    };
    // SAFETY: the caller copies the replacement NBT before returning.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
    true
}

unsafe extern "C" fn recipes(samples: *const abi::Str, len: usize, sink: abi::Sink) -> bool {
    if samples.is_null() || !(1..=unpack::MAX_SAMPLES).contains(&len) {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends an initialized descriptor array until the call returns.
        let samples = unsafe { slice::from_raw_parts(samples, len) };
        if samples
            .iter()
            .any(|sample| !(1..=256).contains(&sample.len))
        {
            return false;
        }
        // SAFETY: the bounded ID strings remain live through the synchronous callback.
        let ids = samples
            .iter()
            .map(|sample| unsafe { sample.str() })
            .collect::<Vec<_>>();
        super::pot::unpack_matches(&ids, |id, masks| {
            if let Ok(bytes) = serde_json::to_vec(&(id, masks)) {
                // SAFETY: the caller copies the encoded recipe options synchronously.
                unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
            }
        })
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn refresh(raw: abi::WorldRef, pos: Pos) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends a live world only for this notification.
        unsafe {
            services::with_borrowed_world(raw, |world| super::pot::refresh_unpacking(world, pos))
        };
    }));
}
