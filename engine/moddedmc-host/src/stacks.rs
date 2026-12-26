//! `moddedmc:item_stacks` and `moddedmc:displays` v1: item entities, saved stacks and the item
//! displays mods draw for items that aren't entities.

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak, atomic::Ordering},
};

use moddedmc_api::abi::{self, EntityRef, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        decoration::display::{ItemDisplayEntity, TextDisplayEntity},
        item::ItemEntity,
    },
    plugin::api::events::entity::{entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent},
    world::World,
};
use pumpkin_data::{
    Block,
    data_component::DataComponent,
    data_component_impl::{CustomDataImpl, EnchantmentsImpl},
    entity::EntityType,
    item::Item,
    item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, deserializer::NbtReadHelperJava, tag::NbtTag};
use pumpkin_util::{
    math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3},
    text::{TextComponent, color::RGBColor},
};

use crate::content::{entity, shared, world};
use crate::{
    block_output::{OutputAbsence, ground_drop_plans},
    menu_checkpoint::{
        self,
        transfer::{
            Edit, ReplayError, Storage, Target, Transfer,
            block::{
                ContentEntitySettlement, MixedDestination, decode_participant, wait,
                with_fenced_destination,
            },
            entity as records,
        },
    },
    player_transactions::{PickupDelayPolicy, publication},
    saved_data::{self, TransferOutcome},
};

/// Vanilla `Display.TELEPORT_DURATION` is clamped to this.
const MAX_TELEPORT_DURATION: i32 = 59;
/// Vanilla `ItemDisplayContext.ON_SHELF`, the highest id.
const MAX_DISPLAY_CONTEXT: u8 = 9;
const ITEM_DISPLAY_ALTERNATIVE_KEY: &str = "moddedmc:item_display_alternative";

struct TrackedItemDisplay {
    entity: Weak<ItemDisplayEntity>,
    last_position: Vector3<f64>,
    last_display: Option<abi::ItemDisplay>,
    spin: crate::display_spin::SpinTracker,
}

static DISPLAYS: LazyLock<Mutex<HashMap<i32, TrackedItemDisplay>>> = LazyLock::new(Mutex::default);

fn insert_display(
    id: i32,
    display: &Arc<ItemDisplayEntity>,
    position: Vector3<f64>,
    shown: Option<abi::ItemDisplay>,
) {
    let mut displays = crate::lock(&DISPLAYS);
    if displays.len() >= 64 && displays.len() == displays.capacity() {
        displays.retain(|_, entry| {
            entry
                .entity
                .upgrade()
                .is_some_and(|e| !e.display.entity.removed.load(Ordering::Relaxed))
        });
    }
    displays.insert(
        id,
        TrackedItemDisplay {
            entity: Arc::downgrade(display),
            last_position: position,
            last_display: shown,
            spin: crate::display_spin::SpinTracker::default(),
        },
    );
}

pub fn read_stack(stack: Str) -> Option<ItemStack> {
    if stack.len == 0 || stack.len > abi::MAX_STACK_BYTES || stack.ptr.is_null() {
        return None;
    }
    // SAFETY: the caller borrows the bytes for this call.
    let bytes = unsafe { stack.bytes() };
    let mut reader = Cursor::new(bytes);
    let nbt = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)).ok()?;
    if reader.position() != bytes.len() as u64 {
        return None;
    }
    ItemStack::read_item_stack(&nbt.root_tag)
}

/// Decode a complete saved stack without silently normalizing away fields.
pub fn read_exact_stack(raw: Str) -> Option<ItemStack> {
    if raw.len == 0 || raw.len > abi::MAX_STACK_BYTES || raw.ptr.is_null() {
        return None;
    }
    // SAFETY: the caller borrows a nonempty bounded stack image for this call.
    let nbt = crate::content::read_nbt(unsafe { raw.bytes() })?;
    let stack = ItemStack::read_item_stack(&nbt)?;
    (stack.to_nbt().as_ref() == Some(&nbt)).then_some(stack)
}

fn finite(abi::Vec3([x, y, z]): abi::Vec3) -> Option<Vector3<f64>> {
    (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Vector3::new(x, y, z))
}

fn item_entity<'a>(raw: EntityRef) -> Option<&'a ItemEntity> {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }.and_then(EntityBase::get_item_entity)
}

unsafe extern "C" fn query_ground(
    raw: WorldRef,
    min: abi::Vec3,
    max: abi::Vec3,
    orbs: bool,
    out: *mut i32,
    capacity: usize,
) -> usize {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(min), Some(max)) = (unsafe { world(raw) }, finite(min), finite(max))
    else {
        return 0;
    };
    if min.x > max.x || min.y > max.y || min.z > max.z {
        return 0;
    }
    let mut count = 0;
    for found in world.get_entities_at_box(&BoundingBox::new(min, max)) {
        let base = found.get_entity();
        if base.is_removed()
            || if orbs {
                !found
                    .cast_any()
                    .is::<pumpkin_core::entity::experience_orb::ExperienceOrbEntity>()
            } else {
                found.get_item_entity().is_none()
            }
        {
            continue;
        }
        if count < capacity && !out.is_null() {
            // SAFETY: count is below the capacity of the caller's array.
            unsafe { out.add(count).write(base.entity_id) };
        }
        count += 1;
    }
    count
}

unsafe extern "C" fn pickup_delay(raw: EntityRef, out: *mut i32) -> bool {
    let Some(item) = item_entity(raw).filter(|item| !item.get_entity().is_removed()) else {
        return false;
    };
    // SAFETY: the caller supplies writable storage for this call.
    let Some(out) = (unsafe { out.as_mut() }) else {
        return false;
    };
    *out = item.pickup_delay_ticks();
    true
}

unsafe extern "C" fn take_items(
    raw: EntityRef,
    expected: Str,
    count: u32,
    allow_finite_delay: bool,
) -> bool {
    let Some(item) = item_entity(raw) else {
        return false;
    };
    if count == 0
        || expected.len == 0
        || expected.ptr.is_null()
        || expected.len > abi::MAX_STACK_BYTES
    {
        return false;
    }
    // SAFETY: the bytes are borrowed for this call.
    let expected = unsafe { expected.bytes() };
    let mut taken = false;
    item.insert_into(|mut stack| {
        let delay = item.pickup_delay_ticks();
        if delay != i32::from(i16::MAX)
            && (delay == 0 || allow_finite_delay)
            && count <= u32::from(stack.item_count)
            && stack
                .to_nbt()
                .is_some_and(|nbt| Nbt::from(nbt).write_canonical() == expected)
        {
            stack.set_count(stack.item_count - count as u8);
            taken = true;
        }
        stack
    });
    taken
}

static ITEM_VOID: crate::native::HookList<abi::GroundVoidFn> = crate::native::HookList::new();

unsafe extern "C" fn on_item_void(reg: abi::Reg, callback: abi::GroundVoidFn) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_void.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_void = Some(callback);
    abi::code::OK
}

pub fn register_item_void(callback: Option<abi::GroundVoidFn>) {
    if let Some(callback) = callback {
        ITEM_VOID.push(callback);
        let _ = pumpkin_core::entity::item::install_item_void_hook(item_void);
    }
}

fn item_void(world: &Arc<World>, item: &ItemEntity) -> bool {
    let Some(callbacks) = ITEM_VOID.snapshot() else {
        return false;
    };
    let entity: &dyn EntityBase = item;
    callbacks.iter().copied().any(|callback| {
        // SAFETY: the world and entity are borrowed for this synchronous callback.
        unsafe { callback(Arc::as_ptr(world).cast(), (&raw const entity).cast()) }
    })
}

pub struct ItemTick {
    hook: pumpkin_core::entity::item::ItemTickHook,
    key: String,
    callback: abi::GroundItemTickFn,
}

impl ItemTick {
    pub const fn new(
        item_id: u16,
        key: String,
        max_y_exclusive: f64,
        callback: abi::GroundItemTickFn,
    ) -> Self {
        Self {
            hook: pumpkin_core::entity::item::ItemTickHook {
                item_id,
                max_y_exclusive,
                run: dispatch_item_tick,
            },
            key,
            callback,
        }
    }
}

pub fn item_tick_hook(item_id: u16) -> Option<&'static pumpkin_core::entity::item::ItemTickHook> {
    Some(&crate::content::item_tick(item_id)?.hook)
}

fn dispatch_item_tick(item_id: u16, item: &ItemEntity) {
    let Some(tick) = crate::content::item_tick(item_id) else {
        return;
    };
    let entity: &dyn EntityBase = item;
    let world = item.get_entity().world.load();
    let pos = item.get_entity().pos.load();
    let thrower = item.get_thrower().map(|uuid| *uuid.as_bytes());
    // SAFETY: all callback inputs are borrowed for this call.
    unsafe {
        (tick.callback)(
            Arc::as_ptr(&world).cast(),
            (&raw const entity).cast(),
            Str::new(tick.key.as_bytes()),
            abi::Vec3([pos.x, pos.y, pos.z]),
            thrower
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
        );
    }
}

#[derive(Clone)]
pub struct ItemTickBelow {
    item: String,
    max_y: i32,
    callback: abi::GroundVoidFn,
}

static ITEM_TICK_BELOW: crate::native::HookList<ItemTickBelow> = crate::native::HookList::new();

unsafe extern "C" fn on_tick_below(
    reg: abi::Reg,
    item: Str,
    max_y: i32,
    callback: abi::GroundVoidFn,
) -> i32 {
    // SAFETY: registration and ID are borrowed during the mod's register call.
    let (staging, item) = unsafe { (crate::native::staging(reg), item.str()) };
    if staging.item_tick_below.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    if !crate::valid_id(item) || !crate::content::known_item(staging, item) || max_y == i32::MIN {
        return abi::code::INVALID_DEFINITION;
    }
    staging.item_tick_below = Some(ItemTickBelow {
        item: item.strip_prefix("minecraft:").unwrap_or(item).to_owned(),
        max_y,
        callback,
    });
    abi::code::OK
}

