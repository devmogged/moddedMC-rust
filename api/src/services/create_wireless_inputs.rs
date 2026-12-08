//! Read-only Create Linked Controller decoding and moving-receiver observations.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:wireless_inputs";
pub const VERSION: u32 = 1;
pub const CHANNELS: usize = 6;
pub const SAMPLES: usize = CHANNELS * 2;
const MAX_ID: usize = 256;
pub const MAX_BINDINGS_BYTES: usize = 1 + SAMPLES * (6 + MAX_ID);

/// Canonical comparison key, independent of Create's private Rust layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrequencySample {
    pub item: Option<String>,
    /// -1 denotes no dye; otherwise preserve the exact integer used by Create.
    pub dye: i32,
}

fn valid_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    let base = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    id.len() <= MAX_ID
        && !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(base)
        && path.bytes().all(|b| base(b) || b == b'/')
}

/// Wire v1: version byte, twelve (u16 LE item length, i32 LE dye, UTF-8 item ID)
/// records. A zero-length ID denotes an empty frequency. Channel order is
/// forward, backward, left, right, jump, sneak, two ordered samples each.
pub fn encode(samples: &[FrequencySample; SAMPLES]) -> Option<Vec<u8>> {
    let mut bytes = vec![1];
    for sample in samples {
        if sample.item.as_deref().is_some_and(|id| !valid_id(id)) {
            return None;
        }
        let id = sample.item.as_deref().unwrap_or_default().as_bytes();
        bytes.extend_from_slice(&(id.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&sample.dye.to_le_bytes());
        bytes.extend_from_slice(id);
    }
    Some(bytes)
}

pub fn decode(bytes: &[u8]) -> Option<[FrequencySample; SAMPLES]> {
    if bytes.len() > MAX_BINDINGS_BYTES {
        return None;
    }
    let mut input = bytes.strip_prefix(&[1])?;
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let len = u16::from_le_bytes(input.get(..2)?.try_into().ok()?) as usize;
        let dye = i32::from_le_bytes(input.get(2..6)?.try_into().ok()?);
        input = input.get(6..)?;
        let item = std::str::from_utf8(input.get(..len)?).ok()?;
        input = input.get(len..)?;
        if !item.is_empty() && !valid_id(item) {
            return None;
        }
        samples.push(FrequencySample {
            item: (!item.is_empty()).then(|| item.to_owned()),
            dye,
        });
    }
    if !input.is_empty() {
        return None;
    }
    samples.try_into().ok()
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Decode a complete genuine controller stack. Exactly one key-0 sink
    /// value contains the canonical bindings; no inventory writes.
    pub controller: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
    /// Observe six channels at one actor position. No network or world writes.
    pub strengths: unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, *mut u8, usize) -> bool,
}

#[derive(Clone, Copy)]
pub struct WirelessInputs(&'static Table);

pub fn require() -> Result<WirelessInputs, InterfaceUnavailable> {
    // SAFETY: immutable, versioned C service table.
    unsafe { services::require(NAME, VERSION) }.map(WirelessInputs)
}

#[derive(Default)]
struct Output {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, data: abi::Str) {
    // SAFETY: the collector is borrowed for this synchronous service call.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    if key != 0
        || out.bytes.is_some()
        || data.ptr.is_null()
        || !(1..=MAX_BINDINGS_BYTES).contains(&data.len)
    {
        out.invalid = true;
        return;
    }
    // SAFETY: provider lends the bytes until put returns.
    out.bytes = Some(unsafe { data.bytes() }.to_vec());
}

impl WirelessInputs {
    pub fn controller(self, stack: &[u8]) -> Option<Vec<u8>> {
        if !(1..=abi::MAX_STACK_BYTES).contains(&stack.len()) {
            return None;
        }
        let mut out = Output::default();
        let sink = abi::Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        // SAFETY: stack and collector are borrowed for this call only.
        if !unsafe { (self.0.controller)(abi::Str::new(stack), sink) } || out.invalid {
            return None;
        }
        let bytes = out.bytes?;
        decode(&bytes)?;
        Some(bytes)
    }

    pub fn strengths(self, world: World<'_>, pos: Pos, bindings: &[u8]) -> Option<[u8; CHANNELS]> {
        if !(1..=MAX_BINDINGS_BYTES).contains(&bindings.len()) {
            return None;
        }
        let mut out = [0; CHANNELS];
        // SAFETY: live world and both byte slices are borrowed synchronously.
        let ok = unsafe {
            (self.0.strengths)(
                world.raw(),
                pos,
                abi::Str::new(bindings),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        (ok && out.iter().all(|&strength| strength <= 15)).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_preserves_order_empty_samples_and_exact_dye() {
        let samples = std::array::from_fn(|i| FrequencySample {
            item: (i != 0).then(|| format!("example:item_{i}")),
            dye: if i == 0 { -1 } else { i as i32 * 100 },
        });
        let bytes = encode(&samples).unwrap();
        assert_eq!(decode(&bytes), Some(samples));
        assert!(decode(&bytes[..bytes.len() - 1]).is_none());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode(&trailing).is_none());
        let mut wrong_version = bytes;
        wrong_version[0] = 2;
        assert!(decode(&wrong_version).is_none());
    }

    #[test]
    fn wire_rejects_non_resource_ids() {
        let samples = std::array::from_fn(|_| FrequencySample {
            item: Some("invalid:Uppercase".into()),
            dye: -1,
        });
        assert!(encode(&samples).is_none());
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn layout() {
        assert_eq!(std::mem::size_of::<Table>(), 24);
        assert_eq!(std::mem::offset_of!(Table, controller), 8);
        assert_eq!(std::mem::offset_of!(Table, strengths), 16);
    }
}
