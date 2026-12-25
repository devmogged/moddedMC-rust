//! Container loot rolls without consuming a vanilla block entity's pending table.
mod lock;

use bytes::Bytes;
use moddedmc_api::abi::{self, PlayerRef, Pos, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::EntityBase,
    world::loot::{LootContextParameters, generate_loot_from_handle, place_items_in_slots},
};
use pumpkin_data::{
    Block, BlockStateId, attributes::Attributes, damage::DamageType, entity::EntityType,
    item::Item, item_stack::ItemStack, tag::Taggable,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

pub mod result_transform;

pub static CONTAINER_LOOT: abi::ContainerLootV1 = abi::ContainerLootV1 {
    size: size_of::<abi::ContainerLootV1>(),
    generate,
    register_pools,
    register_context_pools,
    item_block_state,
    integer_state,
    roll_block,
    roll_entity,
    register_tables,
    register_weighted_entry,
    table_exists,
    table_ids,
    unlocks: lock::unlocks,
    first_stack,
    register_result_transform: result_transform::register,
    roll_with_luck,
    register_entity_pools,
    generate_ambient,
};

pub static ENTITY_LOOT: abi::EntityLootV1 = abi::EntityLootV1 {
    size: size_of::<abi::EntityLootV1>(),
    roll_at,
    roll_gift,
};

unsafe extern "C" fn roll_at(raw: abi::EntityRef, key: Str, sink: Sink) -> bool {
    // SAFETY: this callback borrows the entity and table name until the sink returns.
    unsafe { roll_for_entity(raw, key, None, &sink) }
}

unsafe extern "C" fn roll_gift(
    raw: abi::EntityRef,
    key: Str,
    tool: Str,
    luck: f32,
    sink: Sink,
) -> bool {
    if !luck.is_finite() {
        return false;
    }
    let tool = if tool.len == 0 {
        None
    } else {
        let Some(stack) = crate::stacks::read_stack(tool) else {
            return false;
        };
        Some(stack)
    };
    // SAFETY: this callback borrows the entity and table name until the sink returns.
    unsafe { roll_for_entity(raw, key, Some((tool, luck)), &sink) }
}

unsafe fn roll_for_entity(
    raw: abi::EntityRef,
    key: Str,
    gift: Option<(Option<ItemStack>, f32)>,
    sink: &Sink,
) -> bool {
    if key.len == 0 || key.len > 256 || key.ptr.is_null() {
        return false;
    }
    // SAFETY: the mod lends the callback entity and table name for this call.
    let (Some(actor), Ok(key)) = (
        unsafe { crate::content::entity(raw) },
        std::str::from_utf8(unsafe { key.bytes() }),
    ) else {
        return false;
    };
    if !valid_loot_key(key) {
        return false;
    }
    let native = actor.get_entity();
    let world = native.world.load();
    let Some(table) = world.get_loot_table(key) else {
        return false;
    };
    let mut params = LootContextParameters {
        world: Some(&world),
        position: Some(native.pos.load()),
        world_time: world.get_time_of_day() as u64,
        is_raining: Some(world.is_raining()),
        is_thundering: Some(world.is_thundering()),
        ..Default::default()
    };
    if let Some((tool, luck)) = gift {
        params.this_entity = Some(actor);
        params.tool = tool;
        params.luck = luck;
    }
    let seed = pumpkin_util::random::get_seed() as i64;
    emit_roll(&generate_loot_from_handle(&table, seed, &params), sink)
}

fn valid_loot_key(key: &str) -> bool {
    if key.contains(':') {
        return crate::valid_resource_id(key);
    }
    !key.is_empty() && key.chars().all(|c| crate::ns_char(c) || c == '/')
}

unsafe extern "C" fn table_exists(raw: WorldRef, key: Str) -> i32 {
    if key.len == 0 || key.len > 256 {
        return -1;
    }
    // SAFETY: the caller lends the key bytes and world for this synchronous lookup.
    let (Ok(key), Some(world)) = (std::str::from_utf8(unsafe { key.bytes() }), unsafe {
        crate::content::world(raw)
    }) else {
        return -1;
    };
    if !valid_loot_key(key) {
        return -1;
    }
    i32::from(builtin_empty(key) || world.get_loot_table(key).is_some())
}

fn builtin_empty(key: &str) -> bool {
    matches!(key, "empty" | "minecraft:empty")
}

unsafe extern "C" fn table_ids(raw: WorldRef, out: Sink) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(server) =
        (unsafe { crate::content::world(raw) }).and_then(|world| world.server.upgrade())
    else {
        return false;
    };
    for (index, id) in server
        .datapack_manager
        .get_loot_table_names()
        .iter()
        .enumerate()
    {
        // SAFETY: the ID bytes are live through the synchronous sink call.
        unsafe { (out.put)(out.ctx, index as u64, Str::from(id.as_str())) };
    }
    true
}

