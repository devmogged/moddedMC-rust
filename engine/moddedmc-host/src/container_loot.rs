//! Container loot rolls without consuming a vanilla block entity's pending table.
use moddedmc_api::abi::{self, PlayerRef, Pos, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::EntityBase,
    world::loot::{LootContextParameters, generate_loot_from_handle, place_items_in_slots},
};
use pumpkin_data::{
    Block, BlockStateId, attributes::Attributes, damage::DamageType, entity::EntityType,
    item::Item, item_stack::ItemStack,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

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
    unlocks,
    first_stack,
    roll_with_luck,
};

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
    i32::from(world.get_loot_table(key).is_some())
}

unsafe extern "C" fn unlocks(raw: abi::EntityRef, locks: Str) -> bool {
    use pumpkin_nbt::deserializer::NbtReadHelperJava;
    if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&locks.len) || locks.ptr.is_null() {
        return false;
    }
    // SAFETY: the entity and NBT bytes are supplied for this call.
    let (Some(player), bytes) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            locks.bytes(),
        )
    }) else {
        return false;
    };
    let mut cursor = std::io::Cursor::new(bytes);
    let Ok(locks) = Nbt::read(&mut NbtReadHelperJava::new(&mut cursor)) else {
        return false;
    };
    if cursor.position() != bytes.len() as u64 {
        return false;
    }
    let held = player.inventory().held_item();
    ["lock", "Lock"].into_iter().all(|key| {
        locks
            .root_tag
            .get(key)
            .is_none_or(|lock| lock_matches(lock, &held))
    })
}

fn lock_matches(lock: &pumpkin_nbt::tag::NbtTag, held: &ItemStack) -> bool {
    use pumpkin_data::data_component_impl::LockImpl;
    use pumpkin_nbt::tag::NbtTag;
    if matches!(lock, NbtTag::String(key) if key.is_empty()) {
        return true;
    }
    LockImpl::read_data(lock).is_some_and(|lock| {
        let count = if held.is_empty() {
            0
        } else {
            i32::from(held.item_count)
        };
        // Reject unknown predicates before the native exact-component check.
        lock.predicate
            .child_tags
            .iter()
            .all(|(name, value)| match name.as_ref() {
                "items" => true,
                "components" => value.extract_compound().is_some(),
                "count" => integer_matches(count, value),
                "predicates" => value.extract_compound().is_some_and(|predicates| {
                    predicates
                        .child_tags
                        .iter()
                        .all(|(name, requirement)| lock_subpredicate(name, requirement, held))
                }),
                _ => false,
            })
            && lock.unlocks_with(held)
    })
}

fn integer_matches(actual: i32, expected: &pumpkin_nbt::tag::NbtTag) -> bool {
    use pumpkin_nbt::tag::NbtTag;
    match expected {
        NbtTag::Int(value) => actual == *value,
        NbtTag::Compound(bounds) => bounds.child_tags.iter().all(|(key, value)| {
            value.extract_int().is_some_and(|bound| match key.as_ref() {
                "min" => actual >= bound,
                "max" => actual <= bound,
                _ => false,
            })
        }),
        _ => false,
    }
}

fn lock_subpredicate(name: &str, requirement: &pumpkin_nbt::tag::NbtTag, held: &ItemStack) -> bool {
    use pumpkin_core::world::loot::matches_nbt_compound;
    use pumpkin_data::data_component_impl::{
        CustomDataImpl, DamageImpl, EnchantmentsImpl, StoredEnchantmentsImpl,
    };
    if held.is_empty() {
        return false;
    }
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "enchantments" => held
            .get_data_component::<EnchantmentsImpl>()
            .is_some_and(|actual| lock_enchantments(requirement, &actual.enchantment)),
        "stored_enchantments" => held
            .get_data_component::<StoredEnchantmentsImpl>()
            .is_some_and(|actual| lock_enchantments(requirement, &actual.enchantment)),
        "custom_data" => requirement.extract_compound().is_some_and(|requirement| {
            held.get_data_component::<CustomDataImpl>()
                .is_some_and(|actual| matches_nbt_compound(requirement, &actual.data))
        }),
        "damage" => held
            .get_max_damage()
            .zip(requirement.extract_compound())
            .is_some_and(|(maximum, requirement)| {
                let damage = held
                    .get_data_component::<DamageImpl>()
                    .map_or(0, |value| value.damage);
                requirement
                    .child_tags
                    .iter()
                    .all(|(key, value)| match key.as_ref() {
                        "damage" => integer_matches(damage, value),
                        "durability" => integer_matches(maximum.saturating_sub(damage), value),
                        _ => false,
                    })
            }),
        _ => false,
    }
}

