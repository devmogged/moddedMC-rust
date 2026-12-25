//! Read-only, single-input external sequenced assembly steps. Create owns
//! the saved progress format and final result selection.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:sequenced_assembly";
pub const VERSION: u32 = 1;
pub const EMPTY_COMPLETION_KEY: u64 = 2;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Declare a namespaced external processor before recipe loading.
    pub declare: unsafe extern "C" fn(abi::Str) -> bool,
    /// Key 0: UTF-8 JSON containing recipe id, step index and parameters.
    /// Key 1 (finish only): one authoritative saved output stack (NBT).
    /// On an extended table and only for an opted-in processor, key 2
    /// (finish only, zero bytes) means success without a product.
    /// No inventory, machine or world writes. Only finish rolls final loot.
    pub query: unsafe extern "C" fn(abi::Str, abi::Str, bool, abi::Sink) -> bool,
}

/// Optional tail of the original service. Old modules only see `base`.
#[repr(C)]
pub struct TableWithEmptyCompletion {
    pub base: Table,
    /// Declare a processor that can commit a successful zero-product finish.
    pub declare_empty_completion: unsafe extern "C" fn(abi::Str) -> bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Completion {
    Product(Vec<u8>),
    Empty,
}

impl Completion {
    pub fn outputs(self) -> Vec<Vec<u8>> {
        match self {
            Self::Product(stack) => vec![stack],
            Self::Empty => Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Assemblies {
    base: &'static Table,
    extended: Option<&'static TableWithEmptyCompletion>,
}

pub fn require() -> Result<Assemblies, InterfaceUnavailable> {
    // SAFETY: both tables start with the registered immutable v1 prefix;
    // the typed lookup checks the full requested size, including the tail.
    unsafe {
        Ok(Assemblies {
            base: services::require(NAME, VERSION)?,
            extended: services::require(NAME, VERSION).ok(),
        })
    }
}

#[derive(Default)]
struct Output {
    metadata: Option<Vec<u8>>,
    stack: Option<Vec<u8>>,
    empty: bool,
    invalid: bool,
}

impl Output {
    fn completion(self, supports_empty: bool) -> Option<(String, Completion)> {
        if self.invalid {
            return None;
        }
        let completion = match (self.stack, self.empty) {
            (Some(stack), false) => Completion::Product(stack),
            (None, true) if supports_empty => Completion::Empty,
            _ => return None,
        };
        Some((String::from_utf8(self.metadata?).ok()?, completion))
    }
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, data: abi::Str) {
    // SAFETY: sink borrows a local collector during the call only.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let target = match key {
        0 => &mut out.metadata,
        1 => &mut out.stack,
        EMPTY_COMPLETION_KEY if !out.empty && data.len == 0 => {
            out.empty = true;
            return;
        }
        _ => {
            out.invalid = true;
            return;
        }
    };
    if target.is_some() || !(1..=abi::MAX_STACK_BYTES).contains(&data.len) {
        out.invalid = true;
        return;
    }
    // SAFETY: a valid service lends the bounded nonempty slice while collecting.
    *target = Some(unsafe { data.bytes() }.to_vec());
}

impl Assemblies {
    /// Register a product-only consumer with the original contract.
    pub fn declare(self, processor: &str) -> bool {
        // SAFETY: the processor string is borrowed for the call.
        unsafe { (self.base.declare)(abi::Str::from(processor)) }
    }

    /// Negotiate empty terminal outcomes, or retain the original product-only
    /// declaration on older Create builds.
    pub fn declare_with_empty_completion(self, processor: &str) -> bool {
        // SAFETY: lookup checked the extension's size; processor is borrowed.
        self.extended.map_or_else(
            || self.declare(processor),
            |table| unsafe { (table.declare_empty_completion)(abi::Str::from(processor)) },
        )
    }

    fn call(self, processor: &str, input: &[u8], finish: bool) -> Option<Output> {
        if !(1..=abi::MAX_STACK_BYTES).contains(&input.len()) {
            return None;
        }
        let mut out = Output::default();
        let sink = abi::Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        // SAFETY: the input, processor ID and sink remain live for the call.
        let accepted = unsafe {
            (self.base.query)(
                abi::Str::from(processor),
                abi::Str::new(input),
                finish,
                sink,
            )
        };
        (accepted && !out.invalid).then_some(out)
    }

    /// Original product-only query, kept for callers that cannot consume a
    /// workpiece without receiving a resulting stack.
    pub fn query(
        self,
        processor: &str,
        input: &[u8],
        finish: bool,
    ) -> Option<(String, Option<Vec<u8>>)> {
        let out = self.call(processor, input, finish)?;
        if out.empty || out.stack.is_some() != finish {
            return None;
        }
        Some((String::from_utf8(out.metadata?).ok()?, out.stack))
    }

    /// Propose a matched stage's output. A successful empty acknowledgement
    /// is distinct from a refused or malformed query. Compare the metadata
    /// and actual input preimage before paying the proposal.
    pub fn finish(self, processor: &str, input: &[u8]) -> Option<(String, Completion)> {
        self.call(processor, input, true)?
            .completion(self.extended.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_completion_requires_explicit_negotiated_acknowledgement() {
        let fields = |stack, empty, invalid| Output {
            metadata: Some(b"stage".to_vec()),
            stack,
            empty,
            invalid,
        };
        assert_eq!(
            fields(Some(vec![1]), false, false).completion(false),
            Some(("stage".into(), Completion::Product(vec![1])))
        );
        assert_eq!(fields(None, false, false).completion(true), None);
        assert_eq!(fields(None, true, false).completion(false), None);
        assert_eq!(
            fields(None, true, false).completion(true),
            Some(("stage".into(), Completion::Empty))
        );
        assert_eq!(fields(Some(vec![1]), true, false).completion(true), None);
        assert_eq!(fields(None, true, true).completion(true), None);
    }

    #[test]
    fn duplicate_or_payload_bearing_empty_signal_is_rejected() {
        let mut out = Output::default();
        let ctx = (&raw mut out).cast();
        // SAFETY: these collectors borrow the live local and valid byte slices.
        unsafe {
            collect(ctx, EMPTY_COMPLETION_KEY, abi::Str::new(&[]));
            collect(ctx, EMPTY_COMPLETION_KEY, abi::Str::new(&[]));
        }
        assert!(out.empty && out.invalid);
        let mut out = Output::default();
        // SAFETY: same collector and live local, with deliberately invalid payload length.
        unsafe {
            collect(
                (&raw mut out).cast(),
                EMPTY_COMPLETION_KEY,
                abi::Str::new(&[1]),
            );
        }
        assert!(!out.empty && out.invalid);
    }
}
