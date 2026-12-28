//! Non-destructive generation of loot inventory slots.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, Pos, RegistrationError, Registry, abi,
    content::World,
};
use std::ffi::c_void;

#[derive(Clone, Copy)]
pub struct ContainerLoot(InterfacePrefix<abi::ContainerLootV1>);

pub fn require() -> Result<ContainerLoot, InterfaceUnavailable> {
    // SAFETY: this is the published table for container_loot v1.
    unsafe {
        InterfacePrefix::require(
            abi::CONTAINER_LOOT,
            1,
            std::mem::offset_of!(abi::ContainerLootV1, register_pools),
        )
    }
    .map(ContainerLoot)
}

pub struct LootPool {
    pub item: String,
    pub count: u32,
    pub chance: f64,
}
pub type LootPools = fn(&str) -> Vec<LootPool>;
static POOLS: std::sync::OnceLock<LootPools> = std::sync::OnceLock::new();

/// The actual loot roll's tool, not the player's currently selected item.
pub struct LootContext<'a> {
    pub tool_id: Option<&'a str>,
    pub tool_nbt: &'a [u8],
    pub silk_touch: i32,
    pub fortune: i32,
    pub luck: f32,
}
pub type ContextLootPools = fn(&str, LootContext<'_>) -> Vec<LootPool>;
static CONTEXT_POOLS: std::sync::OnceLock<ContextLootPools> = std::sync::OnceLock::new();

pub struct EntityLootContext<'a> {
    pub entity_type: &'a str,
    pub weapon_nbt: &'a [u8],
    pub fortune: i32,
}
pub type EntityLootPools = fn(&str, EntityLootContext<'_>) -> Vec<LootPool>;
static ENTITY_POOLS: std::sync::OnceLock<EntityLootPools> = std::sync::OnceLock::new();

unsafe extern "C" fn supply_entity_pools(
    table: abi::Str,
    context: *const abi::LootEntityContext,
    out: abi::LootPoolSink,
) {
    crate::guard("entity loot pools", (), || {
        // SAFETY: the host borrows the context and its fields for this call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return;
        };
        let Some(callback) = ENTITY_POOLS.get() else {
            return;
        };
        // SAFETY: all strings and bytes are valid until the callback returns.
        let context = EntityLootContext {
            entity_type: unsafe { context.entity_type.str() },
            weapon_nbt: unsafe { context.weapon_nbt.bytes() },
            fortune: context.fortune,
        };
        // SAFETY: the host lends the table identifier until this callback returns.
        let table = unsafe { table.str() };
        for pool in callback(table, context) {
            // SAFETY: the item and sink are live for this synchronous call.
            unsafe {
                (out.put)(
                    out.ctx,
                    abi::Str::from(pool.item.as_str()),
                    pool.count,
                    pool.chance,
                )
            };
        }
    });
}

pub struct LootTableAppend {
    pub table: String,
    pub inherit_modifiers: bool,
}

/// One completed loot roll. The RNG is the same stream used to generate these stacks.
pub struct LootResult<'a>(&'a abi::LootResultContext);

impl LootResult<'_> {
    pub fn table(&self) -> &str {
        // SAFETY: the host lends the table identifier for the callback.
        unsafe { self.0.table.str() }
    }

    pub fn stacks(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        // SAFETY: the host lends the slice and all stack byte ranges for the callback.
        let stacks = unsafe { std::slice::from_raw_parts(self.0.stacks, self.0.len) };
        stacks.iter().map(|stack| unsafe { stack.bytes() })
    }

    pub fn next_f32(&mut self) -> f32 {
        // SAFETY: the context owns exclusive access to this borrowed RNG.
        unsafe { (self.0.next_f32)(self.0.rng) }
    }

    pub fn next_bounded_i32(&mut self, bound: i32) -> Option<i32> {
        // SAFETY: the context owns exclusive access to this borrowed RNG.
        (bound > 0).then(|| unsafe { (self.0.next_bounded_i32)(self.0.rng, bound) })
    }
}