pub fn register_item_tick_below(handler: Option<ItemTickBelow>) {
    if let Some(handler) = handler {
        let max_y = handler.max_y;
        ITEM_TICK_BELOW.push(handler);
        pumpkin_core::entity::item::enable_item_below_hook(max_y, item_tick_below);
    }
}

fn item_tick_below(world: &Arc<World>, item: &ItemEntity) -> bool {
    let Some(handlers) = ITEM_TICK_BELOW.snapshot() else {
        return false;
    };
    let y = item.get_entity().pos.load().y;
    let key = item
        .get_item_stack()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .item
        .registry_key;
    let entity: &dyn EntityBase = item;
    handlers
        .iter()
        .filter(|handler| y < f64::from(handler.max_y) && key == handler.item)
        .any(|handler| {
            // SAFETY: the world and entity are borrowed for this synchronous callback.
            unsafe { (handler.callback)(Arc::as_ptr(world).cast(), (&raw const entity).cast()) }
        })
}

pub static GROUND_ENTITIES: abi::GroundEntitiesV1 = abi::GroundEntitiesV1 {
    size: size_of::<abi::GroundEntitiesV1>(),
    query: query_ground,
    pickup_delay,
    take_items,
    on_void: on_item_void,
    on_tick_below,
    on_item_tick: crate::content::on_item_tick,
};

pub unsafe extern "C" fn entity_stack(raw: EntityRef, out: Sink) -> bool {
    let Some(item) = item_entity(raw) else {
        return false;
    };
    let Some(saved) = item
        .get_item_stack()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .to_nbt()
    else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes are live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn set_entity_stack(raw: EntityRef, stack: Str) -> bool {
    let Some(item) = item_entity(raw) else {
        return false;
    };
    if stack.len == 0 {
        // Vanilla `discard()`.
        item.get_entity().remove();
        return true;
    }
    let Some(stack) = read_stack(stack) else {
        return false;
    };
    *item
        .get_item_stack()
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = stack;
    // Vanilla `setItem` resyncs DATA_ITEM.
    item.init_data_tracker();
    true
}

pub unsafe extern "C" fn spawn(
    raw: WorldRef,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: Str,
) -> i32 {
    // SAFETY: this forwards the same borrowed arguments and opts into no presentation flags.
    unsafe { spawn_with_flags(raw, position, motion, stack, 0) }
}

pub static DELAYED_ITEM_DROP: abi::DelayedItemDropV1 = abi::DelayedItemDropV1 {
    size: size_of::<abi::DelayedItemDropV1>(),
    spawn: spawn_with_pickup_delay,
};

unsafe extern "C" fn spawn_with_pickup_delay(
    raw: WorldRef,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: Str,
    ticks: u8,
) -> i32 {
    // SAFETY: the caller borrows the world and saved stack for this call.
    unsafe { publish_item(raw, position, motion, stack, 0, ticks) }
}

unsafe extern "C" fn spawn_with_flags(
    raw: WorldRef,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: Str,
    flags: u8,
) -> i32 {
    // SAFETY: keep the existing default and forward the caller's borrowed values.
    unsafe {
        publish_item(
            raw,
            position,
            motion,
            stack,
            flags,
            ItemEntity::DEFAULT_PICKUP_DELAY,
        )
    }
}

unsafe fn publish_item(
    raw: WorldRef,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: Str,
    flags: u8,
    pickup_delay: u8,
) -> i32 {
    use abi::item_entity_flags as f;
    if flags & !f::ALL != 0 {
        return 0;
    }
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(position), Some(motion), Some(stack)) = (
        unsafe { world(raw) }.and_then(shared),
        finite(position),
        finite(motion),
        read_stack(stack),
    ) else {
        return 0;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::ITEM);
    let id = entity.entity_id;
    // Keep World::drop_stack's plugin contract.
    let mut event = ItemSpawnEvent::new(id, position, stack.item.registry_key.to_string());
    if let Some(server) = world.server.upgrade() {
        event = server.plugin_manager.fire_blocking(&server, event);
    }
    if event.cancelled {
        return 0;
    }
    let item = ItemEntity::new_with_velocity(entity, stack, motion, pickup_delay);
    item.set_drop_presentation(flags & f::GLOWING != 0, flags & f::EXTENDED_LIFETIME != 0);
    if world.spawn_entity(Arc::new(item)) {
        id
    } else {
        0
    }
}

unsafe extern "C" fn spawn_archive(
    raw: WorldRef,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if stack.len == 0 || stack.ptr.is_null() || stack.len > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the world and archive descriptor for this call.
    let (Some(world), Some(archive)) = (unsafe { world(raw) }, unsafe { archive.as_ref() }) else {
        return false;
    };
    let (Some(stack), Some(archive)) = (
        read_stack(stack),
        crate::block_output::archive_edit(archive),
    ) else {
        return false;
    };
    item_publication(world, position, motion, stack).is_some_and(|plan| {
        crate::block_output::commit_archive_drop(world, archive, &plan).is_some()
    })
}

/// Build an exact ordinary native drop without publishing or touching a source.
pub fn item_publication(
    world: &pumpkin_core::world::World,
    position: abi::Vec3,
    motion: abi::Vec3,
    stack: pumpkin_data::item_stack::ItemStack,
) -> Option<crate::menu_checkpoint::DropPlan> {
    item_publication_with_motion(world, position, Some(motion), stack)
}

/// Standard native item motion and pickup delay, recorded before publication.
pub fn ordinary_item_publication(
    world: &pumpkin_core::world::World,
    position: abi::Vec3,
    stack: pumpkin_data::item_stack::ItemStack,
) -> Option<crate::menu_checkpoint::DropPlan> {
    item_publication_with_motion(world, position, None, stack)
}

fn item_publication_with_motion(
    world: &pumpkin_core::world::World,
    position: abi::Vec3,
    motion: Option<abi::Vec3>,
    stack: pumpkin_data::item_stack::ItemStack,
) -> Option<crate::menu_checkpoint::DropPlan> {
    let position = finite(position)?;
    let shared = shared(world)?;
    let server = world.server.upgrade()?;
    let dimension = crate::menu_checkpoint::dimension_key(world)?;
    // A plugin's cancellable spawn event cannot be replayed after the debit.
    if stack.is_empty()
        || stack.item_count > stack.get_max_stack_size()
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        || server.plugin_manager.has_handlers::<ItemSpawnEvent>()
    {
        return None;
    }
    let entity = Entity::from_uuid(uuid::Uuid::new_v4(), shared, position, &EntityType::ITEM);
    let item = if let Some(motion) = motion {
        ItemEntity::new_with_velocity(
            entity,
            stack,
            finite(motion)?,
            ItemEntity::DEFAULT_PICKUP_DELAY,
        )
    } else {
        ItemEntity::new(entity, stack)
    };
    let mut record = NbtCompound::new();
    item.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    Some(crate::menu_checkpoint::DropPlan { dimension, record })
}

pub static ARCHIVE_SPAWN: abi::GroundArchiveSpawnV1 = abi::GroundArchiveSpawnV1 {
    size: size_of::<abi::GroundArchiveSpawnV1>(),
    spawn: spawn_archive,
};

pub unsafe extern "C" fn info(stack: Str, out: *mut abi::StackInfo) -> bool {
    let (Some(stack), false) = (read_stack(stack), out.is_null()) else {
        return false;
    };
    let info = abi::StackInfo {
        count: u32::from(stack.item_count),
        max_count: u32::from(stack.get_max_stack_size()),
        block: Block::from_item_id(stack.item.id).is_some_and(|block| block != &Block::AIR),
    };
    // SAFETY: out is a live, aligned StackInfo owned by the caller.
    unsafe { out.write(info) };
    true
}

/// `ItemStack.get(component)`: the stack's patch first, then the item's defaults.
pub unsafe extern "C" fn component(stack: Str, component: Str, out: Sink) -> bool {
    // SAFETY: the component id is borrowed for this call.
    let id = unsafe { component.str() };
    let (Some(stack), Some(kind)) = (read_stack(stack), DataComponent::try_from_name(id)) else {
        return false;
    };
    let Some(value) = stack.get_data_component_by_id(kind) else {
        return false;
    };
    let mut root = NbtCompound::new();
    let tag = value.write_data();
    if !matches!(tag, NbtTag::End) {
        root.put("value", tag);
    }
    let bytes = Nbt::from(root).write_canonical();
    // SAFETY: bytes are valid until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn fuel(stack: Str, remainder: Sink) -> u32 {
    let Some(stack) = read_stack(stack) else {
        return 0;
    };
    let Some(ticks) = stack.cooking_fuel_ticks(false) else {
        return 0;
    };
    if let Some(saved) = stack.crafting_remainder().and_then(|stack| stack.to_nbt()) {
        let data = Nbt::from(saved).write_canonical();
        // SAFETY: the crafting remainder is borrowed until the synchronous sink returns.
        unsafe { (remainder.put)(remainder.ctx, 0, Str::new(&data)) };
    }
    u32::from(ticks)
}

unsafe extern "C" fn crafting_remainder(stack: Str, out: Sink) -> bool {
    let Some(saved) = read_stack(stack)
        .and_then(|stack| stack.crafting_remainder())
        .and_then(|stack| stack.to_nbt())
    else {
        return false;
    };
    let data = Nbt::from(saved).write_canonical();
    // SAFETY: saved NBT is borrowed until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&data)) };
    true
}

unsafe extern "C" fn has_maxed_enchantment(stack: Str) -> bool {
    read_stack(stack).is_some_and(|stack| {
        stack
            .get_data_component::<EnchantmentsImpl>()
            .is_some_and(|data| {
                data.enchantment
                    .iter()
                    .any(|(enchantment, level)| *level >= enchantment.max_level)
            })
    })
}