pub type WeightedEntry = (String, u32, pumpkin_core::world::loot::DynamicLootEntry);

unsafe extern "C" fn register_weighted_entry(reg: abi::Reg, raw: abi::LootWeightedEntry) -> i32 {
    use pumpkin_core::world::loot::{
        DynamicLootCondition, DynamicLootEntry, DynamicLootEntryKind, DynamicLootFunction,
        LootFunctionKind, LootNumberProvider,
    };
    if raw.table.len == 0
        || raw.table.len > 256
        || raw.id.len == 0
        || raw.id.len > 256
        || raw.min_count > raw.max_count
        || raw.max_count > 4096
        || (raw.table_reference && (raw.min_count != 1 || raw.max_count != 1))
    {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: registration borrows the identifiers and staging handle for this call.
    let (table, id, stage) =
        unsafe { (raw.table.str(), raw.id.str(), crate::native::staging(reg)) };
    if !valid_weighted_entry_ids(table, id, raw.table_reference) {
        return abi::code::INVALID_DEFINITION;
    }
    let (kind, functions) = if raw.table_reference {
        (DynamicLootEntryKind::Table(id.to_owned()), Vec::new())
    } else {
        let count = if raw.min_count == raw.max_count {
            LootNumberProvider::Constant(f64::from(raw.min_count))
        } else {
            LootNumberProvider::Uniform {
                min: f64::from(raw.min_count),
                max: f64::from(raw.max_count),
            }
        };
        (
            DynamicLootEntryKind::Item(id.to_owned()),
            vec![DynamicLootFunction {
                kind: LootFunctionKind::SetCount { count, add: false },
                enchantment: None,
                condition: DynamicLootCondition::None,
            }],
        )
    };
    stage.loot_weighted_entries.push((
        table.to_owned(),
        raw.pool,
        DynamicLootEntry {
            kind,
            weight: raw.weight,
            quality: raw.quality,
            condition: DynamicLootCondition::None,
            functions,
        },
    ));
    abi::code::OK
}

fn valid_weighted_entry_ids(table: &str, entry: &str, table_reference: bool) -> bool {
    crate::valid_resource_id(table)
        && crate::valid_resource_id(entry)
        && (!table_reference || table != entry)
}

pub fn commit_weighted_entries(entries: Vec<WeightedEntry>) {
    for (table, pool, entry) in entries {
        pumpkin_core::world::loot::register_loot_pool_entry(table, pool, entry);
    }
}

unsafe extern "C" fn item_block_state(item: Str) -> u32 {
    if item.len == 0 || item.len > 256 {
        return abi::UNLOADED_STATE;
    }
    // SAFETY: the item identifier is borrowed for the call.
    let item = unsafe { item.str() };
    Item::from_registry_key(item.trim_start_matches("minecraft:"))
        .and_then(|item| Block::from_item_id(item.id))
        .filter(|block| !block.is_air())
        .map_or(abi::UNLOADED_STATE, |block| block.default_state.id.as_u32())
}

fn select_integer_state(state: BlockStateId, key: &str, value: i32) -> Option<(BlockStateId, i32)> {
    let block = Block::from_state_id(state);
    if let Some(entry) = pumpkin_data::content::state(state.as_u32()) {
        let mut max = i32::MIN;
        let mut target = None;
        for candidate in block.states {
            let properties = pumpkin_data::content::state(candidate.id.as_u32())?.properties;
            let number = properties.get(key)?.parse::<i32>().ok()?;
            max = max.max(number);
            if number == value
                && properties.len() == entry.properties.len()
                && entry
                    .properties
                    .iter()
                    .all(|(name, old)| name == key || properties.get(name) == Some(old))
            {
                target = Some(candidate.id);
            }
        }
        return Some((target?, max));
    }
    let property = |state: BlockStateId| {
        block
            .property_values(state)
            .find(|property| property.key_str() == key)
    };
    let mut max = i32::MIN;
    for candidate in block.states {
        let age = property(candidate.id)?.value_str().parse::<i32>().ok()?;
        max = max.max(age);
    }
    let target = block.parse_property(key, &value.to_string()).ok()?;
    Some((block.with_property(state, target)?, max))
}

unsafe extern "C" fn integer_state(state: u32, key: Str, value: i32, max: *mut i32) -> u32 {
    if max.is_null() || key.len == 0 || key.len > 256 {
        return abi::UNLOADED_STATE;
    }
    // SAFETY: the property identifier is borrowed for the call.
    let Some((state, highest)) = BlockStateId::from_runtime_id(state)
        .and_then(|state| select_integer_state(state, unsafe { key.str() }, value))
    else {
        return abi::UNLOADED_STATE;
    };
    // SAFETY: the caller provides a writable output.
    unsafe { max.write(highest) };
    state.as_u32()
}

/// Canonical, complete nonempty result bytes shared with every native
/// result-transform input. Never expose any partial encoding to a sink.
fn encode_loot_result(stacks: &[ItemStack]) -> Option<Vec<Bytes>> {
    let mut encoded = Vec::new();
    let mut total_bytes = 0;
    for stack in stacks.iter().filter(|stack| !stack.is_empty()) {
        if encoded.len() >= abi::MAX_LOOT_RESULT_STACKS {
            return None;
        }
        let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES
            || bytes.len() > abi::MAX_LOOT_RESULT_BYTES - total_bytes
        {
            return None;
        }
        total_bytes += bytes.len();
        encoded.push(bytes);
    }
    Some(encoded)
}

fn emit_roll(stacks: &[ItemStack], sink: &Sink) -> bool {
    let Some(encoded) = encode_loot_result(stacks) else {
        return false;
    };
    for (index, bytes) in encoded.iter().enumerate() {
        // SAFETY: the bytes remain live until the synchronous sink returns.
        unsafe { (sink.put)(sink.ctx, index as u64, Str::new(bytes)) };
    }
    true
}

fn origin(pos: Pos) -> Vector3<f64> {
    Vector3::new(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z))
}