pub trait LootResultTransform {
    /// Return None to keep the result, or Some with the entire replacement in order.
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>>;
}

unsafe extern "C" fn transform_result<T: LootResultTransform>(
    raw: *const abi::LootResultContext,
    out: abi::Sink,
) -> bool {
    crate::guard("loot result transform", false, || {
        // SAFETY: the host lends the context and all its fields until the callback returns.
        let mut roll = LootResult(unsafe { &*raw });
        let Some(stacks) = T::transform(&mut roll) else {
            return false;
        };
        emit_transform_result(&stacks, &out)
    })
}

// Reject an invalid replacement before crossing the sink boundary. The host
// continues to validate canonical saved stacks, including for non-Rust mods.
fn emit_transform_result(stacks: &[Vec<u8>], out: &abi::Sink) -> bool {
    let mut budget = abi::MAX_LOOT_RESULT_BYTES;
    if stacks.len() > abi::MAX_LOOT_RESULT_STACKS
        || !stacks.iter().all(|stack| {
            let len = stack.len();
            if len == 0 || len > abi::MAX_STACK_BYTES || len > budget {
                return false;
            }
            budget -= len;
            true
        })
    {
        return false;
    }
    for (index, stack) in stacks.iter().enumerate() {
        // SAFETY: the synchronous host sink copies the borrowed stack.
        unsafe { (out.put)(out.ctx, index as u64, abi::Str::new(stack)) };
    }
    true
}

#[cfg(test)]
#[test]
fn result_transform_preflights_before_first_sink_call() {
    let mut seen = Rolls::default();
    let sink = abi::Sink {
        ctx: std::ptr::from_mut(&mut seen).cast(),
        put: collect_roll,
    };
    assert!(!emit_transform_result(&[vec![7], Vec::new()], &sink));
    assert!(!emit_transform_result(
        &vec![vec![1]; abi::MAX_LOOT_RESULT_STACKS + 1],
        &sink,
    ));
    assert!(!emit_transform_result(
        &vec![vec![1; abi::MAX_STACK_BYTES]; abi::MAX_LOOT_RESULT_BYTES / abi::MAX_STACK_BYTES + 1],
        &sink,
    ));
    assert!(seen.stacks.is_empty());
    assert!(!seen.invalid);

    // An intentional empty result is still a valid replacement.
    assert!(emit_transform_result(&[], &sink));
    assert!(emit_transform_result(&[vec![7], vec![8, 9]], &sink));
    assert_eq!(seen.stacks, [vec![7], vec![8, 9]]);
}

pub enum WeightedLootKind<'a> {
    Item {
        id: &'a str,
        min_count: u32,
        max_count: u32,
    },
    Table(&'a str),
}

pub struct WeightedLootEntry<'a> {
    pub kind: WeightedLootKind<'a>,
    pub weight: i32,
    pub quality: i32,
}

pub type LootTables = fn(&str) -> Vec<LootTableAppend>;
static TABLES: std::sync::OnceLock<LootTables> = std::sync::OnceLock::new();

unsafe extern "C" fn supply_tables(table: abi::Str, out: abi::Sink) {
    crate::guard("loot append tables", (), || {
        if let Some(callback) = TABLES.get() {
            // SAFETY: the host lends the table ID and sink for this call.
            for entry in callback(unsafe { table.str() }) {
                unsafe {
                    (out.put)(
                        out.ctx,
                        u64::from(entry.inherit_modifiers),
                        abi::Str::from(entry.table.as_str()),
                    )
                };
            }
        }
    });
}

unsafe extern "C" fn supply_pools(table: abi::Str, out: abi::LootPoolSink) {
    crate::guard("loot pools", (), || {
        if let Some(callback) = POOLS.get() {
            for pool in callback(unsafe { table.str() }) {
                unsafe {
                    (out.put)(
                        out.ctx,
                        abi::Str::new(pool.item.as_bytes()),
                        pool.count,
                        pool.chance,
                    )
                };
            }
        }
    });
}

