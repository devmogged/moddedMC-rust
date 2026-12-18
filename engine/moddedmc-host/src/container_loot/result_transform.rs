//! Ordered transforms on the completed result of an exact named loot table.
use super::{ItemStack, encode_loot_result};
use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_util::random::{RandomImpl, xoroshiro128::Xoroshiro};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{Arc, LazyLock, RwLock},
};

pub type Registration = (String, abi::LootResultTransformFn);
type Transforms = HashMap<String, Arc<[abi::LootResultTransformFn]>>;
static TRANSFORMS: LazyLock<RwLock<Transforms>> = LazyLock::new(RwLock::default);

pub unsafe extern "C" fn register(
    reg: abi::Reg,
    table: Str,
    callback: abi::LootResultTransformFn,
) -> i32 {
    if table.len == 0 || table.len > 256 || table.ptr.is_null() {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the registering mod lends the table identifier for this call.
    let table = unsafe { table.str() };
    if !crate::valid_resource_id(table) {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the registering mod is using its live staging handle.
    let staged = &mut unsafe { crate::native::staging(reg) }.loot_result_transforms;
    staged.push((table.to_owned(), callback));
    abi::code::OK
}

pub fn commit(staged: Vec<Registration>) {
    if staged.is_empty() {
        return;
    }
    let mut transforms = crate::write(&TRANSFORMS);
    if transforms.is_empty() && !pumpkin_core::world::loot::install_loot_result_transform(transform)
    {
        tracing::error!("moddedmc: loot result transform hook already installed");
        return;
    }
    for (table, callback) in staged {
        let registered = transforms.entry(table).or_default();
        *registered = registered
            .iter()
            .copied()
            .chain(std::iter::once(callback))
            .collect();
    }
}

fn transform(table: &str, stacks: &mut Vec<ItemStack>, rng: &mut Xoroshiro) {
    let callbacks = crate::read(&TRANSFORMS).get(table).cloned();
    if let Some(callbacks) = callbacks {
        apply(table, stacks, rng, &callbacks);
    }
}

fn apply(
    table: &str,
    stacks: &mut Vec<ItemStack>,
    rng: &mut Xoroshiro,
    callbacks: &[abi::LootResultTransformFn],
) {
    for callback in callbacks {
        // Keep this ABI's existing pre-filter input limit. Direct roll
        // envelopes count emitted stacks, while transforms also cap raw input.
        if stacks.len() > abi::MAX_LOOT_RESULT_STACKS {
            return;
        }
        let Some(bytes) = encode_loot_result(stacks) else {
            return;
        };
        let input: Vec<_> = bytes.iter().map(|bytes| Str::new(bytes)).collect();
        let context = abi::LootResultContext {
            table: Str::from(table),
            stacks: input.as_ptr(),
            len: input.len(),
            rng: std::ptr::from_mut(rng).cast(),
            next_f32,
            next_bounded_i32,
        };
        let mut output = Output::default();
        let sink = Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        // SAFETY: the callback borrows its context and sink until it returns.
        if unsafe { callback(&raw const context, sink) } && !output.invalid {
            *stacks = output.stacks;
        }
    }
}

unsafe extern "C" fn next_f32(rng: *mut c_void) -> f32 {
    // SAFETY: the host supplied an exclusive borrow of the live loot RNG for this callback.
    unsafe { &mut *rng.cast::<Xoroshiro>() }.next_f32()
}

unsafe extern "C" fn next_bounded_i32(rng: *mut c_void, bound: i32) -> i32 {
    if bound <= 0 {
        return 0;
    }
    // SAFETY: the host supplied an exclusive borrow of the live loot RNG for this callback.
    unsafe { &mut *rng.cast::<Xoroshiro>() }.next_bounded_i32(bound)
}

#[derive(Default)]
struct Output {
    stacks: Vec<ItemStack>,
    total_bytes: usize,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut c_void, index: u64, bytes: Str) {
    // SAFETY: the host supplied an exclusive borrow of this output for the callback.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    if output.invalid {
        return;
    }
    if index != output.stacks.len() as u64
        || output.stacks.len() >= abi::MAX_LOOT_RESULT_STACKS
        || bytes.len > abi::MAX_LOOT_RESULT_BYTES - output.total_bytes
    {
        output.invalid = true;
        return;
    }
    let Some(stack) = crate::stacks::read_exact_stack(bytes)
        .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
    else {
        output.invalid = true;
        return;
    };
    output.total_bytes += bytes.len;
    output.stacks.push(stack);
}

#[cfg(test)]
mod direct_roll_tests {
    use super::*;
    use pumpkin_data::item::Item;

    unsafe extern "C" fn overflow(context: *const abi::LootResultContext, sink: Sink) -> bool {
        // SAFETY: the native transform call borrows the context and its stack vector.
        let context = unsafe { &*context };
        if context.len != 1 {
            return false;
        }
        // SAFETY: the context lends exactly one live canonical stack descriptor.
        let stack = unsafe { *context.stacks };
        for index in 0..=abi::MAX_LOOT_RESULT_STACKS {
            // SAFETY: the sink and canonical input are live for this call.
            unsafe { (sink.put)(sink.ctx, index as u64, stack) };
        }
        true
    }

    unsafe extern "C" fn mirror_single(context: *const abi::LootResultContext, sink: Sink) -> bool {
        // SAFETY: the native transform call borrows this context.
        let context = unsafe { &*context };
        if context.len != 1 {
            return false;
        }
        // SAFETY: a single canonical stack descriptor remains live through both calls.
        let stack = unsafe { *context.stacks };
        // SAFETY: the fixture sink and its bytes are borrowed for this callback.
        unsafe { (sink.put)(sink.ctx, 0, stack) };
        // SAFETY: same live sink and bytes; the duplicate row is intentional.
        unsafe { (sink.put)(sink.ctx, 1, stack) };
        true
    }

    unsafe extern "C" fn collect_final(ctx: *mut c_void, key: u64, bytes: Str) {
        // SAFETY: the direct roll test borrows its typed Vec through this sink.
        let out = unsafe { &mut *ctx.cast::<Vec<(u64, ItemStack)>>() };
        if let Some(stack) = crate::stacks::read_exact_stack(bytes) {
            out.push((key, stack));
        }
    }

    #[test]
    fn rejected_transform_cannot_leak_partial_output_into_a_direct_roll() {
        let mut rng = Xoroshiro::from_seed(0x37);
        let mut rolled = vec![ItemStack::new(1, &Item::STONE)];
        // This is the existing native pipeline used by register_result_transform.
        apply(
            "test:fixture",
            &mut rolled,
            &mut rng,
            &[overflow, mirror_single],
        );
        let mut result = Vec::<(u64, ItemStack)>::new();
        let sink = Sink {
            ctx: std::ptr::from_mut(&mut result).cast(),
            put: collect_final,
        };
        assert!(super::super::emit_roll(&rolled, &sink));
        assert_eq!(result.len(), 2);
        for (expected, (key, stack)) in result.iter().enumerate() {
            assert_eq!(*key, expected as u64);
            assert_eq!(stack.item.id, Item::STONE.id);
            assert_eq!(stack.item_count, 1);
        }
    }
}
