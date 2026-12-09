//! Sequenced assembly steps whose machine evaluates the complete step recipe.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:assembly_recipes";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str) -> bool,
    pub query: unsafe extern "C" fn(abi::Str, abi::Str, abi::Sink) -> bool,
    pub advance: unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Sink) -> bool,
}

#[derive(Clone, Copy)]
pub struct Recipes(&'static Table);

pub fn require() -> Result<Recipes, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable table.
    unsafe { services::require(NAME, VERSION) }.map(Recipes)
}

#[derive(Default)]
struct Output {
    records: Vec<Vec<u8>>,
    bytes: usize,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, data: abi::Str) {
    // SAFETY: the sink borrows this collector and data for the duration of the call.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    if key != out.records.len() as u64
        || data.ptr.is_null()
        || !(1..=abi::MAX_STACK_BYTES.saturating_sub(out.bytes)).contains(&data.len)
    {
        out.invalid = true;
        return;
    }
    out.bytes += data.len;
    out.records.push(unsafe { data.bytes() }.to_vec());
}

impl Output {
    fn sink(&mut self) -> abi::Sink {
        abi::Sink { ctx: (std::ptr::from_mut(self)).cast(), put: collect }
    }
}

impl Recipes {
    /// Register a processor whose matcher checks the complete external step.
    pub fn declare(self, processor: &str) -> bool {
        // SAFETY: the processor ID is borrowed during the synchronous call.
        unsafe { (self.0.declare)(processor.into()) }
    }

    /// Return candidates in recipe order as JSON with `id`, `step`, `generation` and `recipe`.
    /// Check the recipe's ingredients and extra parameters in the machine before advancing.
    pub fn query(self, processor: &str, input: &[u8]) -> Option<Vec<String>> {
        let mut out = Output::default();
        // SAFETY: all strings and the collector are borrowed during the call.
        if !unsafe { (self.0.query)(processor.into(), abi::Str::new(input), out.sink()) } || out.invalid {
            return None;
        }
        out.records.into_iter().map(|bytes| String::from_utf8(bytes).ok()).collect()
    }

    /// Propose the chosen candidate's next stack. The caller commits its own exact item and
    /// fluid changes. A refreshed recipe set or a changed assembly stage requires a new query.
    pub fn advance(self, processor: &str, input: &[u8], candidate: &str) -> Option<Vec<u8>> {
        let mut out = Output::default();
        // SAFETY: all strings and the collector are borrowed during the call.
        if !unsafe {
            (self.0.advance)(processor.into(), abi::Str::new(input), candidate.into(), out.sink())
        } || out.invalid || out.records.len() != 1 {
            return None;
        }
        out.records.pop()
    }
}

#[cfg(test)]
mod tests {
    use super::Table;
    use std::mem::{offset_of, size_of};

    #[test]
    fn v1_layout() {
        let word = size_of::<usize>();
        assert_eq!(offset_of!(Table, size), 0);
        assert_eq!(offset_of!(Table, declare), word);
        assert_eq!(offset_of!(Table, query), 2 * word);
        assert_eq!(offset_of!(Table, advance), 3 * word);
        assert_eq!(size_of::<Table>(), 4 * word);
    }
}