unsafe extern "C" fn supply_context_pools(
    table: abi::Str,
    context: *const abi::LootPoolContext,
    out: abi::LootPoolSink,
) {
    crate::guard("context loot pools", (), || {
        // SAFETY: the host borrows the context and its fields for this call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return;
        };
        let Some(callback) = CONTEXT_POOLS.get() else {
            return;
        };
        // SAFETY: the host supplies valid borrowed strings and bytes.
        let tool_id = unsafe { context.tool_id.str() };
        let context = LootContext {
            tool_id: (!tool_id.is_empty()).then_some(tool_id),
            tool_nbt: unsafe { context.tool_nbt.bytes() },
            silk_touch: context.silk_touch,
            fortune: context.fortune,
            luck: context.luck,
        };
        for pool in callback(unsafe { table.str() }, context) {
            // SAFETY: the item and sink remain valid for this synchronous call.
            unsafe {
                (out.put)(
                    out.ctx,
                    abi::Str::from(pool.item.as_str()),
                    pool.count,
                    pool.chance,
                )
            };
        }
    });
}

struct Output {
    slots: Vec<Option<Vec<u8>>>,
    valid: bool,
}

#[derive(Default)]
struct Rolls {
    stacks: Vec<Vec<u8>>,
    total_bytes: usize,
    invalid: bool,
}

unsafe extern "C" fn collect_roll(ctx: *mut c_void, index: u64, bytes: abi::Str) {
    // SAFETY: the synchronous call borrows this output.
    let out = unsafe { &mut *ctx.cast::<Rolls>() };
    if out.invalid {
        return;
    }
    if index != out.stacks.len() as u64
        || out.stacks.len() >= abi::MAX_LOOT_RESULT_STACKS
        || bytes.len == 0
        || bytes.len > abi::MAX_STACK_BYTES
        || bytes.len > abi::MAX_LOOT_RESULT_BYTES - out.total_bytes
        || bytes.ptr.is_null()
    {
        out.invalid = true;
        return;
    }
    out.total_bytes += bytes.len;
    // SAFETY: the bytes are borrowed for this call.
    out.stacks.push(unsafe { bytes.bytes() }.to_vec());
}

fn roll_output(call: impl FnOnce(abi::Sink) -> bool) -> Option<Vec<Vec<u8>>> {
    let mut out = Rolls::default();
    let sink = abi::Sink {
        ctx: (&raw mut out).cast(),
        put: collect_roll,
    };
    (call(sink) && !out.invalid).then_some(out.stacks)
}

unsafe extern "C" fn collect(ctx: *mut c_void, index: u64, bytes: abi::Str) {
    // SAFETY: the synchronous call borrows this output.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let Some(slot) = usize::try_from(index)
        .ok()
        .and_then(|i| out.slots.get_mut(i))
    else {
        out.valid = false;
        return;
    };
    if slot.is_some() || bytes.len == 0 || bytes.len > abi::MAX_STACK_BYTES {
        out.valid = false;
        return;
    }
    // SAFETY: host borrows the serialized stack for this callback.
    *slot = Some(unsafe { bytes.bytes() }.to_vec());
}

