use std::panic::{AssertUnwindSafe, catch_unwind};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{
        self,
        create_doors::{Door, NAME, Table, VERSION},
    },
};

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register,
    events,
};

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: Create owns the immutable table for the lifetime of the process.
    unsafe { services.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn register(
    registry: abi::Reg,
    id: abi::Str,
    display_name: abi::Str,
    block_models: abi::Str,
    item_model: abi::Str,
    display_models: abi::Str,
    folding: bool,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, display_name, block_models, item_model, display_models]
                .iter()
                .any(|s| s.ptr.is_null() || !(1..=256).contains(&s.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the call borrows these strings and the add-on registrar synchronously.
        let result = unsafe {
            let door = Door {
                id: id.str(),
                display_name: display_name.str(),
                block_models: block_models.str(),
                item_model: item_model.str(),
                display_models: display_models.str(),
                folding,
            };
            services::with_borrowed_registry(registry, |registry| {
                super::sliding_door::register_addon(content, registry, &door)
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
    tick: u64,
    events: *const abi::ContentEvent,
    count: usize,
) {
    if events.is_null() && count != 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(states) = crate::states() else {
            return;
        };
        // SAFETY: the add-on forwards the host's borrowed world and event slice unchanged.
        unsafe {
            let events = if count == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(events, count)
            };
            services::with_borrowed_world(world, |world| {
                crate::with_world(world, |kinetics| {
                    for event in events {
                        kinetics.addon_doors.event(world, states, event, true);
                    }
                    kinetics.addon_doors.tick(world, tick);
                });
            });
        }
    }));
}
