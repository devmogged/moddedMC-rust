//! Released accumulator ThresholdSwitchObservable.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    services::{self, create_threshold_observables as observable},
};
use std::sync::OnceLock;

static OBSERVABLES: OnceLock<observable::Observables> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = OBSERVABLES.set(observable::require()?);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    OBSERVABLES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(reg, "createaddition:modular_accumulator", read, format)
}

fn current(ctx: &observable::Context) -> Option<i32> {
    if ctx.size < std::mem::size_of::<observable::Context>() {
        return None;
    }
    // SAFETY: the service lends this world for the duration of the callback.
    unsafe {
        services::with_borrowed_world(ctx.world, |world| {
            let snapshot = world.entity_snapshot(ctx.position)?;
            if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
                return None;
            }
            // The release reads the multiblock controller and truncates a float percentage.
            Some(
                crate::accumulator::display_energy(world, ctx.position)
                    .map_or(0, |(stored, capacity)| {
                        (stored as f32 / capacity as f32 * 100.0) as i32
                    }),
            )
        })
    }
    .flatten()
}

unsafe extern "C" fn read(
    context: *const observable::Context,
    out: *mut observable::Reading,
) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: the synchronous service supplies the context and writable result.
        let (Some(ctx), Some(out)) = (unsafe { context.as_ref() }, unsafe { out.as_mut() }) else {
            return false;
        };
        let Some(value) = current(ctx) else {
            return false;
        };
        *out = observable::Reading {
            min: 0,
            current: value,
            max: 100,
        };
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn format(
    context: *const observable::Context,
    value: i32,
    sink: abi::Sink,
) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: the context and sink are borrowed during this callback.
        let Some(ctx) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if current(ctx).is_none() {
            return false;
        }
        let text = format!("{value}%");
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::from(text.as_str())) };
        true
    })
    .unwrap_or(false)
}