unsafe extern "C" fn roll_block(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    tool: Str,
    seed: i64,
    sink: Sink,
) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), Some(state)) = (
        unsafe { crate::content::world(raw) },
        BlockStateId::from_runtime_id(state),
    ) else {
        return false;
    };
    let tool = if tool.len == 0 {
        ItemStack::EMPTY.clone()
    } else {
        let Some(tool) = crate::stacks::read_stack(tool) else {
            return false;
        };
        tool
    };
    let block = Block::from_state_id(state);
    let Some(key) = block.loot_table else {
        return true;
    };
    let Some(table) = world.get_loot_table(key) else {
        return false;
    };
    let params = LootContextParameters {
        world: Some(world),
        position: Some(origin(pos)),
        block_state: Some(state.to_state()),
        tool: Some(tool),
        world_time: world.get_time_of_day() as u64,
        is_raining: Some(world.is_raining()),
        is_thundering: Some(world.is_thundering()),
        ..Default::default()
    };
    emit_roll(&generate_loot_from_handle(&table, seed, &params), &sink)
}

unsafe extern "C" fn roll_entity(
    raw: WorldRef,
    pos: Pos,
    key: Str,
    entity: Str,
    damage: Str,
    seed: i64,
    sink: Sink,
) -> bool {
    if [key, entity, damage]
        .iter()
        .any(|value| value.len == 0 || value.len > 256)
    {
        return false;
    }
    // SAFETY: the world and identifiers are borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }).and_then(crate::content::shared)
    else {
        return false;
    };
    // SAFETY: the caller borrows all three identifiers for this call.
    let (key, entity, damage) = unsafe { (key.str(), entity.str(), damage.str()) };
    let Some(table) = world.get_loot_table(key) else {
        return false;
    };
    let Some(entity_type) = EntityType::from_name(entity) else {
        return false;
    };
    let Some(damage_type) = DamageType::from_name(damage.trim_start_matches("minecraft:")) else {
        return false;
    };
    let actor = pumpkin_core::entity::r#type::from_type(
        entity_type,
        origin(pos),
        &world,
        uuid::Uuid::new_v4(),
    );
    let params = LootContextParameters {
        world: Some(&world),
        position: Some(origin(pos)),
        this_entity: Some(actor.as_ref()),
        damage_type: Some(damage_type),
        killed_by_player: Some(false),
        is_on_fire: Some(false),
        world_time: world.get_time_of_day() as u64,
        is_raining: Some(world.is_raining()),
        is_thundering: Some(world.is_thundering()),
        ..Default::default()
    };
    emit_roll(&generate_loot_from_handle(&table, seed, &params), &sink)
}

