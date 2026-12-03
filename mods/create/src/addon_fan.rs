//! Registry of add-on fan processing types. Callbacks only query recipes.
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    fluid_world::{self, FluidWorld},
    services::{self, create_fan::*},
};

use crate::processing_recipes::Recipe as ProcessingRecipe;

#[derive(Clone, Copy)]
struct Provider {
    priority: i32,
    flags: u32,
    valid: Valid,
    recipe: Recipe,
}

static DECLARED: Mutex<BTreeMap<String, Provider>> = Mutex::new(BTreeMap::new());
static PROVIDERS: OnceLock<BTreeMap<String, Provider>> = OnceLock::new();
static FLUID_WORLD: OnceLock<FluidWorld> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare,
};

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable service table with process lifetime.
    unsafe { services.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = FLUID_WORLD.set(fluid_world::require()?);
    Ok(())
}

unsafe extern "C" fn declare(
    id: abi::Str,
    priority: i32,
    flags: u32,
    valid: Valid,
    recipe: Recipe,
) -> bool {
    std::panic::catch_unwind(|| {
        if id.len > 256 || flags & !(DOUBLE_TICK | RETRY_TRANSPORT) != 0 {
            return false;
        }
        // SAFETY: registration lends the identifier for this call.
        let Ok(id) = std::str::from_utf8(unsafe { id.bytes() }) else {
            return false;
        };
        let Some((namespace, path)) = id.split_once(':') else {
            return false;
        };
        if namespace.is_empty() || namespace == "create" || path.is_empty() {
            return false;
        }
        let mut providers = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if PROVIDERS.get().is_some() || providers.contains_key(id) {
            return false;
        }
        providers.insert(
            id.to_owned(),
            Provider {
                priority,
                flags,
                valid,
                recipe,
            },
        );
        true
    })
    .unwrap_or(false)
}

fn providers() -> &'static BTreeMap<String, Provider> {
    PROVIDERS.get_or_init(|| {
        DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    })
}

pub(crate) struct Catalyst {
    pub block: String,
    pub fluid: String,
}

impl Catalyst {
    pub(crate) fn at(world: World<'_>, pos: Pos, block: &str) -> Self {
        let fluid = FLUID_WORLD
            .get()
            .and_then(|api| api.inspect(world, pos))
            // A fluid recipe names the fluid's legacy block, not a block
            // carrying that fluid in its waterlogged property.
            .filter(|cell| cell.liquid_block && !cell.has_waterlogged_property)
            .and_then(|cell| cell.fluid)
            .unwrap_or_default();
        Self {
            block: block.to_owned(),
            fluid,
        }
    }
}

fn valid(provider: Provider, catalyst: &Catalyst) -> bool {
    // SAFETY: provider declared a process-lifetime function; block is borrowed.
    unsafe {
        (provider.valid)(
            abi::Str::from(catalyst.block.as_str()),
            abi::Str::from(catalyst.fluid.as_str()),
        )
    }
}

pub(crate) fn best(world: World<'_>, pos: Pos, block: &str) -> Option<(&'static str, i32)> {
    let providers = providers();
    if providers.is_empty() {
        return None;
    }
    let catalyst = Catalyst::at(world, pos, block);
    providers
        .iter()
        .filter(|(_, provider)| valid(**provider, &catalyst))
        .max_by_key(|(_, provider)| provider.priority)
        .map(|(id, provider)| (id.as_str(), provider.priority))
}

pub(crate) fn is_valid(id: &str, catalyst: &Catalyst) -> bool {
    providers()
        .get(id)
        .is_some_and(|provider| valid(*provider, catalyst))
}

pub(crate) fn flags(id: &str) -> u32 {
    providers().get(id).map_or(0, |provider| provider.flags)
}

#[derive(Default)]
struct Collected {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, bytes: abi::Str) {
    // SAFETY: ctx is the local collector and bytes are lent for this call.
    let out = unsafe { &mut *ctx.cast::<Collected>() };
    if key != 0 || out.bytes.is_some() || !(1..=abi::MAX_RESOURCE_BYTES).contains(&bytes.len) {
        out.invalid = true;
        return;
    }
    out.bytes = Some(unsafe { bytes.bytes() }.to_vec());
}

pub(crate) fn recipe(id: &str, catalyst: &Catalyst, item: &Value) -> Option<ProcessingRecipe> {
    let provider = providers().get(id)?;
    let input = fastnbt::to_bytes(item).ok()?;
    let mut out = Collected::default();
    let sink = abi::Sink {
        ctx: (&raw mut out).cast(),
        put: collect,
    };
    // SAFETY: all buffers and the sink remain valid for this synchronous call.
    unsafe {
        (provider.recipe)(
            abi::Str::from(catalyst.block.as_str()),
            abi::Str::from(catalyst.fluid.as_str()),
            abi::Str::new(&input),
            sink,
        )
    }
    .then_some(())?;
    if out.invalid {
        return None;
    }
    ProcessingRecipe::from_fan_results(&out.bytes?)
}
