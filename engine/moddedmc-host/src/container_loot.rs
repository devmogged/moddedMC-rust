//! Container loot rolls without consuming a vanilla block entity's pending table.
use moddedmc_api::abi::{self, PlayerRef, Pos, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::EntityBase,
    world::loot::{LootContextParameters, generate_loot_from_handle, place_items_in_slots},
};
use pumpkin_data::{attributes::Attributes, item_stack::ItemStack};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

pub static CONTAINER_LOOT: abi::ContainerLootV1 = abi::ContainerLootV1 {
    size: size_of::<abi::ContainerLootV1>(),
    generate,
    register_pools,
};

static POOLS: std::sync::Mutex<Vec<abi::LootPoolsFn>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn register_pools(reg: abi::Reg, callback: abi::LootPoolsFn) -> i32 {
    // SAFETY: registration passes the current live staging handle.
    let stage = unsafe { crate::native::staging(reg) };
    if stage.loot_pools.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.loot_pools = Some(callback);
    abi::code::OK
}

pub fn register(callback: Option<abi::LootPoolsFn>) {
    let Some(callback) = callback else { return };
    let mut callbacks = crate::lock(&POOLS);
    if callbacks.is_empty() && !pumpkin_core::world::loot::install_loot_append_hook(pools) {
        tracing::error!("moddedmc: loot pool hook already installed");
        return;
    }
    callbacks.push(callback);
}

fn pools(key: &str) -> Vec<pumpkin_core::world::loot::LootAppendPool> {
    let callbacks = crate::lock(&POOLS).clone();
    let mut out = Vec::new();
    let sink = abi::LootPoolSink {
        ctx: (&raw mut out).cast(),
        put: pool,
    };
    for callback in callbacks {
        // SAFETY: the key and sink context remain valid for this synchronous callback.
        unsafe { callback(Str::new(key.as_bytes()), sink) };
    }
    out
}

unsafe extern "C" fn pool(ctx: *mut std::ffi::c_void, item: Str, count: u32, chance: f64) {
    use pumpkin_core::world::loot::LootAppendPool;
    // SAFETY: pools supplies a live, exclusively borrowed output vector for this call.
    let out = unsafe { &mut *ctx.cast::<Vec<LootAppendPool>>() };
    if out.len() >= 4096
        || !(1..=4096).contains(&count)
        || !chance.is_finite()
        || !(0.0..=1.0).contains(&chance)
    {
        return;
    }
    // SAFETY: the callback borrows the item identifier for the duration of this call.
    let item = unsafe { item.str() };
    if let Some(item) =
        pumpkin_data::item::Item::from_registry_key(item.trim_start_matches("minecraft:"))
    {
        out.push(LootAppendPool {
            item,
            count: count as i32,
            chance,
        });
    }
}

unsafe extern "C" fn generate(
    raw: WorldRef,
    player: PlayerRef,
    key: Str,
    seed: i64,
    pos: Pos,
    size: usize,
    sink: Sink,
) -> bool {
    if !(1..=54).contains(&size)
        || key.len == 0
        || key.len > 256
        || pos.x.unsigned_abs() > 30_000_000
        || pos.z.unsigned_abs() > 30_000_000
    {
        return false;
    }
    // SAFETY: the caller borrows both handles and the loot identifier.
    let (Some(world), Some(player)) = (unsafe { crate::content::world(raw) }, unsafe {
        crate::native::player(player)
    }) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return false;
    }
    // SAFETY: the caller borrows the loot identifier for this call.
    let Some(table) = world.get_loot_table(unsafe { key.str() }) else {
        return false;
    };
    let params = LootContextParameters {
        world: Some(world),
        position: Some(Vector3::new(
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        )),
        this_entity: Some(player as &dyn EntityBase),
        luck: player.living_entity.get_attribute_value(&Attributes::LUCK) as f32,
        ..Default::default()
    };
    let mut slots = vec![ItemStack::EMPTY.clone(); size];
    place_items_in_slots(
        &mut slots,
        generate_loot_from_handle(&table, seed, &params),
        seed,
    );
    let mut encoded = Vec::new();
    for (i, stack) in slots.iter().enumerate() {
        if stack.is_empty() {
            continue;
        }
        let Some(nbt) = stack.to_nbt() else {
            return false;
        };
        let bytes = Nbt::from(nbt).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES {
            return false;
        }
        encoded.push((i as u64, bytes));
    }
    for (i, bytes) in encoded {
        // SAFETY: the bytes remain live through the synchronous sink.
        unsafe { (sink.put)(sink.ctx, i, Str::new(&bytes)) };
    }
    true
}