unsafe extern "C" fn roll_with_luck(
    raw: WorldRef,
    key: Str,
    luck: f32,
    seed: i64,
    sink: Sink,
) -> bool {
    if key.len == 0 || key.len > 256 || !luck.is_finite() {
        return false;
    }
    // SAFETY: the caller lends the world and identifier for this synchronous roll.
    let (Some(world), Ok(key)) = (
        unsafe { crate::content::world(raw) }.and_then(crate::content::shared),
        std::str::from_utf8(unsafe { key.bytes() }),
    ) else {
        return false;
    };
    if !valid_loot_key(key) {
        return false;
    }
    let Some(table) = world.get_loot_table(key) else {
        return false;
    };
    let params = LootContextParameters {
        world: Some(&world),
        luck,
        ..Default::default()
    };
    emit_roll(&generate_loot_from_handle(&table, seed, &params), &sink)
}

#[derive(Clone, Copy)]
pub enum PoolCallback {
    Legacy(abi::LootPoolsFn),
    Context(abi::LootContextPoolsFn),
    Entity(abi::LootEntityPoolsFn),
}

static POOLS: crate::native::HookList<PoolCallback> = crate::native::HookList::new();
static TABLES: crate::native::HookList<abi::LootAppendTablesFn> = crate::native::HookList::new();

unsafe extern "C" fn register_tables(reg: abi::Reg, callback: abi::LootAppendTablesFn) -> i32 {
    // SAFETY: registration supplies the live staging handle.
    let stage = unsafe { crate::native::staging(reg) };
    if stage.loot_tables.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.loot_tables = Some(callback);
    abi::code::OK
}

pub fn commit_tables(callback: Option<abi::LootAppendTablesFn>) {
    let Some(callback) = callback else {
        return;
    };
    if !TABLES.push_if_installed(callback, || {
        pumpkin_core::world::loot::install_loot_append_table_hook(tables)
    }) {
        tracing::error!("moddedmc: loot table append hook already installed");
    }
}

fn tables(
    key: &str,
    _: &LootContextParameters<'_>,
) -> Vec<pumpkin_core::world::loot::LootAppendTable> {
    let Some(callbacks) = TABLES.snapshot() else {
        return Vec::new();
    };
    let mut output = Vec::new();
    for &callback in callbacks.iter() {
        let mut entries = Vec::new();
        let sink = Sink {
            ctx: (&raw mut entries).cast(),
            put: append_table,
        };
        // SAFETY: the table key and sink are live until the callback returns.
        unsafe { callback(Str::from(key), sink) };
        output.extend(
            entries
                .into_iter()
                .filter(|entry: &pumpkin_core::world::loot::LootAppendTable| entry.key != key),
        );
    }
    output
}

unsafe extern "C" fn append_table(ctx: *mut std::ffi::c_void, mode: u64, id: Str) {
    use pumpkin_core::world::loot::LootAppendTable;
    // SAFETY: the host lends the exclusive output vector and id to this sink.
    let entries = unsafe { &mut *ctx.cast::<Vec<LootAppendTable>>() };
    if entries.len() >= 256 || mode > 1 || id.len > 256 {
        return;
    }
    // SAFETY: the identifier is borrowed for the duration of this call.
    let id = unsafe { id.str() };
    let Some((namespace, path)) = id.split_once(':') else {
        return;
    };
    let character = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c);
    if namespace.is_empty()
        || path.is_empty()
        || !namespace.chars().all(character)
        || !path.chars().all(|c| character(c) || c == '/')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || entries.iter().any(|entry| entry.key == id)
    {
        return;
    }
    entries.push(LootAppendTable {
        key: id.to_owned(),
        inherit_modifiers: mode == 1,
    });
}

unsafe extern "C" fn register_pools(reg: abi::Reg, callback: abi::LootPoolsFn) -> i32 {
    // SAFETY: registration passes the current live staging handle.
    let stage = unsafe { crate::native::staging(reg) };
    if stage.loot_pools.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.loot_pools = Some(PoolCallback::Legacy(callback));
    abi::code::OK
}

