//! Ordered transforms on the completed result of an exact named loot table.
use super::ItemStack;
use bytes::Bytes;
use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_nbt::Nbt;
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

fn encode(stacks: &[ItemStack]) -> Option<Vec<Bytes>> {
    if stacks.len() > abi::MAX_LOOT_RESULT_STACKS {
        return None;
    }
    let mut total_bytes = 0;
    stacks
        .iter()
        .filter(|stack| !stack.is_empty())
        .map(|stack| {
            let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
            total_bytes += bytes.len();
            (bytes.len() <= abi::MAX_STACK_BYTES && total_bytes <= abi::MAX_LOOT_RESULT_BYTES)
                .then_some(bytes)
        })
        .collect()
}

fn apply(
    table: &str,
    stacks: &mut Vec<ItemStack>,
    rng: &mut Xoroshiro,
    callbacks: &[abi::LootResultTransformFn],
) {
    for callback in callbacks {
        let Some(bytes) = encode(stacks) else {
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
mod tests {
    use super::*;
    use pumpkin_core::{
        block::entities::{BlockEntity, chest::ChestBlockEntity},
        world::loot::LootTableHandle,
    };
    use pumpkin_data::{data_component_impl::CustomDataImpl, item::Item};
    use pumpkin_nbt::compound::NbtCompound;
    use pumpkin_util::{loot_table::parser::parse_loot_table, math::position::BlockPos};

    const ORDERED: &str = "test:loot_result_ordered";
    const NESTED: &str = "test:loot_result_nested";
    const SEED: i64 = 29;

    unsafe extern "C" fn replace(context: *const abi::LootResultContext, out: Sink) -> bool {
        // SAFETY: the host lends the context, input stacks and output for this callback.
        let context = unsafe { &*context };
        // SAFETY: the host lends the table identifier for the full callback.
        let table = unsafe { context.table.str() };
        if context.len != 2 || table != ORDERED {
            return false;
        }
        let mut data = NbtCompound::new();
        // SAFETY: the context's RNG and function are live for the callback.
        let roll = unsafe { (context.next_f32)(context.rng) };
        data.put_int("roll", roll.to_bits() as i32);
        data.put_string("tablet_biome", "test:cave".into());
        let mut stack = ItemStack::new(1, &Item::PAPER);
        stack.set_data_component(CustomDataImpl::new(data));
        let Some(nbt) = stack.to_nbt() else {
            return false;
        };
        // SAFETY: the sink reads the borrowed NBT before returning.
        unsafe { (out.put)(out.ctx, 0, Str::new(&Nbt::from(nbt).write_canonical())) };
        true
    }

    unsafe extern "C" fn invalid(_: *const abi::LootResultContext, out: Sink) -> bool {
        let Some(nbt) = ItemStack::new(1, &Item::DIRT).to_nbt() else {
            return false;
        };
        // SAFETY: the sink reads the borrowed NBT before returning.
        unsafe { (out.put)(out.ctx, 0, Str::new(&Nbt::from(nbt).write_canonical())) };
        // SAFETY: the sink is live throughout this test callback.
        unsafe { (out.put)(out.ctx, 1, Str::new(b"invalid NBT")) };
        true
    }

    unsafe extern "C" fn decline(_: *const abi::LootResultContext, _: Sink) -> bool {
        false
    }

    unsafe extern "C" fn clear(_: *const abi::LootResultContext, _: Sink) -> bool {
        true
    }

    unsafe extern "C" fn append(context: *const abi::LootResultContext, out: Sink) -> bool {
        // SAFETY: the host lends the context, input and RNG for this callback.
        let context = unsafe { &*context };
        if context.len != 1 {
            return false;
        }
        // SAFETY: the host lends one input stack and an exclusive RNG handle.
        let (original, count) = unsafe {
            (
                *context.stacks,
                1 + (context.next_bounded_i32)(context.rng, 3),
            )
        };
        if crate::stacks::read_exact_stack(original).is_none_or(|stack| stack.item != &Item::PAPER)
        {
            return false;
        }
        let Some(nbt) = ItemStack::new(count as u8, &Item::GOLD_INGOT).to_nbt() else {
            return false;
        };
        // SAFETY: the original is borrowed for this callback and the sink copies it.
        unsafe { (out.put)(out.ctx, 0, original) };
        // SAFETY: the sink reads the borrowed NBT before returning.
        unsafe { (out.put)(out.ctx, 1, Str::new(&Nbt::from(nbt).write_canonical())) };
        true
    }

    #[test]
    fn invalid_and_declined_replacements_preserve_input_and_empty_replacement_clears() {
        let mut rng = Xoroshiro::from_seed(1);
        let mut stacks = vec![ItemStack::new(1, &Item::DIAMOND)];
        let original = stacks[0].to_nbt();
        apply(
            "test:loot_result_fallback",
            &mut stacks,
            &mut rng,
            &[invalid, decline],
        );
        assert_eq!(stacks.len(), 1);
        assert_eq!(stacks[0].to_nbt(), original);
        apply("test:loot_result_clear", &mut stacks, &mut rng, &[clear]);
        assert!(stacks.is_empty());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn outer_roll_transforms_in_order_with_native_rng_and_persists_unpacked_chest() {
        let table = |json| LootTableHandle::from(Arc::new(parse_loot_table(json).unwrap()));
        let inner = table(
            r#"{"pools":[{"entries":[{"type":"minecraft:item","name":"minecraft:stick"}]}]}"#,
        )
        .named(NESTED.into());
        let outer = table(r#"{"pools":[{"entries":[{"type":"minecraft:item","name":"minecraft:stone","functions":[{"function":"minecraft:set_count","count":{"type":"minecraft:uniform","min":1,"max":4}}]}]}]}"#)
            .named(ORDERED.into())
            .with_additions(vec![inner.clone()]);
        // The nested table clears its own top-level rolls, but must not dispatch when nested.
        commit(vec![(NESTED.into(), clear), (ORDERED.into(), replace)]);
        commit(vec![(ORDERED.into(), invalid), (ORDERED.into(), append)]);
        assert!(inner.generate_loot(SEED).is_empty());

        let mut rng = Xoroshiro::from_seed(SEED as u64);
        let _ = rng.next_bounded_i32(4); // The original count roll.
        let expected_roll = rng.next_f32().to_bits() as i32;
        let expected_gold = 1 + rng.next_bounded_i32(3);
        let check_tablet = |stack: &ItemStack| {
            assert_eq!(stack.item, &Item::PAPER);
            let data = &stack.get_data_component::<CustomDataImpl>().unwrap().data;
            assert_eq!(data.get_int("roll"), Some(expected_roll));
            assert_eq!(data.get_string("tablet_biome"), Some("test:cave"));
        };

        let rolls = outer.generate_loot(SEED);
        assert_eq!(rolls.len(), 2);
        check_tablet(&rolls[0]);
        assert_eq!(rolls[1].item, &Item::GOLD_INGOT);
        assert_eq!(i32::from(rolls[1].item_count), expected_gold);

        let mut pending = NbtCompound::new();
        pending.put_string("LootTable", ORDERED.into());
        pending.put_long("LootTableSeed", SEED);
        let pos = BlockPos::new(0, 64, 0);
        let chest = ChestBlockEntity::from_nbt(&pending, pos);
        chest.unpack_loot_table_with(&mut |key, seed| {
            assert_eq!(key, ORDERED);
            assert_eq!(seed, SEED);
            outer.generate_loot(seed)
        });

        let mut saved = NbtCompound::new();
        chest.write_nbt(&mut saved);
        assert!(saved.get_string("LootTable").is_none());
        let image = Nbt::from(saved).write_canonical();
        let reloaded = ChestBlockEntity::from_nbt(&crate::content::read_nbt(&image).unwrap(), pos);
        let mut rerolled = false;
        reloaded.unpack_loot_table_with(&mut |_, _| {
            rerolled = true;
            Vec::new()
        });
        assert!(!rerolled);
        let items = crate::read(&reloaded.items);
        let paper: Vec<_> = items
            .iter()
            .filter(|stack| stack.item == &Item::PAPER)
            .collect();
        assert_eq!(paper.len(), 1);
        check_tablet(paper[0]);
        assert_eq!(
            items
                .iter()
                .filter(|stack| stack.item == &Item::GOLD_INGOT)
                .map(|stack| i32::from(stack.item_count))
                .sum::<i32>(),
            expected_gold
        );
    }
}
