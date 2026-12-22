//! External assembly step lookup. No access to live kinetics or transport.
use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{self, create_assembly::*},
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

static TYPES: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
static TABLE: TableWithEmptyCompletion = TableWithEmptyCompletion {
    base: Table {
        size: std::mem::size_of::<TableWithEmptyCompletion>(),
        declare,
        query,
    },
    declare_empty_completion,
};

pub(crate) fn declared(kind: &str) -> bool {
    TYPES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|types| types.contains_key(kind))
}

pub(crate) fn accepts_empty_completion(kind: &str) -> bool {
    TYPES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|types| types.get(kind).copied())
        .unwrap_or(false)
}

unsafe extern "C" fn declare(kind: abi::Str) -> bool {
    register_kind(kind, false)
}

unsafe extern "C" fn declare_empty_completion(kind: abi::Str) -> bool {
    register_kind(kind, true)
}

fn register_kind(kind: abi::Str, empty: bool) -> bool {
    std::panic::catch_unwind(|| {
        if !(1..=256).contains(&kind.len) {
            return false;
        }
        let kind = unsafe { kind.str() };
        let Some((owner, path)) = kind.split_once(':') else {
            return false;
        };
        if owner.is_empty()
            || owner == "create"
            || owner == "minecraft"
            || path.is_empty()
            || path.contains(':')
        {
            return false;
        }
        TYPES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .entry(kind.into())
            .and_modify(|enabled| *enabled |= empty)
            .or_insert(empty);
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn query(kind: abi::Str, input: abi::Str, finish: bool, sink: abi::Sink) -> bool {
    std::panic::catch_unwind(|| {
        if !(1..=256).contains(&kind.len) || !(1..=abi::MAX_STACK_BYTES).contains(&input.len) {
            return false;
        }
        let kind = unsafe { kind.str() };
        let Some((metadata, output)) = (|| {
            let input = fastnbt::from_bytes(unsafe { input.bytes() }).ok()?;
            let book = crate::processing_recipes::current()?;
            book.external_assembly(&input, kind, finish)
        })() else {
            return false;
        };
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(metadata.as_bytes())) };
        if let Some(output) = output {
            unsafe { (sink.put)(sink.ctx, 1, abi::Str::new(&output)) };
        } else if finish {
            // A successful lookup intentionally produced no item. A failed
            // lookup returns false before publishing metadata or this marker.
            // SAFETY: the caller lends the sink; the empty slice is valid for this call.
            unsafe { (sink.put)(sink.ctx, EMPTY_COMPLETION_KEY, abi::Str::new(&[])) };
        }
        true
    })
    .unwrap_or(false)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}
