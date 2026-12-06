//! Convert loaded recipes into additional Create processing recipes.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:recipe_conversion";
pub const VERSION: u32 = 1;
pub const MAX_RECIPE_BYTES: usize = 64 * 1024;
pub const MAX_OUTPUTS: usize = 8;

pub type Callback = unsafe extern "C" fn(abi::Str, abi::Str, abi::Sink);
pub type Handler = fn(&str, &[u8]) -> Vec<Vec<u8>>;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Str, Callback) -> bool,
}

static HANDLER: OnceLock<Handler> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Converters(&'static Table);

pub fn require() -> Result<Converters, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Converters)
}

impl Converters {
    /// Register one converter per native package. It runs during recipe reload.
    pub fn register(self, id: &str, handler: Handler) -> bool {
        if !std::ptr::fn_addr_eq(*HANDLER.get_or_init(|| handler), handler) {
            return false;
        }
        // SAFETY: the ID is borrowed during registration and the trampoline is static.
        unsafe { (self.0.register)(abi::Str::from(id), convert) }
    }
}

unsafe extern "C" fn convert(path: abi::Str, source: abi::Str, sink: abi::Sink) {
    let Some(handler) = HANDLER.get() else { return };
    if source.len > MAX_RECIPE_BYTES {
        return;
    }
    // SAFETY: Create lends both inputs only for this synchronous call.
    let Ok(path) = std::str::from_utf8(unsafe { path.bytes() }) else {
        return;
    };
    // SAFETY: Create lends the source bytes for the duration of this call.
    let source = unsafe { source.bytes() };
    let Ok(recipes) = catch_unwind(AssertUnwindSafe(|| handler(path, source))) else {
        return;
    };
    if recipes.len() > MAX_OUTPUTS
        || recipes
            .iter()
            .any(|data| !(1..=MAX_RECIPE_BYTES).contains(&data.len()))
    {
        return;
    }
    for (index, recipe) in recipes.iter().enumerate() {
        // SAFETY: Create copies the borrowed output inside the callback.
        unsafe { (sink.put)(sink.ctx, index as u64, abi::Str::new(recipe)) };
    }
}
