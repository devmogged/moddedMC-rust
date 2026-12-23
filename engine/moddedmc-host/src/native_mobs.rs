//! Selected native mobs are dispatched after their completed native tick.

use std::{
    ptr,
    sync::{Arc, Mutex},
};

use moddedmc_api::abi::{self, EntityRef, Reg, Sink, Str, WorldRef, code};
use pumpkin_core::{
    entity::EntityBase,
    plugin::{
        BoxFuture, EventPriority, EventRwHandler, server::server_tick_end::ServerTickEndEvent,
    },
    server::Server,
    world::{World, set_native_entity_tick_observer},
};
use pumpkin_data::{data_component::DataComponent, entity::EntityType};
use pumpkin_nbt::tag::NbtTag;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

pub static TABLE: abi::NativeMobLifecycleV1 = abi::NativeMobLifecycleV1 {
    size: size_of::<abi::NativeMobLifecycleV1>(),
    on_tick,
    hatch,
    variant,
    opposite_hand: crate::interaction::opposite_mob_hand,
    consume_opposite_hand: crate::interaction::consume_opposite_mob_hand,
};

struct Observation {
    world: Arc<World>,
    id: i32,
    uuid: uuid::Uuid,
}

static OBSERVED: Mutex<Vec<Observation>> = Mutex::new(Vec::new());

pub fn attach(server: &Arc<Server>) {
    if crate::content::has_native_mob_ticks() && set_native_entity_tick_observer(observe) {
        server
            .plugin_manager
            .register_blocking::<ServerTickEndEvent, _>(
                Arc::new(Dispatch),
                EventPriority::Normal,
                None,
            );
    }
}

fn observe(entity: &dyn EntityBase) {
    let base = entity.get_entity();
    if crate::content::native_mob_tick_callbacks(base.entity_type.id).is_empty()
        || base.is_removed()
        || entity.get_mob().is_none()
        || crate::mobs::registered_kind(entity).is_some()
    {
        return;
    }
    crate::lock(&OBSERVED).push(Observation {
        world: base.world.load_full(),
        id: base.entity_id,
        uuid: base.entity_uuid,
    });
}

struct Dispatch;

impl EventRwHandler<ServerTickEndEvent> for Dispatch {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        _event: &'a mut ServerTickEndEvent,
    ) -> BoxFuture<'a, ()> {
        let mut records = std::mem::take(&mut *crate::lock(&OBSERVED));
        for Observation { world, id, uuid } in &records {
            let Some(native) = world.get_entity_by_id(*id) else {
                continue;
            };
            let entity: &dyn EntityBase = native.as_ref();
            let base = entity.get_entity();
            if base.entity_uuid != *uuid
                || base.is_removed()
                || !ptr::eq(world.as_ref(), &raw const **base.world.load())
            {
                continue;
            }
            let raw_world: WorldRef = ptr::from_ref(world.as_ref()).cast();
            for &(owner, callback) in crate::content::native_mob_tick_callbacks(base.entity_type.id)
            {
                crate::content::with_tick_owner(raw_world, owner, || {
                    // SAFETY: the exact observed world and entity live through this synchronous call.
                    unsafe { callback(raw_world, ptr::from_ref(&entity).cast()) };
                });
            }
        }
        records.clear();
        let mut pending = crate::lock(&OBSERVED);
        if pending.is_empty() {
            *pending = records;
        }
        Box::pin(async {})
    }
}

fn native_kind(kind: &str) -> Option<&'static EntityType> {
    let kind = kind.strip_prefix("minecraft:")?;
    EntityType::from_name(kind)
}

