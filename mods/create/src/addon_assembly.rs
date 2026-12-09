//! External assembly step lookup. No access to live kinetics or transport.
use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{self, create_assembly::*, create_assembly_recipes as recipes},
};
use std::{
    collections::HashSet,
    sync::{Mutex, PoisonError},
};

static TYPES: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static RECIPE_TYPES: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare,
    query,
};
static RECIPES: recipes::Table = recipes::Table {
    size: size_of::<recipes::Table>(),
    declare: declare_recipe,
    query: query_recipes,
    advance: advance_recipe,
};

pub(crate) fn declared(kind: &str) -> bool {
    declared_in(&TYPES, kind)
}

pub(crate) fn declared_recipe(kind: &str) -> bool {
    declared_in(&RECIPE_TYPES, kind)
}

fn declared_in(registry: &Mutex<Option<HashSet<String>>>, kind: &str) -> bool {
    registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|types| types.contains(kind))
}

unsafe extern "C" fn declare(kind: abi::Str) -> bool {
    register(kind, &TYPES)
}

unsafe extern "C" fn declare_recipe(kind: abi::Str) -> bool {
    register(kind, &RECIPE_TYPES)
}

fn register(kind: abi::Str, types: &Mutex<Option<HashSet<String>>>) -> bool {
    std::panic::catch_unwind(|| {
        if kind.ptr.is_null() || !(1..=256).contains(&kind.len) {
            return false;
        }
        // SAFETY: an ABI caller lends this bounded processor ID during registration.
        let Ok(kind) = std::str::from_utf8(unsafe { kind.bytes() }) else { return false };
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
        types
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashSet::new)
            .insert(kind.into());
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn query_recipes(kind: abi::Str, input: abi::Str, sink: abi::Sink) -> bool {
    std::panic::catch_unwind(|| {
        let Some((kind, input)) = (unsafe { recipe_input(kind, input) }) else { return false };
        let Some((generation, book)) = crate::processing_recipes::current_with_generation() else { return false };
        let mut bytes = 0;
        for (index, candidate) in book.external_recipe_candidates(&input, kind, generation).enumerate() {
            bytes += candidate.len();
            if bytes > abi::MAX_STACK_BYTES {
                return false;
            }
            // SAFETY: the sink copies the record during the call.
            unsafe { (sink.put)(sink.ctx, index as u64, abi::Str::new(candidate.as_bytes())) };
        }
        true
    }).unwrap_or(false)
}

unsafe extern "C" fn advance_recipe(
    kind: abi::Str,
    input: abi::Str,
    candidate: abi::Str,
    sink: abi::Sink,
) -> bool {
    std::panic::catch_unwind(|| {
        let Some((kind, input)) = (unsafe { recipe_input(kind, input) }) else { return false };
        if candidate.ptr.is_null() || !(1..=abi::MAX_STACK_BYTES).contains(&candidate.len) {
            return false;
        }
        // SAFETY: the ABI caller lends this bounded candidate only during the call.
        let Ok(candidate) = std::str::from_utf8(unsafe { candidate.bytes() }) else { return false };
        let Some((generation, book)) = crate::processing_recipes::current_with_generation() else { return false };
        let Some(output) = book.external_recipe_result(&input, kind, generation, candidate) else { return false };
        // SAFETY: the sink copies the output stack during the call.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&output)) };
        true
    }).unwrap_or(false)
}

unsafe fn recipe_input<'a>(kind: abi::Str, input: abi::Str) -> Option<(&'a str, fastnbt::Value)> {
    if kind.ptr.is_null() || input.ptr.is_null()
        || !(1..=256).contains(&kind.len)
        || !(1..=abi::MAX_STACK_BYTES).contains(&input.len)
    {
        return None;
    }
    // SAFETY: the caller lends both bounded buffers for the duration of the lookup.
    let (kind, input) = unsafe { (kind.bytes(), input.bytes()) };
    Some((std::str::from_utf8(kind).ok()?, fastnbt::from_bytes(input).ok()?))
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
        }
        true
    })
    .unwrap_or(false)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: both immutable tables live for the process lifetime.
    unsafe {
        host.publish(reg, NAME, VERSION, (&raw const TABLE).cast())?;
        host.publish(reg, recipes::NAME, recipes::VERSION, (&raw const RECIPES).cast())
    }
}
