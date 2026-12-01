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
    let (owner, path) = id.split_once(':')?;
    if owner.is_empty()
        || path.is_empty()
        || owner == "minecraft"
        || !owner.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
        || !path.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'/')
        })
    {
        return None;
    }
    Some(format!("{owner}:item_energy"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_provider_is_derived_from_the_canonical_namespace() {
        assert_eq!(
            provider_name("refinedstorage:wireless_grid").as_deref(),
            Some("refinedstorage:item_energy")
        );
        assert_eq!(
            provider_name("another-mod:tools/battery").as_deref(),
            Some("another-mod:item_energy")
        );
        for id in [
            "minecraft:stick",
            ":battery",
            "MOD:battery",
            "mod:",
            "mod:a:b",
        ] {
            assert_eq!(provider_name(id), None);
        }
    }

    unsafe extern "C" fn inspect(stack: abi::Str, out: *mut Energy) -> bool {
        let [stored] = (unsafe { stack.bytes() }) else {
            return false;
        };
        unsafe {
            out.write(Energy {
                stored: i32::from(*stored),
                capacity: 100,
                can_receive: true,
                can_extract: true,
            })
        };
        true
    }
    unsafe extern "C" fn transfer(
        stack: abi::Str,
        amount: i32,
        receive: bool,
        simulate: bool,
        sink: abi::Sink,
    ) -> i32 {
        let stored = i32::from(unsafe { stack.bytes() }[0]);
        let accepted = amount
            .min(if receive { 100 - stored } else { stored })
            .min(10);
        if accepted > 0 && !simulate {
            let replacement = [if receive {
                stored + accepted
            } else {
                stored - accepted
            } as u8];
            unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&replacement)) };
        }
        accepted
    }
    static TABLE: Table = Table {
        size: size_of::<Table>(),
        inspect,
        transfer,
    };

    #[test]
    fn pure_proposals_and_simulation() {
        let service = ItemEnergy(&TABLE);
        let stack = [95];
        assert_eq!(service.inspect(&stack).unwrap().stored, 95);
        assert_eq!(service.transfer(&stack, 20, true, true), Some((5, None)));
        assert_eq!(
            service.transfer(&stack, 20, true, false),
            Some((5, Some(vec![100])))
        );
        assert_eq!(
            service.transfer(&stack, 20, false, false),
            Some((10, Some(vec![85])))
        );
        assert_eq!(stack, [95]);
        assert_eq!(service.transfer(&[100], 20, true, false), Some((0, None)));
        assert_eq!(service.inspect(&[101]), None);
        assert_eq!(service.inspect(&[]), None);
        assert!(require("create:kinetics").is_err());
    }

    unsafe extern "C" fn bad_transfer(
        _: abi::Str,
        _: i32,
        _: bool,
        _: bool,
        sink: abi::Sink,
    ) -> i32 {
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&[99])) };
        10
    }
    static BAD: Table = Table {
        size: size_of::<Table>(),
        inspect,
        transfer: bad_transfer,
    };
    #[test]
    fn rejects_inconsistent_provider_proposals() {
        let service = ItemEnergy(&BAD);
        assert_eq!(service.transfer(&[90], 10, true, false), None);
        assert_eq!(service.transfer(&[90], 10, true, true), None);
        assert_eq!(service.transfer(&[95], 10, true, false), None);
    }
}