unsafe extern "C" fn on_tick(reg: Reg, raw_kind: Str, callback: abi::NativeMobTickFn) -> i32 {
    if raw_kind.ptr.is_null() || !(1..=256).contains(&raw_kind.len) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration owns the borrowed ID and a live staging handle.
    let Some(kind) = native_kind(unsafe { raw_kind.str() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: reg identifies the live module registration staging this hook.
    let staging = unsafe { crate::native::staging(reg) };
    let slot = &mut staging.content_hooks.native_mob_tick;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some((kind.id, callback));
    code::OK
}

fn variant_component(name: &str) -> Option<DataComponent> {
    Some(match name {
        "minecraft:parrot/variant" => DataComponent::ParrotVariant,
        "minecraft:wolf/variant" => DataComponent::WolfVariant,
        "minecraft:cat/variant" => DataComponent::CatVariant,
        "minecraft:frog/variant" => DataComponent::FrogVariant,
        _ => return None,
    })
}

fn native_variant(entity: &dyn EntityBase, component: DataComponent) -> Option<NbtTag> {
    if crate::mobs::registered_kind(entity).is_some() {
        return None;
    }
    let tag = entity.get_mob()?.mob_get_component(component)?.write_data();
    matches!(tag, NbtTag::String(_)).then_some(tag)
}

unsafe extern "C" fn variant(entity: EntityRef, component: Str, out: Sink) -> bool {
    if component.ptr.is_null() || !(1..=256).contains(&component.len) {
        return false;
    }
    // SAFETY: the entity and component ID are lent until the sink returns.
    let (Some(entity), Some(component)) = (
        unsafe { crate::content::entity(entity) },
        variant_component(unsafe { component.str() }),
    ) else {
        return false;
    };
    let Some(NbtTag::String(variant)) = native_variant(entity, component) else {
        return false;
    };
    // SAFETY: the sink copies the native component's string synchronously.
    unsafe { (out.put)(out.ctx, 0, Str::new(variant.as_bytes())) };
    true
}

unsafe extern "C" fn hatch(
    raw_world: WorldRef,
    kind: Str,
    desc: *const abi::NativeMobHatch,
) -> i32 {
    // SAFETY: caller lends a world and the complete descriptor for this call.
    let (Some(world), Some(desc)) = (
        unsafe { crate::content::world(raw_world) }.and_then(crate::content::shared),
        unsafe { desc.as_ref() },
    ) else {
        return -1;
    };
    let appearance = desc.appearance;
    if [kind, appearance.component, appearance.variant]
        .into_iter()
        .any(|id| id.ptr.is_null() || !(1..=256).contains(&id.len))
    {
        return -1;
    }
    // SAFETY: the borrowed input strings were validated before decoding.
    let (kind, component, variant) = unsafe {
        (
            kind.str(),
            appearance.component.str(),
            appearance.variant.str(),
        )
    };
    hatch_native(&world, kind, component, variant, desc).unwrap_or(-1)
}

fn hatch_native(
    world: &Arc<World>,
    kind: &str,
    component: &str,
    variant: &str,
    desc: &abi::NativeMobHatch,
) -> Option<i32> {
    native_kind(kind)?;
    let component = variant_component(component)?;
    let [x, y, z] = desc.position.0;
    if ![x, y, z]
        .into_iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.)
        || !desc.yaw.is_finite()
        || !(-24000..=0).contains(&desc.age)
    {
        return None;
    }
    let cell = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
    if !world.is_loaded(&cell) {
        return None;
    }
    let native = crate::mobs::create(kind, world, Vector3::new(x, y, z))?;
    let mob = native.get_mob()?;
    let expected = variant.strip_prefix("minecraft:").unwrap_or(variant);
    mob.mob_apply_implicit_component(component, variant);
    let NbtTag::String(actual) = native_variant(native.as_ref(), component)? else {
        return None;
    };
    if actual.strip_prefix("minecraft:").unwrap_or(&actual) != expected
        || (desc.age != 0 && !mob.as_ageable()?.initialize_juvenile(desc.age))
    {
        return None;
    }
    let base = native.get_entity();
    base.set_rotation(desc.yaw, 0.);
    let id = base.entity_id;
    world.spawn_entity(native).then_some(id)
}
