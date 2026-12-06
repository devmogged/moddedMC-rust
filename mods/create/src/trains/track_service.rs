use std::panic::{AssertUnwindSafe, catch_unwind};

use moddedmc_api::{
    RegistrationError, Registry, abi, interaction,
    services::{
        self,
        create_tracks::{Gauge, NAME, StandardTrack, Table, VERSION},
    },
};

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register,
    events,
    use_item,
    register_without_collision,
    register_mixed_crossing,
    register_gauged,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: Create owns the immutable process-lifetime table.
    unsafe { services.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn register(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
) -> i32 {
    // SAFETY: forward all borrows unchanged from the caller.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (Gauge::Standard, true),
        )
    }
}

unsafe extern "C" fn register_without_collision(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
) -> i32 {
    // SAFETY: forward all borrows unchanged from the caller.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (Gauge::Standard, false),
        )
    }
}

unsafe extern "C" fn register_gauged(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
    gauge: u8,
    has_collision: bool,
) -> i32 {
    let gauge = match gauge {
        1 => Gauge::Narrow,
        2 => Gauge::Wide,
        _ => return abi::code::INVALID_DEFINITION,
    };
    // SAFETY: forward the caller's registration and string borrows unchanged.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (gauge, has_collision),
        )
    }
}

unsafe fn register_track(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
    (gauge, has_collision): (Gauge, bool),
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, name, material, model_prefix, item_model]
                .iter()
                .any(|value| value.ptr.is_null() || !(1..=256).contains(&value.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the caller supplies a live registrar and strings for this call.
        let result = unsafe {
            let track = StandardTrack {
                id: id.str(),
                name: name.str(),
                material: material.str(),
                model_prefix: model_prefix.str(),
                item_model: item_model.str(),
            };
            services::with_borrowed_registry(registry, |registry| {
                super::runtime::register_addon(content, registry, &track, gauge, has_collision)
            })
        };
        match result {
            Ok(()) => abi::code::OK,
            Err(RegistrationError::DuplicateId) => abi::code::DUPLICATE_ID,
            Err(_) => abi::code::INVALID_DEFINITION,
        }
    }))
    .unwrap_or(abi::code::INVALID_DEFINITION)
}

unsafe extern "C" fn register_mixed_crossing(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    graph_material: abi::Str,
    model_root: abi::Str,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, name, graph_material, model_root]
                .iter()
                .any(|value| value.ptr.is_null() || !(1..=256).contains(&value.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the caller supplies the live registrar and definition strings.
        let result = unsafe {
            services::with_borrowed_registry(registry, |registry| {
                super::crossing::register(
                    content,
                    registry,
                    id.str(),
                    name.str(),
                    graph_material.str(),
                    model_root.str(),
                )
            })
        };
        match result {
            Ok(()) => abi::code::OK,
            Err(RegistrationError::DuplicateId) => abi::code::DUPLICATE_ID,
            Err(_) => abi::code::INVALID_DEFINITION,
        }
    }))
    .unwrap_or(abi::code::INVALID_DEFINITION)
}

unsafe extern "C" fn events(
    world: abi::WorldRef,
    _: u64,
    events: *const abi::ContentEvent,
    count: usize,
) {
    if count == 0 || events.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return;
        };
        // SAFETY: the add-on forwards the host's slice and world during its content tick.
        unsafe {
            let events = std::slice::from_raw_parts(events, count);
            services::with_borrowed_world(world, |world| {
                crate::with_world(world, |kinetics| {
                    kinetics.rail_updates.observe(world, content, events);
                });
            })
        };
    }));
}

unsafe extern "C" fn use_item(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: all parameters are the add-on's unchanged, synchronous host callback borrows.
    unsafe {
        interaction::dispatch_borrowed_use(super::item::use_on_block, world, player, stack, context)
    }
}
