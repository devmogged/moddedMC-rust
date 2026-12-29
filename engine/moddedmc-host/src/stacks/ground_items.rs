//! Ground-item lookup, pickup admission and native item lifecycle hooks.

use std::sync::{Arc, PoisonError};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::{
    entity::{EntityBase, item::ItemEntity},
    world::World,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::boundingbox::BoundingBox;

use crate::content::world;

use super::{finite, item_entity};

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

pub fn item_fire_immunity_hook(
    item_id: u16,
) -> Option<pumpkin_core::entity::item::ItemFireImmunityQuery> {
    crate::content::item_fire_immunity(item_id)?;
    Some(dispatch_item_fire_immunity)
}

fn dispatch_item_fire_immunity(
    world: &Arc<World>,
    stack: &pumpkin_data::item_stack::ItemStack,
) -> bool {
    let Some(callback) = crate::content::item_fire_immunity(stack.item.id) else {
        return false;
    };
    let Some(saved) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.is_empty() || bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the registered key, world and saved stack are borrowed for this query.
    unsafe {
        callback(
            Arc::as_ptr(world).cast(),
            Str::new(stack.item.registry_key.as_bytes()),
            Str::new(&bytes),
        )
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
    on_item_fire_immunity: crate::content::on_item_fire_immunity,
};