/// Live loot rolls independent of combat and death events.
#[derive(Clone, Copy)]
pub struct EntityLoot(&'static abi::EntityLootV1);

pub fn require_entity_loot() -> Result<EntityLoot, InterfaceUnavailable> {
    // SAFETY: this is the published entity_loot v1 table.
    unsafe { crate::require_interface(abi::ENTITY_LOOT, 1) }.map(EntityLoot)
}

impl EntityLoot {
    /// Use a chest-style origin without a player or a pending container.
    pub fn roll_at(self, entity: crate::entities::Entity<'_>, table: &str) -> Option<Vec<Vec<u8>>> {
        // SAFETY: the callback borrows the entity, identifier and sink for one roll.
        roll_output(|sink| unsafe { (self.0.roll_at)(entity.raw(), abi::Str::from(table), sink) })
    }

    /// Include this entity, the saved tool stack (if any) and the giver's luck.
    pub fn roll_gift(
        self,
        entity: crate::entities::Entity<'_>,
        table: &str,
        tool: Option<&[u8]>,
        luck: f32,
    ) -> Option<Vec<Vec<u8>>> {
        if tool.is_some_and(<[u8]>::is_empty) {
            return None;
        }
        // SAFETY: the entity and all byte slices are live through the synchronous roll.
        roll_output(|sink| unsafe {
            (self.0.roll_gift)(
                entity.raw(),
                abi::Str::from(table),
                abi::Str::new(tool.unwrap_or_default()),
                luck,
                sink,
            )
        })
    }
}

impl ContainerLoot {
    /// Check the active native catalog without rolling. Empty tables still exist.
    /// None means an older host, invalid input, or an unavailable world.
    pub fn table_exists(self, world: World<'_>, table: &str) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, table_exists))?;
        // SAFETY: the appended field is present, and the world and ID are borrowed for the call.
        match unsafe { ((&raw const (*api).table_exists).read())(world.raw(), table.into()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Snapshot of the current datapack loot table IDs.
    pub fn table_ids(self, world: World<'_>) -> Option<Vec<String>> {
        unsafe extern "C" fn id(ctx: *mut c_void, _: u64, value: abi::Str) {
            // SAFETY: the synchronous sink receives another borrowed UTF-8 ID.
            let ids = unsafe { &mut *ctx.cast::<Vec<String>>() };
            ids.push(unsafe { value.str() }.to_owned());
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, table_ids))?;
        let mut ids = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut ids).cast(),
            put: id,
        };
        // SAFETY: checked field, live world and synchronous sink context.
        unsafe { ((&raw const (*api).table_ids).read())(world.raw(), sink) }.then_some(ids)
    }

    /// Check native container locks encoded in a named-root NBT compound.
    /// The compound may contain lowercase lock and legacy Lock.
    pub fn unlocks(self, player: crate::entities::Entity<'_>, locks: &[u8]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, unlocks))
        else {
            return false;
        };
        // SAFETY: checked field and borrowed entity and lock NBT.
        unsafe { ((&raw const (*api).unlocks).read())(player.raw(), abi::Str::new(locks)) }
    }

    /// Require first-stack rolls and the preceding table list and lock operations.
    pub fn require_first_stack(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, first_stack))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:container_loot.first_stack",
                version: 1,
            })
    }

    /// Roll a container table with player context and take its first output.
    pub fn first_stack(
        self,
        world: World<'_>,
        player: &Player<'_>,
        table: &str,
        seed: i64,
        pos: Pos,
    ) -> Option<Option<Vec<u8>>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, first_stack))?;
        // SAFETY: checked field, borrowed handles, table ID and synchronous sink.
        let stacks = roll_output(|sink| unsafe {
            ((&raw const (*api).first_stack).read())(
                world.raw(),
                player.raw,
                abi::Str::from(table),
                seed,
                pos,
                sink,
            )
        })?;
        (stacks.len() <= 1).then(|| stacks.into_iter().next())
    }

    pub fn require_weighted_entries(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_weighted_entry
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    /// Append a competing entry to an existing zero-based pool of the active table.
    pub fn register_weighted_entry(
        self,
        reg: &mut Registry<'_>,
        table_id: &str,
        pool: u32,
        entry: WeightedLootEntry<'_>,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_weighted_entry
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let (id, min_count, max_count, table_reference) = match entry.kind {
            WeightedLootKind::Item {
                id,
                min_count,
                max_count,
            } => (id, min_count, max_count, false),
            WeightedLootKind::Table(id) => (id, 1, 1, true),
        };
        let raw = abi::LootWeightedEntry {
            table: abi::Str::from(table_id),
            id: abi::Str::from(id),
            pool,
            weight: entry.weight,
            quality: entry.quality,
            min_count,
            max_count,
            table_reference,
        };
        // SAFETY: the checked table, registration handle and identifiers are live.
        RegistrationError::from_code(unsafe { ((*table).register_weighted_entry)(reg.reg, raw) })
    }

    pub fn require_explicit_rolls(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, roll_entity))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    pub fn require_tables(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_tables))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    pub fn item_block_state(self, item: &str) -> Option<u32> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, item_block_state))?;
        // SAFETY: the table extension and identifier are live.
        let state = unsafe { ((*table).item_block_state)(abi::Str::from(item)) };
        (state != abi::UNLOADED_STATE).then_some(state)
    }

    pub fn integer_state(self, state: u32, property: &str, value: i32) -> Option<(u32, i32)> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, integer_state))?;
        let mut max = 0;
        // SAFETY: the table extension, identifier and output are live.
        let state = unsafe {
            ((*table).integer_state)(state, abi::Str::from(property), value, &raw mut max)
        };
        (state != abi::UNLOADED_STATE).then_some((state, max))
    }

    pub fn roll_block(
        self,
        world: World<'_>,
        pos: Pos,
        state: u32,
        tool: &[u8],
        seed: i64,
    ) -> Option<Vec<Vec<u8>>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, roll_block))?;
        // SAFETY: the synchronous call borrows world, tool and output.
        roll_output(|sink| unsafe {
            ((*table).roll_block)(world.raw(), pos, state, abi::Str::new(tool), seed, sink)
        })
    }

    pub fn roll_entity(
        self,
        world: World<'_>,
        pos: Pos,
        table_id: &str,
        entity: &str,
        damage: &str,
        seed: i64,
    ) -> Option<Vec<Vec<u8>>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, roll_entity))?;
        // SAFETY: the synchronous call borrows world, identifiers and output.
        roll_output(|sink| unsafe {
            ((*table).roll_entity)(
                world.raw(),
                pos,
                abi::Str::from(table_id),
                abi::Str::from(entity),
                abi::Str::from(damage),
                seed,
                sink,
            )
        })
    }

    /// Append native weighted tables using the same seeded random stream as
    /// the original table. This does not run global append callbacks again
    /// within the appended subtree.
    pub fn register_tables(
        self,
        reg: &mut Registry<'_>,
        callback: LootTables,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_tables))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*TABLES.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration handle and checked table are live.
        RegistrationError::from_code(unsafe { ((*table).register_tables)(reg.reg, supply_tables) })
    }

    pub fn require_luck_rolls(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, roll_with_luck))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:container_loot.roll_with_luck",
                version: 1,
            })
    }

    /// Roll a loot table with luck as its only extra context parameter.
    pub fn roll_with_luck(
        self,
        world: World<'_>,
        table_id: &str,
        luck: f32,
        seed: i64,
    ) -> Option<Vec<Vec<u8>>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, roll_with_luck))?;
        // SAFETY: the synchronous call borrows the world, identifier and output.
        roll_output(|sink| unsafe {
            ((*table).roll_with_luck)(world.raw(), abi::Str::from(table_id), luck, seed, sink)
        })
    }

    /// Register a transform for an exact namespaced table ID. Matching transforms run in
    /// committed registration order, after generation and before the result reaches its caller.
    pub fn register_result_transform<T: LootResultTransform>(
        self,
        reg: &mut Registry<'_>,
        table_id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_result_transform
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration handle, checked table and ID are live for the call.
        RegistrationError::from_code(unsafe {
            ((*table).register_result_transform)(
                reg.reg,
                abi::Str::from(table_id),
                transform_result::<T>,
            )
        })
    }

    pub fn require_context_pools(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_context_pools
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    /// Register one supplier per mod, in place of the legacy supplier.
    pub fn register_context_pools(
        self,
        reg: &mut Registry<'_>,
        callback: ContextLootPools,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_context_pools
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*CONTEXT_POOLS.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration handle and table extension are live.
        RegistrationError::from_code(unsafe {
            ((*table).register_context_pools)(reg.reg, supply_context_pools)
        })
    }

    pub fn require_pools(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_pools))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    pub fn require_entity_pools(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_entity_pools
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    /// Register the mod's sole additive pool supplier, for entity loot rolls only.
    pub fn register_entity_pools(
        self,
        reg: &mut Registry<'_>,
        callback: EntityLootPools,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContainerLootV1,
                register_entity_pools
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*ENTITY_POOLS.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration handle and table extension are live.
        RegistrationError::from_code(unsafe {
            ((*table).register_entity_pools)(reg.reg, supply_entity_pools)
        })
    }

    pub fn register_pools(
        self,
        reg: &mut Registry<'_>,
        callback: LootPools,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_pools))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*POOLS.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        RegistrationError::from_code(unsafe { ((*table).register_pools)(reg.reg, supply_pools) })
    }

    pub fn generate(
        self,
        world: World<'_>,
        player: &Player<'_>,
        table: &str,
        seed: i64,
        pos: Pos,
        size: usize,
    ) -> Option<Vec<Option<Vec<u8>>>> {
        collect_inventory(table, size, |sink| {
            // SAFETY: the world, player, name and sink are live through this call.
            unsafe {
                ((*self.0.ptr).generate)(
                    world.raw(),
                    player.raw,
                    abi::Str::from(table),
                    seed,
                    pos,
                    size,
                    sink,
                )
            }
        })
    }

    /// Roll an unopened container as a non-player would. The caller must still
    /// compare the unchanged pending-table snapshot before publishing these slots.
    pub fn generate_ambient(
        self,
        world: World<'_>,
        table: &str,
        seed: i64,
        pos: Pos,
        size: usize,
    ) -> Option<Vec<Option<Vec<u8>>>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, generate_ambient))?;
        collect_inventory(table, size, |sink| {
            // SAFETY: the expanded table, source world and sink all remain valid.
            unsafe {
                ((*api).generate_ambient)(world.raw(), abi::Str::from(table), seed, pos, size, sink)
            }
        })
    }
}

