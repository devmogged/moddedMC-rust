//! Independent consumer of the public schedule-condition ABI.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, abi,
    services::create_schedule_conditions::{self, Context, INVALID, READY, WAITING},
};

static RELEASED: AtomicBool = AtomicBool::new(false);
static FIRST_LOADED: AtomicBool = AtomicBool::new(true);

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        create_schedule_conditions::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let conditions = create_schedule_conditions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        if !conditions.register(
            "schedule_probe:energy",
            "Energy Probe",
            "createaddition:item/capacitor",
            "3456",
            validate,
            evaluate,
        ) {
            return Err(RegistrationError::InvalidDefinition);
        }
        registry.add_command(
            "schedule_probe_release",
            "Release waiting test condition",
            0,
        )
    }

    fn command(&self, _tag: u64, _command: Command<'_>) -> i32 {
        RELEASED.store(true, Ordering::Relaxed);
        moddedmc_api::info("schedule probe released");
        1
    }
}

unsafe extern "C" fn validate(settings: abi::Str) -> bool {
    // SAFETY: Create lends the string only for the callback.
    unsafe { settings.str() }
        .parse::<i64>()
        .is_ok_and(|n| n > 0)
}

unsafe extern "C" fn evaluate(context: *const Context, sink: abi::Sink) -> u8 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the service v1 lends the context and its contents.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return INVALID;
        };
        if context.size < std::mem::size_of::<Context>() {
            return INVALID;
        }
        // SAFETY: settings and the energy slice remain live during evaluation.
        let Ok(expected) = (unsafe { context.settings.str() }).parse::<i64>() else {
            return INVALID;
        };
        let energy = unsafe { std::slice::from_raw_parts(context.energy, context.carriage_count) };
        let saved = unsafe { context.saved.str() };
        if energy.is_empty() {
            return WAITING;
        }
        let stored = energy.iter().sum::<i64>();
        if FIRST_LOADED.swap(false, Ordering::Relaxed) {
            moddedmc_api::info(&format!(
                "schedule probe settings={expected} carriages={energy:?} saved={saved:?}"
            ));
        }
        let snapshot = stored.to_string();
        let status = format!("Probe {stored} FE in {} carriage(s)", energy.len());
        // SAFETY: Create copies these strings before the callback returns.
        unsafe {
            (sink.put)(sink.ctx, 0, snapshot.as_str().into());
            (sink.put)(sink.ctx, 1, status.as_str().into());
        }
        if stored == expected && RELEASED.load(Ordering::Relaxed) {
            READY
        } else {
            WAITING
        }
    }))
    .unwrap_or(INVALID)
}

moddedmc_api::export_mod!(Fixture, id = "schedule_probe");
