//! Read-only, single-input external sequenced assembly steps. Create owns
//! the saved progress format and final result selection.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:sequenced_assembly";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Declare a namespaced external processor before recipe loading.
    pub declare: unsafe extern "C" fn(abi::Str) -> bool,
    /// Key 0: UTF-8 JSON containing recipe id, step index and parameters.
    /// Key 1 (finish only): one authoritative saved output stack (NBT).
    /// No inventory, machine or world writes. Only finish rolls final loot.
    pub query: unsafe extern "C" fn(abi::Str, abi::Str, bool, abi::Sink) -> bool,
}

#[derive(Clone, Copy)]
pub struct Assemblies(&'static Table);

pub fn require() -> Result<Assemblies, InterfaceUnavailable> {
    // SAFETY: immutable, versioned service table.
    unsafe { services::require(NAME, VERSION) }.map(Assemblies)
}

#[derive(Default)]
struct Output {
    metadata: Option<Vec<u8>>,
    stack: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, data: abi::Str) {
    // SAFETY: sink borrows a local collector during the call only.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let target = match key {
        0 => &mut out.metadata,
        1 => &mut out.stack,
        _ => {
            out.invalid = true;
            return;
        }
    };
    if target.is_some() || !(1..=abi::MAX_STACK_BYTES).contains(&data.len) {
        out.invalid = true;
        return;
    }
    *target = Some(unsafe { data.bytes() }.to_vec());
}

impl Assemblies {
    pub fn declare(self, processor: &str) -> bool {
        unsafe { (self.0.declare)(abi::Str::from(processor)) }
    }

    /// Query a matching stage, or propose its next result. This isolated
    /// recipe service may be called inside a transport proposal: it never
    /// acquires Create's kinetics lock or invokes another mod's callback.
    /// Compare metadata from the finish call to the reserved query before
    /// committing; the caller must still compare the full input preimage.
    pub fn query(
        self,
        processor: &str,
        input: &[u8],
        finish: bool,
    ) -> Option<(String, Option<Vec<u8>>)> {
        if !(1..=abi::MAX_STACK_BYTES).contains(&input.len()) {
            return None;
        }
        let mut out = Output::default();
        let sink = abi::Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        if !unsafe {
            (self.0.query)(
                abi::Str::from(processor),
                abi::Str::new(input),
                finish,
                sink,
            )
        } || out.invalid
            || out.stack.is_some() != finish
        {
            return None;
        }
        Some((String::from_utf8(out.metadata?).ok()?, out.stack))
    }
}
