//! Simulate Create's item drain, including reloadable recipes and portable tanks.
use crate::{InterfaceUnavailable, abi, services, services::item_fluid::Fluid};
use std::ffi::c_void;

pub const NAME: &str = "create:item_emptying";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Return mB and emit the fluid id (0), optional component patch (1)
    /// and one replacement stack (2). Zero means no exchange.
    pub simulate: unsafe extern "C" fn(abi::Str, abi::Sink) -> u32,
}

#[derive(Clone, Copy)]
pub struct Emptying(&'static Table);

pub struct Emptied {
    pub fluid: Fluid,
    pub amount: u32,
    pub remainder: Vec<u8>,
}

pub fn require() -> Result<Emptying, InterfaceUnavailable> {
    // SAFETY: this is the immutable v1 table published by Create.
    unsafe { services::require(NAME, VERSION) }.map(Emptying)
}

#[derive(Default)]
struct Parts {
    fields: [Option<Vec<u8>>; 3],
    invalid: bool,
}

unsafe extern "C" fn collect(raw: *mut c_void, key: u64, bytes: abi::Str) {
    // SAFETY: simulate lends the output for the duration of the call.
    let out = unsafe { &mut *raw.cast::<Parts>() };
    let limit = if key == 0 { 1024 } else { abi::MAX_STACK_BYTES };
    if key > 2
        || bytes.len == 0
        || bytes.len > limit
        || bytes.ptr.is_null()
        || out.fields[key as usize].is_some()
    {
        out.invalid = true;
        return;
    }
    // SAFETY: the provider lends the field until this callback returns.
    out.fields[key as usize] = Some(unsafe { bytes.bytes() }.to_vec());
}

impl Emptying {
    /// Query one unit of a saved stack. The caller owns the proposed remainder
    /// and must commit it together with the input debit and fluid credit.
    pub fn simulate(self, stack: &[u8]) -> Option<Emptied> {
        if stack.is_empty() || stack.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        let mut out = Parts::default();
        let sink = abi::Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        // SAFETY: the provider borrows both arguments only for this call.
        let amount = unsafe { (self.0.simulate)(abi::Str::new(stack), sink) };
        let [id, patch, remainder] = out.fields;
        let id = String::from_utf8(id?).ok()?;
        if out.invalid || amount == 0 || !id.contains(':') {
            return None;
        }
        Some(Emptied {
            fluid: Fluid {
                id,
                components: patch.unwrap_or_default(),
            },
            amount,
            remainder: remainder?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    unsafe extern "C" fn offer(input: abi::Str, sink: abi::Sink) -> u32 {
        // SAFETY: the test offers borrowed bytes through the caller's live sink.
        unsafe {
            (sink.put)(sink.ctx, 0, "test:fluid".into());
            if input.len != 1 {
                (sink.put)(sink.ctx, 2, input);
            }
            if input.len == 3 {
                (sink.put)(sink.ctx, 0, "test:other".into());
            }
        }
        10
    }

    #[test]
    fn v1_rejects_incomplete_or_duplicate_outputs() {
        assert_eq!(offset_of!(Table, simulate), size_of::<usize>());
        assert_eq!(size_of::<Table>(), 2 * size_of::<usize>());
        let service = Emptying(&Table {
            size: size_of::<Table>(),
            simulate: offer,
        });
        assert!(service.simulate(b"a").is_none());
        assert!(service.simulate(b"abc").is_none());
        let valid = service.simulate(b"ab").unwrap();
        assert_eq!(valid.fluid.id, "test:fluid");
        assert_eq!(valid.amount, 10);
        assert_eq!(valid.remainder, b"ab");
    }
}
