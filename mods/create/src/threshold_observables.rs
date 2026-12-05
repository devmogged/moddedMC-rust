//! Owner-dispatched scalar targets for Threshold Switches and Fill Level displays.
use std::{
    collections::HashMap,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_threshold_observables as api},
};

#[derive(Clone, Copy)]
pub(crate) struct Provider {
    read: api::Read,
    format: api::Format,
}

static PROVIDERS: LazyLock<Mutex<HashMap<String, Provider>>> = LazyLock::new(Mutex::default);
static TABLE: api::Table = api::Table {
    size: std::mem::size_of::<api::Table>(),
    register,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable service table has process lifetime.
    unsafe { services.publish(registry, api::NAME, api::VERSION, (&raw const TABLE).cast()) }
}

fn insert(block: &str, provider: Provider) -> i32 {
    if !crate::display_link::valid_resource_id(block) {
        return abi::code::INVALID_DEFINITION;
    }
    let mut providers = PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if providers.contains_key(block) {
        return abi::code::DUPLICATE_ID;
    }
    if providers.len() >= 64 {
        return abi::code::INVALID_DEFINITION;
    }
    providers.insert(block.to_owned(), provider);
    abi::code::OK
}

unsafe extern "C" fn register(
    registration: abi::Reg,
    block: abi::Str,
    read: api::Read,
    format: api::Format,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if registration.is_null() || block.len > 256 {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the block identifier is borrowed for the registration call.
        insert(unsafe { block.str() }, Provider { read, format })
    }))
    .unwrap_or(abi::code::PANICKED)
}

#[cfg(test)]
fn by_block(block: &str) -> Option<Provider> {
    PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(block)
        .copied()
}

pub(crate) fn provider(state: u32) -> Option<Provider> {
    let providers = PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if providers.is_empty() {
        return None;
    }
    let description = crate::CONTENT.get()?.describe_state(state)?;
    providers.get(description.split('[').next()?).copied()
}

fn context(world: World<'_>, position: Pos, state: u32) -> Option<api::Context> {
    let snapshot = world.entity_snapshot(position)?;
    (snapshot.state == state).then_some(api::Context {
        size: std::mem::size_of::<api::Context>(),
        world: world.as_raw(),
        position,
        state,
        incarnation: snapshot.incarnation,
    })
}

fn validate(mut reading: api::Reading) -> Option<api::Reading> {
    if reading.min >= reading.max {
        return None;
    }
    reading.current = reading.current.clamp(reading.min, reading.max);
    Some(reading)
}

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, value: abi::Str) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || key != 0 || value.len > 128 {
            return;
        }
        // SAFETY: both sink and bytes are borrowed for this synchronous callback.
        let output = unsafe { &mut *ctx.cast::<Option<String>>() };
        let text = unsafe { value.str() };
        if !text.is_empty() && !text.chars().any(char::is_control) {
            *output = Some(text.to_owned());
        }
    }));
}

impl Provider {
    pub(crate) fn read(self, world: World<'_>, pos: Pos, state: u32) -> Option<api::Reading> {
        let context = context(world, pos, state)?;
        let mut reading = api::Reading::default();
        // SAFETY: context and output remain valid during the callback.
        if !unsafe { (self.read)(&context, &mut reading) } {
            return None;
        }
        validate(reading)
    }

    pub(crate) fn format(
        self,
        world: World<'_>,
        pos: Pos,
        state: u32,
        value: i32,
    ) -> Option<String> {
        let context = context(world, pos, state)?;
        let mut output = None;
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        // SAFETY: the context and sink remain live through the callback.
        if !unsafe { (self.format)(&context, value, sink) } {
            return None;
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn read(_: *const api::Context, _: *mut api::Reading) -> bool {
        false
    }
    unsafe extern "C" fn format(_: *const api::Context, _: i32, _: abi::Sink) -> bool {
        false
    }

    #[test]
    fn one_provider_per_block_and_signed_range_validation() {
        let provider = Provider { read, format };
        assert_eq!(insert("test:threshold_scalar", provider), abi::code::OK);
        assert_eq!(
            insert("test:threshold_scalar", provider),
            abi::code::DUPLICATE_ID
        );
        assert_eq!(insert("invalid", provider), abi::code::INVALID_DEFINITION);
        assert!(by_block("test:threshold_scalar").is_some());
        assert!(by_block("test:other_scalar").is_none());
        assert_eq!(
            validate(api::Reading {
                min: -64,
                current: -100,
                max: 200
            })
            .unwrap()
            .current,
            -64
        );
        assert_eq!(
            validate(api::Reading {
                min: 0,
                current: 101,
                max: 100
            })
            .unwrap()
            .current,
            100
        );
        assert!(
            validate(api::Reading {
                min: 2,
                current: 1,
                max: 1
            })
            .is_none()
        );
    }

    #[test]
    fn copies_only_valid_single_value() {
        let mut output: Option<String> = None;
        let ctx = (&raw mut output).cast();
        // SAFETY: the sink context and all strings are live for these calls.
        unsafe {
            collect(ctx, 1, abi::Str::from("ignored"));
            collect(ctx, 0, abi::Str::from("bad\nvalue"));
            assert_eq!(output, None);
            collect(ctx, 0, abi::Str::from("-25%"));
        }
        assert_eq!(output.as_deref(), Some("-25%"));
    }
}
