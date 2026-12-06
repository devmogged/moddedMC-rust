use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{self, create_recipe_conversion::*},
};

static DECLARED: Mutex<BTreeMap<String, Callback>> = Mutex::new(BTreeMap::new());
static CONVERTERS: OnceLock<Vec<Callback>> = OnceLock::new();

static TABLE: Table = Table {
    size: size_of::<Table>(),
    register,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable table is live for the lifetime of the process.
    unsafe { services.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn register(id: abi::Str, callback: Callback) -> bool {
    if !(1..=256).contains(&id.len) {
        return false;
    }
    // SAFETY: the caller lends the name during this call.
    let Ok(id) = std::str::from_utf8(unsafe { id.bytes() }) else {
        return false;
    };
    if id.split_once(':').is_none_or(|(namespace, path)| {
        namespace.is_empty() || namespace == "create" || path.is_empty()
    }) {
        return false;
    }
    let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
    if CONVERTERS.get().is_some() {
        return false;
    }
    match declared.entry(id.to_owned()) {
        Entry::Vacant(entry) => {
            entry.insert(callback);
            true
        }
        Entry::Occupied(entry) => std::ptr::fn_addr_eq(*entry.get(), callback),
    }
}

#[derive(Default)]
struct Output {
    recipes: Vec<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, index: u64, bytes: abi::Str) {
    // SAFETY: ctx points to a local collector borrowed for this converter call.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    if output.recipes.len() == MAX_OUTPUTS
        || index != output.recipes.len() as u64
        || !(1..=MAX_RECIPE_BYTES).contains(&bytes.len)
    {
        output.invalid = true;
        return;
    }
    // SAFETY: the converter lends the output bytes during this call.
    output.recipes.push(unsafe { bytes.bytes() }.to_vec());
}

pub(crate) fn recipes(path: &str, source: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let converters = CONVERTERS.get_or_init(|| {
        DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .copied()
            .collect()
    });
    converters
        .iter()
        .filter_map(move |converter| {
            let mut output = Output::default();
            let sink = abi::Sink {
                ctx: (&raw mut output).cast(),
                put: collect,
            };
            // SAFETY: the registered C callback has borrowed inputs and copies into the sink synchronously.
            unsafe { converter(abi::Str::from(path), abi::Str::new(source), sink) };
            (!output.invalid).then_some(output.recipes)
        })
        .flatten()
}