unsafe extern "C" fn damage(stack: Str, amount: i32, out: Sink) -> bool {
    if !(0..=1024).contains(&amount) {
        return false;
    }
    let Some(mut stack) = read_stack(stack) else {
        return false;
    };
    let _ = stack.damage_item(amount);
    if stack.is_empty() {
        return true;
    }
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    // SAFETY: output bytes are borrowed for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn portable_block_entity(stack: Str, saved: Str, out: Sink) -> bool {
    if saved.len > abi::MAX_STACK_BYTES {
        return false;
    }
    let Some(mut stack) = read_stack(stack) else {
        return false;
    };
    // SAFETY: the caller borrows the NBT bytes for this call.
    let Some(saved) = crate::content::read_nbt(unsafe { saved.bytes() }) else {
        return false;
    };
    if !pumpkin_core::block::entities::portable::attach(&mut stack, saved) {
        return false;
    }
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: output bytes are borrowed for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn thrower(raw: EntityRef, out: *mut [u8; 16]) -> bool {
    let Some(uuid) = item_entity(raw).and_then(ItemEntity::get_thrower) else {
        return false;
    };
    // SAFETY: caller supplies writable UUID storage for this call.
    let Some(out) = (unsafe { out.as_mut() }) else {
        return false;
    };
    *out = *uuid.as_bytes();
    true
}

pub unsafe extern "C" fn take_one(raw: EntityRef, expected: Str, out: Sink) -> bool {
    let Some(item) = item_entity(raw) else {
        return false;
    };
    if expected.len > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the expected bytes for this call.
    let expected = unsafe { expected.bytes() };
    let mut taken = None;
    item.insert_into(|mut stack| {
        if stack
            .to_nbt()
            .is_some_and(|nbt| Nbt::from(nbt).write_canonical() == expected)
        {
            let mut single = stack.clone();
            single.set_count(1);
            if let Some(nbt) = single.to_nbt() {
                taken = Some(Nbt::from(nbt).write_canonical());
                stack.set_count(stack.item_count - 1);
            }
        }
        stack
    });
    let Some(bytes) = taken else {
        return false;
    };
    // SAFETY: the output bytes are borrowed for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn stack_image(stack: &ItemStack) -> Option<Vec<u8>> {
    Some(Nbt::from(stack.to_nbt()?).write_canonical().to_vec())
}

/// Derive both sides from the exact source record and destination preimage.
pub fn ground_take_transfer(
    dimension: &str,
    id: uuid::Uuid,
    record: &NbtCompound,
    owner: String,
    expected: &[u8],
    destination: &[u8],
) -> Option<(Transfer, ItemStack)> {
    let before = ItemStack::read_item_stack(record.get_compound("Item")?)?;
    if before.is_empty() || stack_image(&before)?.as_slice() != expected {
        return None;
    }
    let mut remaining = before.clone();
    remaining.decrement(1);
    let after_record =
        crate::player_transactions::debit_record(record, id, &before, &remaining, true).ok()?;
    let single = before.copy_with_count(1);
    let credit = if destination.is_empty() {
        single
    } else {
        let mut stack = read_stack(Str::new(destination))?;
        if stack.is_empty()
            || stack.item_count >= stack.get_max_stack_size()
            || !stack.are_items_and_components_equal(&single)
            || stack_image(&stack)?.as_slice() != destination
        {
            return None;
        }
        stack.set_count(stack.item_count + 1);
        stack
    };
    let after = stack_image(&credit)?;
    if after.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    let entity_after = match after_record.as_ref() {
        Some(record) => Some(records::encode(dimension, id, record)?),
        None => None,
    };
    Some((
        Transfer {
            id: uuid::Uuid::new_v4(),
            edits: vec![
                Edit {
                    target: Target::Entity(id),
                    before: Some(records::encode(dimension, id, record)?),
                    after: entity_after,
                },
                Edit {
                    target: Target::Archive(owner),
                    before: Some(destination.to_vec()),
                    after: Some(after),
                },
            ],
        },
        remaining,
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn ground_archive_transfer(
    dimension: &str,
    id: uuid::Uuid,
    record: &NbtCompound,
    owner: String,
    expected: &[u8],
    count: u32,
    archive: (&[u8], &[u8]),
    custody: Option<Edit>,
) -> Option<(Transfer, ItemStack)> {
    ground_archive_transfer_with_policy(
        dimension,
        id,
        record,
        owner,
        expected,
        count,
        archive,
        custody,
        PickupDelayPolicy::Finite,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn ground_archive_transfer_with_policy(
    dimension: &str,
    id: uuid::Uuid,
    record: &NbtCompound,
    owner: String,
    expected: &[u8],
    count: u32,
    archive: (&[u8], &[u8]),
    custody: Option<Edit>,
    policy: PickupDelayPolicy,
) -> Option<(Transfer, ItemStack)> {
    let (debit, remaining) =
        ground_item_debit_record(dimension, id, record, expected, count, policy)?;
    let mut edits = vec![
        debit,
        Edit {
            target: Target::Archive(owner),
            before: Some(archive.0.to_vec()),
            after: Some(archive.1.to_vec()),
        },
    ];
    edits.extend(custody);
    Some((
        Transfer {
            id: uuid::Uuid::new_v4(),
            edits,
        },
        remaining,
    ))
}

fn ground_item_debit_record(
    dimension: &str,
    id: uuid::Uuid,
    record: &NbtCompound,
    expected: &[u8],
    count: u32,
    policy: PickupDelayPolicy,
) -> Option<(Edit, ItemStack)> {
    let before = ItemStack::read_item_stack(record.get_compound("Item")?)?;
    let count = u8::try_from(count).ok()?;
    if count == 0 || count > before.item_count || stack_image(&before)?.as_slice() != expected {
        return None;
    }
    let mut remaining = before.clone();
    remaining.decrement(count);
    let after_record = crate::player_transactions::debit_record_with_policy(
        record, id, &before, &remaining, policy,
    )
    .ok()?;
    let entity_after = match after_record.as_ref() {
        Some(record) => Some(records::encode(dimension, id, record)?),
        None => None,
    };
    Some((
        Edit {
            target: Target::Entity(id),
            before: Some(records::encode(dimension, id, record)?),
            after: entity_after,
        },
        remaining,
    ))
}

pub fn commit_ground_take(
    path: &std::path::Path,
    transfer: &Transfer,
    storage: &mut impl Storage,
) -> TransferOutcome {
    if transfer
        .edits
        .iter()
        .any(|edit| matches!(edit.target, Target::Archive(_)))
    {
        saved_data::commit_persisted_archive_transfer(path, transfer, storage)
    } else {
        saved_data::commit_transfer(path, transfer, storage)
    }
}

struct PlacedGround<'a> {
    world: &'a World,
    cells: Vec<ContentEntitySettlement>,
}

struct GroundOutputStorage<'a, 'g, 'o, 'c> {
    source: records::LiveEntityStorage<'a, 'g>,
    outputs: OutputAbsence<'o>,
    cells: Option<&'c mut dyn Storage>,
}

impl Storage for GroundOutputStorage<'_, '_, '_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if matches!(target, Target::Entity(id) if self.outputs.ids.contains(id)) {
            return self.outputs.read(target);
        }
        if matches!(target, Target::Cell { .. }) {
            return self
                .cells
                .as_mut()
                .ok_or(ReplayError::Unavailable)?
                .read(target);
        }
        self.source.read(target)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if matches!(edit.target, Target::Cell { .. }) {
            return self
                .cells
                .as_mut()
                .ok_or(ReplayError::Unavailable)?
                .apply(edit);
        }
        self.source.apply(edit)
    }
}

fn commit_live_ground(
    mut transfer: Transfer,
    storage: records::LiveEntityStorage<'_, '_>,
    placed: Option<PlacedGround<'_>>,
    witness: Option<&saved_data::ArchiveWitness<'_>>,
) -> Option<()> {
    let world = storage.world;
    let path = saved_data::world_save_path(world);
    let ids: Vec<_> = transfer
        .edits
        .iter()
        .filter_map(|edit| match edit.target {
            Target::Publication(id) => Some(id),
            _ => None,
        })
        .collect();
    let server = storage.server;
    let gate = storage.gate;
    let commit = |edits: Vec<Edit>, cells: Option<&mut dyn Storage>| {
        transfer.edits.extend(edits);
        let mut participants = GroundOutputStorage {
            source: storage,
            outputs: OutputAbsence {
                server,
                world,
                ids: &ids,
            },
            cells,
        };
        let outcome = match witness {
            Some(witness) => saved_data::commit_archive_witness_transfer(
                &path,
                &transfer,
                &mut participants,
                witness,
            ),
            None => commit_ground_take(&path, &transfer, &mut participants),
        };
        match outcome {
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("ground collection requires recovery")
            }
            TransferOutcome::Applied => true,
        }
    };
    let Some(placed) = placed else {
        return commit(Vec::new(), None).then_some(());
    };
    let (applied, changes) = with_fenced_destination(
        world,
        gate,
        &[],
        MixedDestination::GuardedEntities(&placed.cells),
        |_, _, _, _, edits, cells| commit(edits, Some(cells)),
    )?;
    debug_assert!(changes.is_empty());
    applied.then_some(())
}

fn journal_take(
    raw: EntityRef,
    key: u64,
    expected: &[u8],
    custody: Option<&World>,
    placed: Option<PlacedGround<'_>>,
    plan: impl FnOnce(&str, uuid::Uuid, &NbtCompound, String) -> Option<(Transfer, ItemStack)>,
) -> Option<()> {
    let owner = saved_data::output_archive_key(key)?;
    journal_item(
        raw,
        expected,
        custody,
        placed,
        None,
        |dimension, id, record| plan(dimension, id, record, owner),
    )
}

fn journal_item(
    raw: EntityRef,
    expected: &[u8],
    custody: Option<&World>,
    placed: Option<PlacedGround<'_>>,
    witness: Option<&saved_data::ArchiveWitness<'_>>,
    plan: impl FnOnce(&str, uuid::Uuid, &NbtCompound) -> Option<(Transfer, ItemStack)>,
) -> Option<()> {
    let item = item_entity(raw)?;
    let base = item.get_entity();
    let world = base.world.load_full();
    if custody.is_some_and(|expected| !std::ptr::eq(expected, world.as_ref()))
        || placed
            .as_ref()
            .is_some_and(|placed| !std::ptr::eq(placed.world, world.as_ref()))
    {
        return None;
    }
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    let gate = world.try_entity_checkpoint()?;
    let mutation = base.try_checkpoint_mutation()?;
    let id = base.entity_uuid;
    let pos = base.chunk_pos.load();
    if base.is_removed()
        || base.get_vehicle().is_some()
        || !std::ptr::eq(world.as_ref(), base.world.load().as_ref())
    {
        return None;
    }
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    wait(&server, world.flush_entity_checkpoint(&gate, pos)).ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let (transfer, remaining) = plan(&dimension, id, &record)?;
    let mut live = item.get_item_stack().try_lock().ok()?;
    if stack_image(&live)?.as_slice() != expected {
        return None;
    }
    if transfer.edits.is_empty() {
        return Some(());
    }
    let storage = records::LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    commit_live_ground(transfer, storage, placed, witness)?;
    let empty = remaining.is_empty();
    *live = remaining;
    drop(live);
    drop(mutation);
    if empty {
        base.remove();
    } else {
        item.init_data_tracker();
    }
    drop(gate);
    Some(())
}

pub static GROUND_ITEM_OUTPUTS: abi::GroundItemOutputsV1 = abi::GroundItemOutputsV1 {
    size: size_of::<abi::GroundItemOutputsV1>(),
    replace: replace_ground_with_outputs,
};

unsafe extern "C" fn replace_ground_with_outputs(
    raw: EntityRef,
    expected: Str,
    replacement: Str,
    drops: *const abi::GroundItemDrop,
    count: usize,
) -> bool {
    if expected.len == 0
        || expected.len > abi::MAX_STACK_BYTES
        || expected.ptr.is_null()
        || replacement.len > abi::MAX_STACK_BYTES
        || (replacement.len != 0 && replacement.ptr.is_null())
        || count > abi::MAX_BLOCK_BREAK_DROPS
        || (count != 0 && drops.is_null())
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let Some(item) = item_entity(raw) else {
        return false;
    };
    let world = item.get_entity().world.load_full();
    let remaining = if replacement.len == 0 {
        ItemStack::EMPTY.clone()
    } else {
        let Some(stack) = read_stack(replacement)
            .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
        else {
            return false;
        };
        stack
    };
    // SAFETY: the expected bytes and output descriptors are borrowed until return.
    let expected = unsafe { expected.bytes() };
    let drops = if count == 0 {
        &[]
    } else {
        // SAFETY: a nonzero bounded count names initialized descriptors.
        unsafe { std::slice::from_raw_parts(drops, count) }
    };
    if drops.iter().any(|drop| finite(drop.motion).is_none()) {
        return false;
    }
    journal_item(
        raw,
        expected,
        Some(&world),
        None,
        None,
        |dimension, id, record| {
            let transfer =
                ground_output_transfer(&world, dimension, id, record, expected, &remaining, drops)?;
            Some((transfer, remaining))
        },
    )
    .is_some()
}

fn ground_output_transfer(
    world: &World,
    dimension: &str,
    id: uuid::Uuid,
    record: &NbtCompound,
    expected: &[u8],
    remaining: &ItemStack,
    drops: &[abi::GroundItemDrop],
) -> Option<Transfer> {
    let old_stack = record.get_compound("Item")?;
    if stack_image(&ItemStack::read_item_stack(old_stack)?)?.as_slice() != expected {
        return None;
    }
    let before = records::encode(dimension, id, record)?;
    let mut edits = Vec::with_capacity(drops.len() + 1);
    let new_stack = remaining.to_nbt();
    if new_stack.as_ref() != Some(old_stack) {
        let after = if let Some(stack) = new_stack {
            let mut record = record.clone();
            record.put_compound("Item", stack);
            Some(records::encode(dimension, id, &record)?)
        } else {
            None
        };
        edits.push(Edit {
            target: Target::Entity(id),
            before: Some(before),
            after,
        });
    }
    let [NbtTag::Double(x), NbtTag::Double(y), NbtTag::Double(z)] = record.get_list("Pos")? else {
        return None;
    };
    let origin = Vector3::new(*x, *y, *z);
    let stacks: Vec<_> = drops.iter().map(|drop| drop.stack).collect();
    for (mut plan, drop) in ground_drop_plans(world, origin, &stacks)?
        .into_iter()
        .zip(drops)
    {
        plan.record.put(
            "Motion",
            NbtTag::List(drop.motion.0.into_iter().map(NbtTag::Double).collect()),
        );
        edits.push(publication(&plan)?);
    }
    Some(Transfer {
        id: uuid::Uuid::new_v4(),
        edits,
    })
}

unsafe extern "C" fn take_one_journaled(
    raw: EntityRef,
    key: u64,
    expected: Str,
    destination: Str,
) -> bool {
    if expected.len == 0
        || expected.ptr.is_null()
        || expected.len > abi::MAX_STACK_BYTES
        || destination.len > abi::MAX_STACK_BYTES
        || (destination.len != 0 && destination.ptr.is_null())
    {
        return false;
    }
    // SAFETY: both bounded inputs are borrowed for the synchronous call.
    let expected = unsafe { expected.bytes() };
    let destination = if destination.len == 0 {
        &[]
    } else {
        // SAFETY: nonempty input was checked for a null pointer above.
        unsafe { destination.bytes() }
    };
    journal_take(
        raw,
        key,
        expected,
        None,
        None,
        |dimension, id, record, owner| {
            ground_take_transfer(dimension, id, record, owner, expected, destination)
        },
    )
    .is_some()
}

unsafe extern "C" fn compare_ground_archive(
    raw: EntityRef,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    if count == 0
        || stack.len == 0
        || stack.len > abi::MAX_STACK_BYTES
        || stack.ptr.is_null()
        || expected.len == 0
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || expected.ptr.is_null()
        || replacement.len == 0
        || replacement.len > abi::MAX_SAVED_DATA_BYTES
        || replacement.ptr.is_null()
    {
        return false;
    }
    // SAFETY: nonempty bounded inputs were checked for null and are borrowed for this call.
    let (stack, expected, replacement) =
        unsafe { (stack.bytes(), expected.bytes(), replacement.bytes()) };
    journal_take(
        raw,
        key,
        stack,
        None,
        None,
        |dimension, id, record, owner| {
            ground_archive_transfer(
                dimension,
                id,
                record,
                owner,
                stack,
                count,
                (expected, replacement),
                None,
            )
        },
    )
    .is_some()
}

/// Preserve the original denomination. A large fractional remainder needs
/// a second durable orb record rather than an overflowing signed short.
fn experience_remainder(
    snapshot: abi::ExperienceOrbSnapshot,
    amount: u64,
) -> Option<(u32, u32, u32)> {
    let value = u64::from(snapshot.value);
    if value == 0
        || snapshot.count == 0
        || value > i16::MAX as u64
        || snapshot.count > i32::MAX as u32
        || snapshot.total != value * u64::from(snapshot.count)
        || amount == 0
        || amount > snapshot.total
    {
        return None;
    }
    let left = snapshot.total - amount;
    if left.is_multiple_of(value) {
        Some((snapshot.value, (left / value) as u32, 0))
    } else if i16::try_from(left).is_ok() {
        Some((left as u32, 1, 0))
    } else {
        Some((snapshot.value, (left / value) as u32, (left % value) as u32))
    }
}

fn journal_experience(
    raw: EntityRef,
    key: u64,
    snapshot: abi::ExperienceOrbSnapshot,
    amount: u64,
    archive: (&[u8], &[u8]),
    custody: Option<(&World, Edit)>,
    placed: Option<PlacedGround<'_>>,
) -> Option<()> {
    use pumpkin_core::entity::experience_orb::ExperienceOrbEntity;
    let remainder = experience_remainder(snapshot, amount)?;
    let owner = saved_data::output_archive_key(key)?;
    // SAFETY: the entity is borrowed for this call.
    let orb = unsafe { entity(raw) }?
        .cast_any()
        .downcast_ref::<ExperienceOrbEntity>()?;
    let base = orb.get_entity();
    let world = base.world.load_full();
    if custody
        .as_ref()
        .is_some_and(|(expected, _)| !std::ptr::eq(*expected, world.as_ref()))
        || placed
            .as_ref()
            .is_some_and(|placed| !std::ptr::eq(placed.world, world.as_ref()))
    {
        return None;
    }
    let server = world.server.upgrade()?;
    if remainder.2 != 0 && server.plugin_manager.has_handlers::<EntitySpawnEvent>() {
        return None;
    }
    let root = &world.level.level_folder.root_folder;
    let gate = world.try_entity_checkpoint()?;
    let mutation = base.try_checkpoint_mutation()?;
    let id = base.entity_uuid;
    let pos = base.chunk_pos.load();
    if base.is_removed()
        || base.get_vehicle().is_some()
        || !std::ptr::eq(world.as_ref(), base.world.load().as_ref())
        || orb.experience_snapshot()? != (snapshot.value, snapshot.count)
    {
        return None;
    }
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    wait(&server, world.flush_entity_checkpoint(&gate, pos)).ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    if record.get_string("id")? != "minecraft:experience_orb"
        || u32::try_from(record.get_short("Value")?).ok()? != snapshot.value
        || u32::try_from(record.get_int("Count")?).ok()? != snapshot.count
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let (mut transfer, after) = experience_transfer(
        &dimension,
        &record,
        owner,
        (remainder.0, remainder.1),
        archive,
        custody.map(|(_, edit)| edit),
    )?;
    if remainder.2 != 0 {
        transfer.edits.push(experience_fraction_publication(
            &dimension,
            &record,
            remainder.2,
        )?);
    }
    let storage = records::LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    commit_live_ground(transfer, storage, placed, None)?;
    if remainder.1 == 0 {
        drop(mutation);
        base.remove();
    } else {
        // The checkpoint gate excludes other orb debits. Apply the exact saved
        // remainder to the live orb before releasing either fence.
        orb.read_custom_nbt(&after);
        drop(mutation);
    }
    drop(gate);
    Some(())
}

fn experience_fraction_publication(
    dimension: &str,
    record: &NbtCompound,
    value: u32,
) -> Option<Edit> {
    let value = i16::try_from(value).ok().filter(|&value| value > 0)?;
    let mut record = record.clone();
    let id = uuid::Uuid::new_v4();
    record.put_uuid("UUID", id);
    record.put_short("Value", value);
    record.put_int("Count", 1);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    let plan = menu_checkpoint::DropPlan {
        dimension: dimension.to_owned(),
        record,
    };
    let edit = publication(&plan)?;
    menu_checkpoint::DropPlan::decode(id, edit.after.as_deref()?)?;
    Some(edit)
}

pub fn experience_transfer(
    dimension: &str,
    record: &NbtCompound,
    owner: String,
    remainder: (u32, u32),
    archive: (&[u8], &[u8]),
    custody: Option<Edit>,
) -> Option<(Transfer, NbtCompound)> {
    let id = record.get_uuid("UUID")?;
    let mut after = record.clone();
    after.put_short("Value", i16::try_from(remainder.0).ok()?);
    after.put_int("Count", i32::try_from(remainder.1).ok()?);
    let entity_after = if remainder.1 == 0 {
        None
    } else {
        Some(records::encode(dimension, id, &after)?)
    };
    let mut edits = vec![
        Edit {
            target: Target::Entity(id),
            before: Some(records::encode(dimension, id, record)?),
            after: entity_after,
        },
        Edit {
            target: Target::Archive(owner),
            before: Some(archive.0.to_vec()),
            after: Some(archive.1.to_vec()),
        },
    ];
    edits.extend(custody);
    Some((
        Transfer {
            id: uuid::Uuid::new_v4(),
            edits,
        },
        after,
    ))
}

const fn valid_experience_archive(expected: Str, replacement: Str) -> bool {
    expected.len != 0
        && expected.len <= abi::MAX_SAVED_DATA_BYTES
        && !expected.ptr.is_null()
        && replacement.len != 0
        && replacement.len <= abi::MAX_SAVED_DATA_BYTES
        && !replacement.ptr.is_null()
}

unsafe extern "C" fn compare_ground_experience(
    raw: EntityRef,
    key: u64,
    snapshot: abi::ExperienceOrbSnapshot,
    amount: u64,
    expected: Str,
    replacement: Str,
) -> bool {
    if !valid_experience_archive(expected, replacement) {
        return false;
    }
    // SAFETY: both nonempty bounded inputs were checked above.
    let archive = unsafe { (expected.bytes(), replacement.bytes()) };
    journal_experience(raw, key, snapshot, amount, archive, None, None).is_some()
}

unsafe extern "C" fn compare_guarded_experience(
    raw: EntityRef,
    player: EntityRef,
    key: u64,
    snapshot: abi::ExperienceOrbSnapshot,
    amount: u64,
    expected: Str,
    replacement: Str,
    token: *const [u8; 16],
) -> bool {
    if !valid_experience_archive(expected, replacement) {
        return false;
    }
    // SAFETY: the entity handles, bounded archive bytes and token are borrowed for this call.
    let (Some(orb), Some(player), Some(token)) = (
        unsafe { entity(raw) },
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        unsafe { token.as_ref() },
    ) else {
        return false;
    };
    // SAFETY: both nonempty archive inputs were checked above.
    let archive = unsafe { (expected.bytes(), replacement.bytes()) };
    let world = orb.get_entity().world.load_full();
    crate::player_transactions::custody::with_guarded_player(&world, player, *token, |edit| {
        journal_experience(
            raw,
            key,
            snapshot,
            amount,
            archive,
            Some((&world, edit)),
            None,
        )
    })
    .is_some()
}

unsafe extern "C" fn compare_guarded_item(
    raw: EntityRef,
    player: EntityRef,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
    token: *const [u8; 16],
) -> bool {
    if count == 0
        || stack.len == 0
        || stack.len > abi::MAX_STACK_BYTES
        || stack.ptr.is_null()
        || !valid_experience_archive(expected, replacement)
    {
        return false;
    }
    // SAFETY: the handles, bounded bytes and token are borrowed for this call.
    let (Some(item), Some(player), Some(token)) = (
        item_entity(raw),
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        unsafe { token.as_ref() },
    ) else {
        return false;
    };
    // SAFETY: the nonempty bounded inputs were checked above.
    let (stack, expected, replacement) =
        unsafe { (stack.bytes(), expected.bytes(), replacement.bytes()) };
    let world = item.get_entity().world.load_full();
    crate::player_transactions::custody::with_guarded_player(&world, player, *token, |edit| {
        journal_take(
            raw,
            key,
            stack,
            Some(&world),
            None,
            |dimension, id, record, owner| {
                ground_archive_transfer(
                    dimension,
                    id,
                    record,
                    owner,
                    stack,
                    count,
                    (expected, replacement),
                    Some(edit),
                )
            },
        )
    })
    .is_some()
}

unsafe extern "C" fn compare_placed_item(
    raw_world: WorldRef,
    raw: EntityRef,
    cell: *const abi::ContentEntityEdit,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: the existing v1 callback borrows exactly one descriptor.
    unsafe {
        compare_item_cells(
            raw_world,
            raw,
            cell,
            1,
            key,
            stack,
            count,
            expected,
            replacement,
        )
    }
}

pub static GROUND_ITEM_CELLS: abi::GroundItemCellsV3 = abi::GroundItemCellsV3 {
    base: abi::GroundItemCellsV2 {
        base: abi::GroundItemCellsV1 {
            size: size_of::<abi::GroundItemCellsV3>(),
            compare: compare_item_cells,
        },
        compare_contact: compare_contact_item_cells,
    },
    debit_archive: debit_ground_archive::<false>,
    debit_contact_archive: debit_ground_archive::<true>,
};

fn ground_member_contact(item: &ItemEntity, member: BlockPos) -> bool {
    let min = Vector3::new(
        f64::from(member.0.x),
        f64::from(member.0.y),
        f64::from(member.0.z),
    );
    // A native item resting on the upper face is contact, not a remote scan.
    let max = min + Vector3::new(1.0, 1.000_1, 1.0);
    BoundingBox::new(min, max).intersects(&item.get_entity().bounding_box.load())
}

unsafe extern "C" fn debit_ground_archive<const CONTACT: bool>(
    raw: WorldRef,
    item: EntityRef,
    member: *const abi::ContentEntityEdit,
    stack: Str,
    count: u32,
    archive: *const abi::GuardedArchiveWitness,
) -> bool {
    if stack.ptr.is_null()
        || !(1..=abi::MAX_STACK_BYTES).contains(&stack.len)
        || count == 0
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the SDK borrows all exact descriptors for this synchronous call.
    let (Some(world), Some(member), Some(archive)) = (
        unsafe { world(raw) },
        unsafe { member.as_ref() }.and_then(decode_participant),
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    let Some(owner) = crate::content::owner(member.expected.state) else {
        return false;
    };
    let (Some(key), Some(module)) = (
        saved_data::output_archive_key(archive.key),
        crate::module(owner),
    ) else {
        return false;
    };
    if member.expected.entity.as_ref() != Some(&member.replacement)
        || !crate::content::in_owned_tick(raw, owner)
        || key
            .split_once(':')
            .is_none_or(|(namespace, _)| namespace != module.id)
        || archive.expected.ptr.is_null()
        || !(1..=abi::MAX_SAVED_DATA_BYTES).contains(&archive.expected.len)
    {
        return false;
    }
    let witness = saved_data::ArchiveWitness {
        key,
        // SAFETY: exact bounded witness bytes remain borrowed through settlement.
        expected: unsafe { archive.expected.bytes() },
    };
    let site = member.position;
    let placed = PlacedGround {
        world,
        cells: vec![member],
    };
    // SAFETY: exact nonempty stack bytes were bounded above.
    let stack = unsafe { stack.bytes() };
    journal_item(
        item,
        stack,
        Some(world),
        Some(placed),
        Some(&witness),
        |dimension, id, record| {
            let policy = if CONTACT {
                if !ground_member_contact(item_entity(item)?, site) {
                    return None;
                }
                PickupDelayPolicy::Contact
            } else {
                PickupDelayPolicy::Finite
            };
            let (debit, remaining) =
                ground_item_debit_record(dimension, id, record, stack, count, policy)?;
            Some((
                Transfer {
                    id: uuid::Uuid::new_v4(),
                    edits: vec![debit],
                },
                remaining,
            ))
        },
    )
    .is_some()
}

unsafe extern "C" fn compare_item_cells(
    raw_world: WorldRef,
    raw: EntityRef,
    cells: *const abi::ContentEntityEdit,
    cell_count: usize,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: forward the borrowed descriptors without extending their lifetime.
    unsafe {
        compare_item_cells_with_policy(
            raw_world,
            raw,
            cells,
            cell_count,
            key,
            stack,
            count,
            expected,
            replacement,
            PickupDelayPolicy::Finite,
        )
    }
}

unsafe extern "C" fn compare_contact_item_cells(
    raw_world: WorldRef,
    raw: EntityRef,
    cells: *const abi::ContentEntityEdit,
    cell_count: usize,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: forward the borrowed descriptors without extending their lifetime.
    unsafe {
        compare_item_cells_with_policy(
            raw_world,
            raw,
            cells,
            cell_count,
            key,
            stack,
            count,
            expected,
            replacement,
            PickupDelayPolicy::Contact,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn compare_item_cells_with_policy(
    raw_world: WorldRef,
    raw: EntityRef,
    cells: *const abi::ContentEntityEdit,
    cell_count: usize,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
    policy: PickupDelayPolicy,
) -> bool {
    if cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count)
        || count == 0
        || stack.len == 0
        || stack.len > abi::MAX_STACK_BYTES
        || stack.ptr.is_null()
        || !valid_experience_archive(expected, replacement)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller borrows a live world and cell_count initialized descriptors.
    let (Some(world), cells) = (unsafe {
        (
            world(raw_world),
            std::slice::from_raw_parts(cells, cell_count),
        )
    }) else {
        return false;
    };
    let Some(cells) = cells
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    // SAFETY: the nonempty bounded bytes were checked above.
    let (stack, expected, replacement) =
        unsafe { (stack.bytes(), expected.bytes(), replacement.bytes()) };
    journal_take(
        raw,
        key,
        stack,
        None,
        Some(PlacedGround { world, cells }),
        |dimension, id, record, owner| {
            ground_archive_transfer_with_policy(
                dimension,
                id,
                record,
                owner,
                stack,
                count,
                (expected, replacement),
                None,
                policy,
            )
        },
    )
    .is_some()
}

unsafe extern "C" fn compare_placed_experience(
    raw_world: WorldRef,
    raw: EntityRef,
    cell: *const abi::ContentEntityEdit,
    key: u64,
    snapshot: abi::ExperienceOrbSnapshot,
    amount: u64,
    expected: Str,
    replacement: Str,
) -> bool {
    if !valid_experience_archive(expected, replacement)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the world and cell descriptor are borrowed for this call.
    let (Some(world), Some(cell)) = (
        unsafe { world(raw_world) },
        unsafe { cell.as_ref() }.and_then(decode_participant),
    ) else {
        return false;
    };
    // SAFETY: the nonempty bounded bytes were checked above.
    let archive = unsafe { (expected.bytes(), replacement.bytes()) };
    journal_experience(
        raw,
        key,
        snapshot,
        amount,
        archive,
        None,
        Some(PlacedGround {
            world,
            cells: vec![cell],
        }),
    )
    .is_some()
}

pub static JOURNALED_TAKE: abi::JournaledGroundTakeV1Placed = abi::JournaledGroundTakeV1Placed {
    base: abi::JournaledGroundTakeV1ItemCustody {
        base: abi::JournaledGroundTakeV1Custody {
            base: abi::JournaledGroundTakeV1Experience {
                base: abi::JournaledGroundTakeV1Archive {
                    base: abi::JournaledGroundTakeV1 {
                        size: size_of::<abi::JournaledGroundTakeV1Placed>(),
                        take_one: take_one_journaled,
                    },
                    compare_archive: compare_ground_archive,
                },
                compare_experience: compare_ground_experience,
            },
            snapshot_custody: crate::player_transactions::custody::snapshot,
            compare_guarded_experience,
        },
        compare_guarded_item,
    },
    compare_placed_item,
    compare_placed_experience,
};

fn effective_components_equal(a: &ItemStack, b: &ItemStack) -> bool {
    // Compare the effective maps, not the serialized patches. Explicit removal
    // of DAMAGE still changes map membership, even though its value is ignored.
    a.item
        .iter_components()
        .map(|(id, _)| id)
        .chain(a.patch.iter().map(|(id, _)| *id))
        .chain(b.item.iter_components().map(|(id, _)| id))
        .chain(b.patch.iter().map(|(id, _)| *id))
        .all(|id| {
            match (
                a.get_data_component_by_id(id),
                b.get_data_component_by_id(id),
            ) {
                (None, None) => true,
                (Some(a), Some(b)) => id == DataComponent::Damage || a.equal(b),
                _ => false,
            }
        })
}

unsafe extern "C" fn match_components(a: Str, b: Str, components: bool, damage: bool) -> i32 {
    let (Some(a), Some(b)) = (read_stack(a), read_stack(b)) else {
        return -1;
    };
    if a.is_empty() || b.is_empty() {
        return -1;
    }
    i32::from(
        (!damage || a.get_damage() == b.get_damage())
            && (!components || effective_components_equal(&a, &b)),
    )
}

unsafe extern "C" fn components_empty(raw: Str) -> i32 {
    let Some(stack) = read_stack(raw) else {
        return -1;
    };
    if stack.is_empty() {
        return -1;
    }
    i32::from(
        stack
            .item
            .iter_components()
            .map(|(id, _)| id)
            .chain(stack.patch.iter().map(|(id, _)| *id))
            .all(|id| stack.get_data_component_by_id(id).is_none()),
    )
}

unsafe extern "C" fn in_tag(stack: Str, tag: Str) -> i32 {
    use pumpkin_data::tag::Taggable;
    let Some(stack) = read_stack(stack) else {
        return -1;
    };
    if stack.is_empty() {
        return -1;
    }
    // SAFETY: the tag string is borrowed for this call.
    i32::from(
        stack
            .item
            .is_tagged_with(unsafe { tag.str() })
            .unwrap_or(false),
    )
}

unsafe extern "C" fn registry_id(item: Str) -> i32 {
    // SAFETY: the item identifier is borrowed for this call.
    let name = unsafe { item.str() };
    let Some((namespace, path)) = name.split_once(':') else {
        return -1;
    };
    if namespace.is_empty() || path.is_empty() || path.contains(':') {
        return -1;
    }
    Item::from_registry_key(name).map_or(-1, |item| i32::from(item.id))
}

unsafe extern "C" fn registry_name(id: u32, out: Sink) -> bool {
    let Some(item) = u16::try_from(id).ok().and_then(Item::from_id) else {
        return false;
    };
    let name = item.identifier();
    // SAFETY: the name is live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(name.as_bytes())) };
    true
}

pub static ITEM_STACKS: abi::ItemStacksV1Match = abi::ItemStacksV1Match {
    base: abi::ItemStacksV1Pickup {
        base: abi::ItemStacksV1Damage {
            base: abi::ItemStacksV1MaxEnchantment {
                base: abi::ItemStacksV1Fuel {
                    base: abi::ItemStacksV1 {
                        size: size_of::<abi::ItemStacksV1Match>(),
                        entity_stack,
                        set_entity_stack,
                        spawn,
                        info,
                        component,
                    },
                    fuel,
                },
                has_maxed_enchantment,
            },
            damage,
        },
        portable_block_entity,
        thrower,
        take_one,
    },
    match_components,
    in_tag,
    registry_id,
    registry_name,
    crafting_remainder,
    components_empty,
    spawn_with_flags,
};

pub static ITEM_INSPECTION: abi::ItemInspectionV1Mining = abi::ItemInspectionV1Mining {
    base: abi::ItemInspectionV1Mending {
        base: abi::ItemInspectionV1 {
            size: size_of::<abi::ItemInspectionV1Mining>(),
            food: inspect_food,
            hunger: inspect_hunger,
            tool: inspect_tool,
            potion_effects: inspect_potion,
        },
        mending_repair,
    },
    mining_progress,
};

unsafe extern "C" fn mining_progress(
    raw: WorldRef,
    player: EntityRef,
    pos: abi::Pos,
    expected: u32,
    stack: Str,
    neutral: bool,
) -> f32 {
    // SAFETY: the world, player and saved stack are borrowed for the call.
    let (Some(world), Some(player), Some(stack)) = (
        unsafe { world(raw) },
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        read_stack(stack),
    ) else {
        return f32::NAN;
    };
    let Some(state) = world.get_block_state_id_if_loaded(&crate::content::block_pos(pos)) else {
        return f32::NAN;
    };
    if state.as_u32() != expected || !std::ptr::eq(world, player.world().as_ref()) {
        return f32::NAN;
    }
    let block = state.to_block();
    let state = state.to_state();
    if !neutral && !stack.are_equal(&player.inventory().held_item()) {
        return f32::NAN;
    }
    if block.hardness < 0.0 {
        return 0.0;
    }
    if block.hardness == 0.0 {
        return 1.0;
    }
    if !neutral {
        return pumpkin_core::block::calc_block_breaking(player, state, block);
    }
    let mut speed = stack.get_speed(block);
    let efficiency = stack.get_enchantment_level(&pumpkin_data::Enchantment::EFFICIENCY);
    if speed > 1.0 && efficiency > 0 {
        speed += (efficiency * efficiency + 1) as f32;
    }
    let divisor = if !state.tool_required() || stack.is_correct_for_drops(block) {
        30.0
    } else {
        100.0
    };
    speed / block.hardness / divisor
}

unsafe extern "C" fn mending_repair(raw: Str, max_damage: i32, out: Sink) -> i32 {
    if !(1..=1024).contains(&max_damage) {
        return 0;
    }
    let Some(mut stack) = read_stack(raw) else {
        return 0;
    };
    if stack.is_empty()
        || !stack.is_damageable()
        || stack.get_enchantment_level(&pumpkin_data::Enchantment::MENDING) <= 0
    {
        return 0;
    }
    let restored = stack.repair_item(max_damage);
    if restored <= 0 {
        return 0;
    }
    let Some(nbt) = stack.to_nbt() else {
        return 0;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    // SAFETY: output bytes are borrowed only for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    restored
}

unsafe extern "C" fn inspect_food(raw: Str, out: *mut abi::FoodInfo) -> bool {
    let Some(stack) = read_stack(raw) else {
        return false;
    };
    let Some(food) = stack.get_data_component::<pumpkin_data::data_component_impl::FoodImpl>()
    else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let info = abi::FoodInfo {
        nutrition: food.nutrition,
        saturation: food.saturation,
        always_edible: food.can_always_eat,
    };
    // SAFETY: output is caller-owned and valid for this call.
    unsafe { out.write(info) };
    true
}

unsafe extern "C" fn inspect_hunger(raw: EntityRef, out: *mut abi::HungerInfo) -> bool {
    // SAFETY: entity is borrowed for the call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let manager = &player.hunger_manager;
    let info = abi::HungerInfo {
        food: manager.level.load(),
        saturation: manager.saturation.load(),
    };
    // SAFETY: output is caller-owned and valid for this call.
    unsafe { out.write(info) };
    true
}

unsafe extern "C" fn inspect_tool(raw: Str, state: u32, out: *mut abi::ToolInfo) -> bool {
    let (Some(stack), Some(state)) = (
        read_stack(raw),
        pumpkin_data::BlockStateId::from_runtime_id(state),
    ) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let block = state.to_block();
    let info = abi::ToolInfo {
        speed: stack.get_speed(block),
        correct_for_drops: stack.is_correct_for_drops(block),
        requires_correct_tool: state.to_state().tool_required(),
    };
    // SAFETY: output is caller-owned and valid for this call.
    unsafe { out.write(info) };
    true
}

unsafe extern "C" fn inspect_potion(
    raw: Str,
    ctx: *mut std::ffi::c_void,
    visitor: abi::PotionEffectVisitor,
) -> bool {
    let Some(stack) = read_stack(raw) else {
        return false;
    };
    if stack
        .get_data_component::<pumpkin_data::data_component_impl::PotionContentsImpl>()
        .is_none()
    {
        return false;
    }
    for (effect, duration, amplifier, _, _, _) in
        pumpkin_core::item::potion::PotionContents::read_potion_effects(&stack)
    {
        let id = pumpkin_data::structure_registry::full_id(effect.minecraft_name);
        // SAFETY: id lives until visitor returns.
        unsafe {
            visitor(ctx, Str::from(id.as_str()), duration, amplifier);
        }
    }
    true
}

/// Validated display fields, or `None` when any is out of range.
fn display(display: *const abi::ItemDisplay) -> Option<(Vector3<f64>, abi::ItemDisplay)> {
    // SAFETY: the caller borrows the display for this call.
    let display = *unsafe { display.as_ref() }?;
    let position = finite(abi::Vec3(display.position))?;
    let valid = display.rotation.iter().all(|value| value.is_finite())
        && display.scale.is_finite()
        && display.context <= MAX_DISPLAY_CONTEXT
        && (0..=MAX_TELEPORT_DURATION).contains(&display.interpolation);
    valid.then_some((position, display))
}

fn apply(entity: &ItemDisplayEntity, display: &abi::ItemDisplay) {
    let shown = &entity.display;
    shown.set_teleport_duration(display.interpolation);
    shown.set_left_rotation(display.rotation);
    shown.set_scale(Vector3::new(display.scale, display.scale, display.scale));
    entity.set_item_display_mode(display.context);
}

fn apply_diff(entity: &ItemDisplayEntity, previous: &abi::ItemDisplay, display: &abi::ItemDisplay) {
    let shown = &entity.display;
    if previous.interpolation != display.interpolation {
        shown.set_teleport_duration(display.interpolation);
    }
    if previous.rotation != display.rotation {
        shown.set_left_rotation(display.rotation);
    }
    if previous.scale.to_bits() != display.scale.to_bits() {
        shown.set_scale(Vector3::new(display.scale, display.scale, display.scale));
    }
    if previous.context != display.context {
        entity.set_item_display_mode(display.context);
    }
}

fn position_changed(a: Vector3<f64>, b: Vector3<f64>) -> bool {
    (a.x - b.x).abs() > 1e-4 || (a.y - b.y).abs() > 1e-4 || (a.z - b.z).abs() > 1e-4
}

fn live(id: i32) -> Option<Arc<ItemDisplayEntity>> {
    let mut displays = crate::lock(&DISPLAYS);
    let entity = displays.get(&id)?.entity.upgrade();
    let Some(entity) = entity.filter(|e| !e.display.entity.removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    Some(entity)
}

fn live_with_previous(
    id: i32,
    new_pos: Vector3<f64>,
    new_display: abi::ItemDisplay,
) -> Option<(
    Arc<ItemDisplayEntity>,
    Vector3<f64>,
    Option<abi::ItemDisplay>,
)> {
    let mut displays = crate::lock(&DISPLAYS);
    let entry = displays.get_mut(&id)?;
    let entity = entry.entity.upgrade();
    let Some(entity) = entity.filter(|e| !e.display.entity.removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    let prev_pos = entry.last_position;
    let shared_world = entity.display.entity.world.load();
    let stopped_spin = entry.spin.stop(&shared_world, id);
    let prev_display = (!stopped_spin).then_some(entry.last_display).flatten();
    if position_changed(prev_pos, new_pos) {
        entry.last_position = new_pos;
    }
    entry.last_display = Some(new_display);
    Some((entity, prev_pos, prev_display))
}

unsafe extern "C" fn spawn_item(raw: WorldRef, stack: Str, shown: *const abi::ItemDisplay) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(stack), Some((position, shown))) = (
        unsafe { world(raw) }.and_then(shared),
        read_stack(stack),
        display(shown),
    ) else {
        return 0;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::ITEM_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let display = ItemDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_item(stack);
    apply(&display, &shown);
    world.spawn_entity_non_save(display.clone());
    insert_display(id, &display, position, Some(shown));
    id
}

unsafe extern "C" fn update(raw: WorldRef, id: i32, shown: *const abi::ItemDisplay) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some((position, shown))) = (unsafe { world(raw) }, display(shown)) else {
        return false;
    };
    let Some((entity, prev_pos, prev_display)) = live_with_previous(id, position, shown) else {
        return false;
    };
    if let Some(prev_display) = prev_display {
        apply_diff(&entity, &prev_display, &shown);
    } else {
        apply(&entity, &shown);
    }
    if position_changed(prev_pos, position) {
        entity.display.entity.set_pos(position);
    }
    true
}

unsafe extern "C" fn update_item_interpolated(
    raw: WorldRef,
    id: i32,
    shown: *const abi::ItemDisplay,
    duration: i32,
) -> bool {
    // SAFETY: the world and transform are borrowed for this call.
    let (Some(world), Some((position, shown))) = (unsafe { world(raw) }, display(shown)) else {
        return false;
    };
    if !(0..=1200).contains(&duration) {
        return false;
    }
    let Some((entity, spin_outcome, prev_display, pos_changed)) = ({
        let mut displays = crate::lock(&DISPLAYS);
        let Some(entry) = displays.get_mut(&id) else {
            return false;
        };
        let Some(entity) = entry
            .entity
            .upgrade()
            .filter(|e| !e.display.entity.removed.load(Ordering::Relaxed))
        else {
            displays.remove(&id);
            crate::display_spin::remove_entity(id);
            return false;
        };
        let shared_world = entity.display.entity.world.load();
        if !std::ptr::eq(world, shared_world.as_ref()) {
            return false;
        }
        let prev_pos = entry.last_position;
        let prev_display = entry.last_display;
        let pos_changed = position_changed(prev_pos, position);
        let now = shared_world.get_world_age();
        let sample = crate::display_spin::PoseSample {
            position: [position.x, position.y, position.z],
            translation: [0.0, 0.0, 0.0],
            rotation: shown.rotation,
            scale: [shown.scale, shown.scale, shown.scale],
            brightness: i32::from(shown.context),
            transform_interpolation: duration,
            position_interpolation: shown.interpolation,
        };
        let spin_outcome = entry.spin.observe(&shared_world, id, now, sample);
        entry.last_position = position;
        entry.last_display = Some(shown);
        Some((entity, spin_outcome, prev_display, pos_changed))
    }) else {
        return false;
    };
    match spin_outcome {
        crate::display_spin::SpinOutcome::Offloaded => {}
        crate::display_spin::SpinOutcome::StoppedAndRestore => {
            apply(&entity, &shown);
            entity.display.set_interpolation_duration(duration);
            entity.display.restart_interpolation();
            entity.display.entity.set_pos(position);
        }
        crate::display_spin::SpinOutcome::PassThrough => {
            if let Some(prev) = prev_display {
                apply_diff(&entity, &prev, &shown);
            } else {
                apply(&entity, &shown);
            }
            entity.display.set_interpolation_duration(duration);
            entity.display.restart_interpolation();
            if pos_changed {
                entity.display.entity.set_pos(position);
            }
        }
    }
    true
}

unsafe extern "C" fn set_item(raw: WorldRef, id: i32, stack: Str) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some(entity), Some(stack)) = (unsafe { world(raw) }, live(id), read_stack(stack))
    else {
        return false;
    };
    entity.set_item(stack);
    true
}

unsafe extern "C" fn decorate_item_display(
    stack: Str,
    preference: Str,
    alternative: *const abi::ItemDisplayAlternative,
    out: Sink,
) -> bool {
    if !(1..=128).contains(&preference.len) || preference.ptr.is_null() {
        return false;
    }
    // SAFETY: the name and alternative are borrowed for this synchronous call.
    let (preference, alternative) = unsafe { (preference.str(), alternative.as_ref()) };
    let (Some(mut stack), Some(pose)) = (read_stack(stack), alternative) else {
        return false;
    };
    let rotation_length_squared: f32 = pose.rotation.iter().map(|value| value * value).sum();
    if !crate::content_pack::valid_model(preference)
        || !pose.translation.iter().all(|value| value.abs() <= 16.0)
        || !(0.999..=1.001).contains(&rotation_length_squared)
        || !(0.0..=64.0).contains(&pose.scale)
        || pose.context > MAX_DISPLAY_CONTEXT
    {
        return false;
    }
    let mut metadata = NbtCompound::new();
    metadata.put_string("preference", preference.to_owned());
    metadata.put_list("translation", pose.translation.map(NbtTag::Float).to_vec());
    metadata.put_list("left_rotation", pose.rotation.map(NbtTag::Float).to_vec());
    metadata.put_float("scale", pose.scale);
    metadata.put_byte("context", pose.context as i8);

    let mut custom = stack
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |data| data.data.clone());
    custom.put(ITEM_DISPLAY_ALTERNATIVE_KEY, NbtTag::Compound(metadata));
    stack.set_data_component(CustomDataImpl::new(custom));
    let Some(bytes) = stack_image(&stack).filter(|bytes| bytes.len() <= abi::MAX_STACK_BYTES)
    else {
        return false;
    };
    // SAFETY: output bytes are borrowed until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub static ITEM_DISPLAY_ALTERNATIVES_TABLE: abi::ItemDisplayAlternativesV1 =
    abi::ItemDisplayAlternativesV1 {
        size: size_of::<abi::ItemDisplayAlternativesV1>(),
        decorate: decorate_item_display,
    };

unsafe extern "C" fn remove(raw: WorldRef, id: i32) {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return;
    };
    let entity = crate::lock(&DISPLAYS)
        .remove(&id)
        .and_then(|entry| entry.entity.upgrade());
    if let Some(entity) = entity {
        world.remove_entity(entity.as_ref());
    }
}

static TEXT_DISPLAYS: LazyLock<Mutex<HashMap<abi::TextDisplayHandle, Weak<TextDisplayEntity>>>> =
    LazyLock::new(Mutex::default);

fn valid_display_transform(t: &abi::BlockDisplay) -> bool {
    let bounded = |v: &f32| v.is_finite() && v.abs() <= 1024.0;
    t.position
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
        && t.translation.iter().all(bounded)
        && t.scale.iter().all(bounded)
        && t.rotation.iter().all(|v| v.is_finite())
        && (t.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() <= 0.01
        && (0..=1200).contains(&t.transform_interpolation)
        && (0..=MAX_TELEPORT_DURATION).contains(&t.position_interpolation)
        && (t.brightness == -1 || t.brightness & !(0xF << 4 | 0xF << 20) == 0)
}

fn valid_text_display(shown: &abi::TextDisplay) -> bool {
    valid_display_transform(&shown.transform)
        && shown.billboard <= 3
        && shown.alignment <= 2
        && shown.flags & !7 == 0
        && (1..=4096).contains(&shown.line_width)
}

unsafe extern "C" fn spawn_item_transformed(
    raw: WorldRef,
    stack: Str,
    shown: *const abi::BlockDisplay,
    context: u8,
) -> i32 {
    // SAFETY: world and transform are borrowed for the call.
    let (Some(world), Some(stack), Some(shown)) = (
        unsafe { world(raw) }.and_then(shared),
        read_stack(stack),
        unsafe { shown.as_ref() },
    ) else {
        return 0;
    };
    let [x, y, z] = shown.position;
    let pos = Vector3::new(x, y, z);
    if context > MAX_DISPLAY_CONTEXT
        || !valid_display_transform(shown)
        || !loaded_position(&world, pos)
    {
        return 0;
    }
    let entity = Entity::new(world.clone(), pos, &EntityType::ITEM_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let display = ItemDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_item(stack);
    display.set_item_display_mode(context);
    let [x, y, z] = shown.translation;
    let [sx, sy, sz] = shown.scale;
    display.display.set_translation(Vector3::new(x, y, z));
    display.display.set_left_rotation(shown.rotation);
    display.display.set_scale(Vector3::new(sx, sy, sz));
    display
        .display
        .set_interpolation_duration(shown.transform_interpolation);
    display
        .display
        .set_teleport_duration(shown.position_interpolation);
    display.display.set_interpolation_start_delta_ticks(0);
    display.display.set_brightness(shown.brightness);
    world.spawn_entity_non_save(display.clone());
    insert_display(id, &display, pos, None);
    id
}

fn loaded_position(world: &World, pos: Vector3<f64>) -> bool {
    let block = BlockPos::floored_v(pos);
    world.is_in_build_limit(block) && world.level.is_chunk_loaded(&block.chunk_position())
}

fn text_component(text: Str, color: u32) -> Option<TextComponent> {
    if text.len > 4096 || (text.len != 0 && text.ptr.is_null()) || color > 0xff_ffff {
        return None;
    }
    // SAFETY: the caller borrows the bytes for this call.
    let text = std::str::from_utf8(unsafe { text.bytes() }).ok()?;
    let [_, r, g, b] = color.to_be_bytes();
    Some(TextComponent::text(text.to_owned()).color_rgb(RGBColor::new(r, g, b)))
}

fn apply_text(entity: &TextDisplayEntity, shown: &abi::TextDisplay) {
    let t = &shown.transform;
    let [x, y, z] = t.translation;
    let [sx, sy, sz] = t.scale;
    entity.display.set_translation(Vector3::new(x, y, z));
    entity.display.set_left_rotation(t.rotation);
    entity.display.set_scale(Vector3::new(sx, sy, sz));
    entity
        .display
        .set_interpolation_duration(t.transform_interpolation);
    entity
        .display
        .set_teleport_duration(t.position_interpolation);
    entity.display.set_interpolation_start_delta_ticks(0);
    entity.display.set_brightness(t.brightness);
    entity.display.set_billboard(shown.billboard);
    entity.set_alignment(shown.alignment);
    entity.set_text_opacity(shown.opacity as i8);
    entity.set_background_color(shown.background as i32);
    entity.set_line_width(shown.line_width);
    entity.set_shadow(shown.flags & 1 != 0);
    entity.set_see_through(shown.flags & 2 != 0);
    entity.set_use_default_background(shown.flags & 4 != 0);
}

fn live_text(world: &World, id: abi::TextDisplayHandle) -> Option<Arc<TextDisplayEntity>> {
    let mut displays = crate::lock(&TEXT_DISPLAYS);
    let entity = displays.get(&id)?.upgrade();
    let Some(entity) = entity.filter(|e| !e.get_entity().removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    std::ptr::eq(entity.get_entity().world.load().as_ref(), world).then_some(entity)
}

unsafe extern "C" fn spawn_text(
    raw: WorldRef,
    text: Str,
    color: u32,
    shown: *const abi::TextDisplay,
    out: *mut abi::TextDisplayHandle,
) -> bool {
    // SAFETY: the world, settings and output are borrowed for this call.
    let (Some(world), Some(shown), Some(out), Some(text)) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { shown.as_ref() },
        unsafe { out.as_mut() },
        text_component(text, color),
    ) else {
        return false;
    };
    let [x, y, z] = shown.transform.position;
    let pos = Vector3::new(x, y, z);
    if !valid_text_display(shown) || !loaded_position(&world, pos) {
        return false;
    }
    let entity = Entity::new(world.clone(), pos, &EntityType::TEXT_DISPLAY);
    entity.set_has_no_gravity(true);
    let display = TextDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_text(text);
    apply_text(&display, shown);
    world.spawn_entity_non_save(display.clone());
    let mut displays = crate::lock(&TEXT_DISPLAYS);
    if displays.len() >= 64 && displays.len() == displays.capacity() {
        displays.retain(|_, weak| {
            weak.upgrade()
                .is_some_and(|e| !e.get_entity().removed.load(Ordering::Relaxed))
        });
        if displays.capacity() > 128 && displays.len().saturating_mul(4) < displays.capacity() {
            displays.shrink_to_fit();
        }
    }
    let id = abi::TextDisplayHandle(*uuid::Uuid::new_v4().as_bytes());
    displays.insert(id, Arc::downgrade(&display));
    *out = id;
    true
}

unsafe extern "C" fn update_text(
    raw: WorldRef,
    id: abi::TextDisplayHandle,
    shown: *const abi::TextDisplay,
) -> bool {
    // SAFETY: the world and settings are borrowed for this call.
    let (Some(world), Some(shown)) = (unsafe { world(raw) }, unsafe { shown.as_ref() }) else {
        return false;
    };
    let [x, y, z] = shown.transform.position;
    let pos = Vector3::new(x, y, z);
    if !valid_text_display(shown) || !loaded_position(world, pos) {
        return false;
    }
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    apply_text(&entity, shown);
    entity.get_entity().set_pos(pos);
    true
}

unsafe extern "C" fn set_text(
    raw: WorldRef,
    id: abi::TextDisplayHandle,
    text: Str,
    color: u32,
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(text)) = (unsafe { world(raw) }, text_component(text, color)) else {
        return false;
    };
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    entity.set_text(text);
    true
}

unsafe extern "C" fn remove_text(raw: WorldRef, id: abi::TextDisplayHandle) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    crate::lock(&TEXT_DISPLAYS).remove(&id);
    world.remove_entity(entity.as_ref());
    true
}

unsafe extern "C" fn set_item_billboard(raw: WorldRef, id: i32, mode: u8) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), Some(entity)) = (unsafe { world(raw) }, live(id)) else {
        return false;
    };
    if mode > 3 || !std::ptr::eq(world, entity.display.entity.world.load().as_ref()) {
        return false;
    }
    entity.display.set_billboard(mode);
    true
}

pub static DISPLAYS_TABLE: abi::DisplaysV1ItemTransform = abi::DisplaysV1ItemTransform {
    base: abi::DisplaysV1ItemInterpolation {
        base: abi::DisplaysV1ItemBillboard {
            base: abi::DisplaysV1Text {
                base: abi::DisplaysV1 {
                    size: size_of::<abi::DisplaysV1ItemTransform>(),
                    spawn_item,
                    update,
                    set_item,
                    remove,
                },
                spawn_text,
                update_text,
                set_text,
                remove_text,
            },
            set_item_billboard,
        },
        update_item_interpolated,
    },
    spawn_item_transformed,
};