fn collect_inventory(
    table: &str,
    size: usize,
    generate: impl FnOnce(abi::Sink) -> bool,
) -> Option<Vec<Option<Vec<u8>>>> {
    if !(1..=54).contains(&size) || table.is_empty() || table.len() > 256 {
        return None;
    }
    let mut out = Output {
        slots: vec![None; size],
        valid: true,
    };
    let sink = abi::Sink {
        ctx: std::ptr::from_mut(&mut out).cast(),
        put: collect,
    };
    (generate(sink) && out.valid).then_some(out.slots)
}

#[cfg(test)]
#[test]
fn direct_roll_collector_stops_retaining_bytes_after_budget_failure() {
    let mut out = Rolls::default();
    let ctx = std::ptr::from_mut(&mut out).cast();
    let bytes = vec![0_u8; abi::MAX_STACK_BYTES];
    let chunks = abi::MAX_LOOT_RESULT_BYTES / bytes.len();
    for i in 0..chunks {
        // SAFETY: the collector borrows the live sink state and supplied bytes.
        unsafe { collect_roll(ctx, i as u64, abi::Str::new(&bytes)) };
    }
    let tail = abi::MAX_LOOT_RESULT_BYTES % bytes.len();
    if tail != 0 {
        // SAFETY: the collector borrows the live sink state and supplied bytes.
        unsafe { collect_roll(ctx, chunks as u64, abi::Str::new(&bytes[..tail])) };
    }
    let count = out.stacks.len();
    assert!(!out.invalid);
    assert_eq!(out.total_bytes, abi::MAX_LOOT_RESULT_BYTES);
    // SAFETY: both calls use the live sink and a valid borrowed byte slice.
    unsafe {
        collect_roll(ctx, count as u64, abi::Str::new(&bytes[..1]));
        collect_roll(ctx, count as u64, abi::Str::new(&bytes[..1]));
    }
    assert!(out.invalid);
    assert_eq!(out.stacks.len(), count);
    assert_eq!(out.total_bytes, abi::MAX_LOOT_RESULT_BYTES);
}