unsafe extern "C" fn register_context_pools(
    reg: abi::Reg,
    callback: abi::LootContextPoolsFn,
) -> i32 {
    // SAFETY: registration passes the current live staging handle.
    let stage = unsafe { crate::native::staging(reg) };
    if stage.loot_pools.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.loot_pools = Some(PoolCallback::Context(callback));
    abi::code::OK
}

unsafe extern "C" fn register_entity_pools(reg: abi::Reg, callback: abi::LootEntityPoolsFn) -> i32 {
    // SAFETY: registration passes the current live staging handle.
    let stage = unsafe { crate::native::staging(reg) };
    if stage.loot_pools.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    stage.loot_pools = Some(PoolCallback::Entity(callback));
    abi::code::OK
}

pub fn register(callback: Option<PoolCallback>) {
    let Some(callback) = callback else { return };
    if !POOLS.push_if_installed(callback, || {
        pumpkin_core::world::loot::install_loot_append_hook(pools)
    }) {
        tracing::error!("moddedmc: loot pool hook already installed");
    }
}

fn pools(
    key: &str,
    params: &LootContextParameters<'_>,
) -> Vec<pumpkin_core::world::loot::LootAppendPool> {
    let Some(callbacks) = POOLS.snapshot() else {
        return Vec::new();
    };
    let tool = params.tool.as_ref().filter(|tool| !tool.is_empty());
    let mut saved_context = None;
    let mut out = Vec::new();
    let sink = abi::LootPoolSink {
        ctx: (&raw mut out).cast(),
        put: pool,
    };
    for &callback in callbacks.iter() {
        match callback {
            PoolCallback::Legacy(callback) => {
                // SAFETY: the key and sink are live for the synchronous callback.
                unsafe { callback(Str::from(key), sink) };
            }
            PoolCallback::Context(callback) => {
                let (id, bytes) = saved_context.get_or_insert_with(|| {
                    let id =
                        tool.map_or_else(std::borrow::Cow::default, |tool| tool.item.identifier());
                    let bytes = tool
                        .and_then(ItemStack::to_nbt)
                        .map(|nbt| Nbt::from(nbt).write_canonical())
                        .filter(|bytes| bytes.len() <= abi::MAX_STACK_BYTES)
                        .unwrap_or_default();
                    (id, bytes)
                });
                let context = abi::LootPoolContext {
                    tool_id: Str::from(id.as_ref()),
                    tool_nbt: Str::new(bytes),
                    silk_touch: tool.map_or(0, |tool| {
                        tool.get_enchantment_level(&pumpkin_data::Enchantment::SILK_TOUCH)
                    }),
                    fortune: tool.map_or(0, |tool| {
                        tool.get_enchantment_level(&pumpkin_data::Enchantment::FORTUNE)
                    }),
                    luck: params.luck,
                };
                // SAFETY: the context, borrowed data and sink are live for this callback.
                unsafe { callback(Str::from(key), &raw const context, sink) };
            }
            PoolCallback::Entity(callback) => {
                let Some(entity) = params.this_entity.filter(|_| params.damage_type.is_some())
                else {
                    continue;
                };
                let entity_type: std::borrow::Cow<'_, str> = crate::mobs::registered_kind(entity)
                    .map_or_else(
                        || {
                            format!(
                                "minecraft:{}",
                                entity.get_entity().entity_type.registry_key()
                            )
                            .into()
                        },
                        std::borrow::Cow::Borrowed,
                    );
                // Projectiles retain their launch weapon; the attacker's current hand
                // is not authoritative for a delayed hit.
                let projectile_weapon = params.direct_killer_entity.and_then(|direct| {
                    use pumpkin_core::entity::projectile::{
                        arrow::ArrowEntity, trident::TridentEntity,
                    };
                    direct.cast_any().downcast_ref::<ArrowEntity>().map_or_else(
                        || {
                            direct
                                .cast_any()
                                .downcast_ref::<TridentEntity>()
                                .map(|trident| crate::read(&trident.item_stack).clone())
                        },
                        ArrowEntity::get_weapon_item,
                    )
                });
                let weapon = projectile_weapon
                    .as_ref()
                    .or(params.direct_attacker_weapon.as_ref())
                    .filter(|stack| !stack.is_empty());
                let bytes = weapon
                    .and_then(ItemStack::to_nbt)
                    .map(|nbt| Nbt::from(nbt).write_canonical())
                    .filter(|bytes| bytes.len() <= abi::MAX_STACK_BYTES)
                    .unwrap_or_default();
                let context = abi::LootEntityContext {
                    entity_type: Str::from(entity_type.as_ref()),
                    weapon_nbt: Str::new(&bytes),
                    fortune: weapon.map_or(0, |stack| {
                        stack.get_enchantment_level(&pumpkin_data::Enchantment::FORTUNE)
                    }),
                };
                // SAFETY: the context, borrowed data and sink are live for this callback.
                unsafe { callback(Str::from(key), &raw const context, sink) };
            }
        }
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

fn roll_container(
    raw: WorldRef,
    player: Option<PlayerRef>,
    key: Str,
    seed: i64,
    pos: Pos,
) -> Option<Vec<ItemStack>> {
    if key.len == 0
        || key.ptr.is_null()
        || key.len > 256
        || pos.x.unsigned_abs() > 30_000_000
        || pos.z.unsigned_abs() > 30_000_000
    {
        return None;
    }
    // SAFETY: the caller borrows both handles and the loot identifier.
    let world = unsafe { crate::content::world(raw) }?;
    let player = match player {
        Some(player) => {
            // SAFETY: the player is borrowed for this roll and validated against the world.
            let player = unsafe { crate::native::player(player) }?;
            if !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            Some(player)
        }
        None => None,
    };
    // SAFETY: the caller borrows the loot identifier for this call.
    let key = unsafe { key.str() };
    let Some(table) = world.get_loot_table(key) else {
        return builtin_empty(key).then(Vec::new);
    };
    let params = LootContextParameters {
        world: Some(world),
        position: Some(Vector3::new(
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        )),
        this_entity: player.map(|player| player as &dyn EntityBase),
        luck: player.map_or(0.0, |player| {
            player.living_entity.get_attribute_value(&Attributes::LUCK) as f32
        }),
        ..Default::default()
    };
    Some(generate_loot_from_handle(&table, seed, &params))
}

unsafe extern "C" fn first_stack(
    raw: WorldRef,
    player: PlayerRef,
    key: Str,
    seed: i64,
    pos: Pos,
    sink: Sink,
) -> bool {
    let Some(loot) = roll_container(raw, Some(player), key, seed, pos) else {
        return false;
    };
    loot.first()
        .is_none_or(|stack| emit_roll(std::slice::from_ref(stack), &sink))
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
    generate_inventory(raw, Some(player), key, seed, pos, size, &sink)
}

unsafe extern "C" fn generate_ambient(
    raw: WorldRef,
    key: Str,
    seed: i64,
    pos: Pos,
    size: usize,
    sink: Sink,
) -> bool {
    generate_inventory(raw, None, key, seed, pos, size, &sink)
}

fn generate_inventory(
    raw: WorldRef,
    player: Option<PlayerRef>,
    key: Str,
    seed: i64,
    pos: Pos,
    size: usize,
    sink: &Sink,
) -> bool {
    if !(1..=54).contains(&size) {
        return false;
    }
    let Some(loot) = roll_container(raw, player, key, seed, pos) else {
        return false;
    };
    let mut slots = vec![ItemStack::EMPTY.clone(); size];
    place_items_in_slots(&mut slots, loot, seed);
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

#[cfg(test)]
#[test]
fn direct_roll_refuses_oversized_result_before_emitting_any_stack() {
    unsafe extern "C" fn count(ctx: *mut std::ffi::c_void, _key: u64, _bytes: Str) {
        // SAFETY: the synchronous test sink owns an exclusive borrow of this counter.
        unsafe { *ctx.cast::<usize>() += 1 };
    }

    let mut emitted = 0usize;
    let sink = Sink {
        ctx: std::ptr::from_mut(&mut emitted).cast(),
        put: count,
    };
    let mut stacks = vec![ItemStack::new(1, &Item::STONE); abi::MAX_LOOT_RESULT_STACKS + 1];
    assert!(!emit_roll(&stacks, &sink));
    assert_eq!(emitted, 0);
    // Empty engine entries aren't emitted and don't consume result stack slots.
    stacks[abi::MAX_LOOT_RESULT_STACKS] = ItemStack::EMPTY.clone();
    assert!(emit_roll(&stacks, &sink));
    assert_eq!(emitted, abi::MAX_LOOT_RESULT_STACKS);
}
