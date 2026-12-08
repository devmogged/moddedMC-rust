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

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::{ByteArray, nbt};

    #[test]
    fn genuine_controller_exports_all_samples_in_order() {
        let samples: Vec<Value> = (0..12)
            .map(|i| {
                if i == 3 {
                    nbt!({})
                } else {
                    nbt!({"id": "minecraft:leather_helmet", "count": 1i32,
                    "components": {"minecraft:dyed_color": {"rgb": i * 17}}})
                }
            })
            .collect();
        let config = fastnbt::to_bytes(&nbt!({"nonce": 7i64, "samples": samples})).unwrap();
        let controller = |id: &str| {
            fastnbt::to_bytes(&nbt!({"id": id, "count": 1i32,
            "components": {"minecraft:custom_data": {"moddedmc:data": ByteArray::new(config.iter().map(|&b| b as i8).collect())}}})).unwrap()
        };
        let bindings = decode_controller(&controller("create:linked_controller")).unwrap();
        let keys = api::decode(&bindings).unwrap();
        for (i, key) in keys.iter().enumerate() {
            if i == 3 {
                assert_eq!(key.item, None);
                assert_eq!(key.dye, -1);
            } else {
                assert_eq!(key.item.as_deref(), Some("minecraft:leather_helmet"));
                assert_eq!(key.dye, i as i32 * 17);
            }
        }
        assert!(decode_controller(&controller("minecraft:spyglass")).is_none());
        assert!(decode_controller(&[0, 1, 2]).is_none());
    }
}