fn lock_enchantments(
    requirement: &pumpkin_nbt::tag::NbtTag,
    entries: &[(&pumpkin_data::enchantment::Enchantment, i32)],
) -> bool {
    use pumpkin_data::tag::Taggable;
    use pumpkin_nbt::tag::NbtTag;
    let matches = |requirement: &NbtTag| {
        let Some(requirement) = requirement.extract_compound() else {
            return false;
        };
        entries.iter().any(|(enchantment, level)| {
            let resource_matches = |name: &str| {
                name.strip_prefix('#').map_or_else(
                    || {
                        enchantment.registry_key()
                            == name.strip_prefix("minecraft:").unwrap_or(name)
                    },
                    |tag| enchantment.is_tagged_with(tag) == Some(true),
                )
            };
            requirement
                .child_tags
                .iter()
                .all(|(key, value)| match key.as_ref() {
                    "levels" => integer_matches(*level, value),
                    "enchantments" => match value {
                        NbtTag::String(name) => resource_matches(name),
                        NbtTag::List(names) => names
                            .iter()
                            .any(|name| name.extract_string().is_some_and(resource_matches)),
                        _ => false,
                    },
                    _ => false,
                })
        })
    };
    match requirement {
        NbtTag::List(requirements) => requirements.iter().all(matches),
        NbtTag::Compound(_) => matches(requirement),
        _ => false,
    }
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
            let properties = &pumpkin_data::content::state(candidate.id.as_u32())?.properties;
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

fn emit_roll(stacks: &[ItemStack], sink: &Sink) -> bool {
    let mut encoded = Vec::new();
    for stack in stacks.iter().filter(|stack| !stack.is_empty()) {
        let Some(nbt) = stack.to_nbt() else {
            return false;
        };
        let bytes = Nbt::from(nbt).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES {
            return false;
        }
        encoded.push(bytes);
    }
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
}

static POOLS: std::sync::Mutex<Vec<PoolCallback>> = std::sync::Mutex::new(Vec::new());
static TABLES: std::sync::Mutex<Vec<abi::LootAppendTablesFn>> = std::sync::Mutex::new(Vec::new());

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
    let mut callbacks = crate::lock(&TABLES);
    if callbacks.is_empty() && !pumpkin_core::world::loot::install_loot_append_table_hook(tables) {
        tracing::error!("moddedmc: loot table append hook already installed");
        return;
    }
    callbacks.push(callback);
}

fn tables(
    key: &str,
    _: &LootContextParameters<'_>,
) -> Vec<pumpkin_core::world::loot::LootAppendTable> {
    let callbacks = crate::lock(&TABLES).clone();
    let mut output = Vec::new();
    for callback in callbacks {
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

pub fn register(callback: Option<PoolCallback>) {
    let Some(callback) = callback else { return };
    let mut callbacks = crate::lock(&POOLS);
    if callbacks.is_empty() && !pumpkin_core::world::loot::install_loot_append_hook(pools) {
        tracing::error!("moddedmc: loot pool hook already installed");
        return;
    }
    callbacks.push(callback);
}

fn pools(
    key: &str,
    params: &LootContextParameters<'_>,
) -> Vec<pumpkin_core::world::loot::LootAppendPool> {
    let callbacks = crate::lock(&POOLS).clone();
    let tool = params.tool.as_ref().filter(|tool| !tool.is_empty());
    let mut saved_context = None;
    let mut out = Vec::new();
    let sink = abi::LootPoolSink {
        ctx: (&raw mut out).cast(),
        put: pool,
    };
    for callback in callbacks {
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
    player: PlayerRef,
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
    let (Some(world), Some(player)) = (unsafe { crate::content::world(raw) }, unsafe {
        crate::native::player(player)
    }) else {
        return None;
    };
    if !std::ptr::eq(world, player.world().as_ref()) {
        return None;
    }
    // SAFETY: the caller borrows the loot identifier for this call.
    let table = world.get_loot_table(unsafe { key.str() })?;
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
    let Some(loot) = roll_container(raw, player, key, seed, pos) else {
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
mod tests {
    use super::*;

    #[test]
    fn lookup_accepts_vanilla_shorthand_and_rejects_malformed_keys() {
        for key in ["chests/simple_dungeon", "minecraft:empty", "example:custom"] {
            assert!(valid_loot_key(key));
        }
        for key in [
            "",
            "minecraft:",
            ":empty",
            "MINECRAFT:empty",
            "test:one:two",
        ] {
            assert!(!valid_loot_key(key));
        }
    }

    #[test]
    fn weighted_loot_references_accept_vanilla_ids() {
        let end_city = "minecraft:chests/end_city_treasure";
        for entry in ["quark:music_disc_endermosh", "minecraft:gold_ingot"] {
            assert!(valid_weighted_entry_ids(end_city, entry, false));
        }
        let stronghold = "minecraft:chests/stronghold_library";
        assert!(valid_weighted_entry_ids(end_city, stronghold, true));
        assert!(!valid_weighted_entry_ids(end_city, end_city, true));
        assert!(!valid_weighted_entry_ids(end_city, "minecraft:", false));
        assert!(!valid_weighted_entry_ids(
            "Minecraft:end_city",
            stronghold,
            true
        ));
    }

    #[test]
    fn selects_actual_age_without_changing_other_properties() -> Result<(), &'static str> {
        let wheat = Block::WHEAT.default_state.id;
        let (mature, max) =
            select_integer_state(wheat, "age", 7).ok_or("wheat has no mature age")?;
        assert_eq!(max, 7);
        assert_ne!(mature, wheat);
        assert!(select_integer_state(wheat, "age", 8).is_none());
        assert!(select_integer_state(Block::STONE.default_state.id, "age", 0).is_none());
        Ok(())
    }
}
