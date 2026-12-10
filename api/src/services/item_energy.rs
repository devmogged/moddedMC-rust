//! Pure item FE capability shared by independently loaded mods. Each owner
//! publishes `<mod_id>:item_energy` version 1. Consumers opt into providers
//! loaded before them; this does not require a new host interface.
use crate::{InterfaceUnavailable, abi, services};

pub const VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Energy {
    pub stored: i32,
    pub capacity: i32,
    pub can_receive: bool,
    pub can_extract: bool,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub inspect: unsafe extern "C" fn(abi::Str, *mut Energy) -> bool,
    /// Returns accepted FE, or zero. For a non-simulated positive transfer,
    /// emit exactly one complete replacement stack at sink key zero. No
    /// world or inventory writes; the caller owns the guarded commit.
    pub transfer: unsafe extern "C" fn(abi::Str, i32, bool, bool, abi::Sink) -> i32,
}

#[derive(Clone, Copy)]
pub struct ItemEnergy(&'static Table);

pub fn require(provider: &'static str) -> Result<ItemEnergy, InterfaceUnavailable> {
    if !provider
        .strip_suffix(":item_energy")
        .is_some_and(|owner| !owner.is_empty() && !owner.contains(':'))
    {
        return Err(InterfaceUnavailable {
            name: provider,
            version: VERSION,
        });
    }
    // SAFETY: caller selects a provider advertising the documented v1 service.
    unsafe { services::require(provider, VERSION) }.map(ItemEnergy)
}

/// Resolve an optional item FE provider after mods have registered. The
/// canonical item namespace selects the service; no other owner is probed.
pub fn for_item(id: &str) -> Option<ItemEnergy> {
    let name = provider_name(id)?;
    // SAFETY: item_energy v1 uses Table for every canonical provider name.
    // The host owns immutable process-lifetime tables, and lookup checks size.
    let table =
        unsafe { crate::InterfacePrefix::<Table>::lookup(&name, VERSION, size_of::<Table>())? };
    Some(ItemEnergy(unsafe { &*table.ptr }))
}

fn provider_name(id: &str) -> Option<String> {
    super::item_provider_name(id, "item_energy")
}

#[derive(Default)]
struct Output {
    stack: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, data: abi::Str) {
    // SAFETY: callback runs synchronously with the caller's live output.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    if key != 0 || output.stack.is_some() || data.len == 0 || data.len > abi::MAX_STACK_BYTES {
        output.invalid = true;
        return;
    }
    output.stack = Some(unsafe { data.bytes() }.to_vec());
}

impl ItemEnergy {
    pub fn inspect(self, stack: &[u8]) -> Option<Energy> {
        if stack.is_empty() || stack.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        let mut energy = Energy::default();
        // SAFETY: inputs and output are borrowed for this call only.
        if unsafe { (self.0.inspect)(abi::Str::new(stack), &raw mut energy) }
            && (0..=energy.capacity).contains(&energy.stored)
        {
            Some(energy)
        } else {
            None
        }
    }

    /// Simulation returns accepted FE and no replacement. Real transfer
    /// returns a proposed complete stack only if positive FE was accepted.
    /// The caller must validate the replacement's identity and count, then
    /// compare the original stack before committing/debiting.
    pub fn transfer(
        self,
        stack: &[u8],
        amount: i32,
        receive: bool,
        simulate: bool,
    ) -> Option<(i32, Option<Vec<u8>>)> {
        let energy = self.inspect(stack)?;
        if amount <= 0 || (receive && !energy.can_receive) || (!receive && !energy.can_extract) {
            return Some((0, None));
        }
        let mut output = Output::default();
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        let moved =
            unsafe { (self.0.transfer)(abi::Str::new(stack), amount, receive, simulate, sink) };
        let available = if receive {
            energy.capacity - energy.stored
        } else {
            energy.stored
        };
        if output.invalid
            || !(0..=amount.min(available)).contains(&moved)
            || output.stack.is_some() != (moved > 0 && !simulate)
        {
            return None;
        }
        if let Some(after) = &output.stack {
            let expected = if receive {
                energy.stored + moved
            } else {
                energy.stored - moved
            };
            let next = self.inspect(after)?;
            if next.capacity != energy.capacity || next.stored != expected {
                return None;
            }
        }
        Some((moved, output.stack))
    }
}
