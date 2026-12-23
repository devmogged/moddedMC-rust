//! Pure item fluid capability. An item owner publishes
//! `<item namespace>:item_fluid` v1 using the normal service registry.
use crate::{InterfacePrefix, abi};
use std::{collections::BTreeMap, ffi::c_void};

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fluid {
    pub id: String,
    /// Canonical fluid component patch, empty for the default resource.
    pub components: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tank {
    pub fluid: Option<Fluid>,
    pub amount: u32,
    pub capacity: u32,
}

pub type Visit = unsafe extern "C" fn(*mut c_void, abi::Str, abi::Str, u32, u32);

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Emit accessible tanks in order, including empty tanks.
    pub inspect: unsafe extern "C" fn(abi::Str, *mut c_void, Visit) -> bool,
    /// No live mutation. Return the proposed amount and emit one complete
    /// resulting stack at key zero for positive transfers.
    pub plan: unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, u32, bool, abi::Sink) -> u32,
}

#[derive(Clone, Copy)]
pub struct ItemFluid(&'static Table);

pub fn for_item(id: &str) -> Option<ItemFluid> {
    let name = super::item_provider_name(id, "item_fluid")?;
    // SAFETY: this service name and version publish an immutable Table.
    let table = unsafe { InterfacePrefix::<Table>::lookup(&name, VERSION, size_of::<Table>())? };
    // SAFETY: lookup checked the complete table size and registration owns its lifetime.
    Some(ItemFluid(unsafe { &*table.ptr }))
}

const MAX_TANKS: usize = 64;

#[derive(Default)]
struct Inspection {
    tanks: Vec<Tank>,
    invalid: bool,
}

unsafe extern "C" fn collect_tank(
    raw: *mut c_void,
    id: abi::Str,
    components: abi::Str,
    amount: u32,
    capacity: u32,
) {
    // SAFETY: the visitor borrows the live inspection until the call returns.
    let out = unsafe { &mut *raw.cast::<Inspection>() };
    if out.tanks.len() == MAX_TANKS
        || capacity == 0
        || amount > capacity
        || (amount == 0) != (id.len == 0)
        || (id.len == 0 && components.len != 0)
        || id.len > 1024
        || components.len > abi::MAX_STACK_BYTES
        || (id.len != 0 && id.ptr.is_null())
        || (components.len != 0 && components.ptr.is_null())
    {
        out.invalid = true;
        return;
    }
    let fluid = if amount == 0 {
        None
    } else {
        // SAFETY: nonempty provider strings and bytes are borrowed for this visit.
        let (id, components) = unsafe { (id.str(), components.bytes()) };
        if !id.contains(':') {
            out.invalid = true;
            return;
        }
        Some(Fluid {
            id: id.to_owned(),
            components: components.to_vec(),
        })
    };
    out.tanks.push(Tank {
        fluid,
        amount,
        capacity,
    });
}

/// Collect one bounded, synchronous typed inspection, rejecting malformed rows.
pub fn inspect_tanks(query: impl FnOnce(*mut c_void, Visit) -> bool) -> Option<Vec<Tank>> {
    let mut out = Inspection::default();
    let ok = query((&raw mut out).cast(), collect_tank);
    (ok && !out.invalid && !out.tanks.is_empty()).then_some(out.tanks)
}

#[derive(Default)]
struct Output {
    replacement: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect_stack(raw: *mut c_void, key: u64, data: abi::Str) {
    // SAFETY: the sink borrows the live output until the call returns.
    let out = unsafe { &mut *raw.cast::<Output>() };
    if key != 0
        || out.replacement.is_some()
        || data.len == 0
        || data.len > abi::MAX_STACK_BYTES
        || data.ptr.is_null()
    {
        out.invalid = true;
        return;
    }
    // SAFETY: the bounded provider image is borrowed for this visit.
    out.replacement = Some(unsafe { data.bytes() }.to_vec());
}

fn balances(tanks: &[Tank]) -> BTreeMap<Fluid, u64> {
    let mut balances = BTreeMap::new();
    for tank in tanks {
        if let Some(fluid) = &tank.fluid {
            *balances.entry(fluid.clone()).or_default() += u64::from(tank.amount);
        }
    }
    balances
}

/// Simulate each resource once even if it spans multiple compartments.
fn first_extractable<T>(
    tanks: &[Tank],
    mut propose: impl FnMut(&Fluid) -> Option<T>,
) -> Option<(Fluid, T)> {
    for (i, tank) in tanks.iter().enumerate() {
        let Some(fluid) = &tank.fluid else { continue };
        if !tanks[..i]
            .iter()
            .any(|old| old.fluid.as_ref() == Some(fluid))
            && let Some(result) = propose(fluid)
        {
            return Some((fluid.clone(), result));
        }
    }
    None
}

impl ItemFluid {
    /// Wrap an already resolved owner table without another SDK registry lookup.
    ///
    /// # Safety
    ///
    /// The table must be registered for the item's owner and implement the
    /// immutable, synchronous v1 item-fluid adapter contract.
    pub unsafe fn from_registered_table(table: &'static Table) -> Self {
        Self(table)
    }

    pub fn tanks(self, stack: &[u8]) -> Option<Vec<Tank>> {
        if stack.is_empty() || stack.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        inspect_tanks(|context, visit| {
            // SAFETY: the stack and inspection state live for the entire call.
            unsafe { (self.0.inspect)(abi::Str::new(stack), context, visit) }
        })
    }

    /// Query accessible resources in provider order and return the first *extractable*
    /// complete proposal. An inaccessible tank or a transfer quantum larger than the
    /// limit isn't a debit. The caller applies its own admission and settlement.
    pub fn first_drain(self, stack: &[u8], limit: u32) -> Option<(Fluid, u32, Vec<u8>)> {
        if limit == 0 {
            return None;
        }
        let tanks = self.tanks(stack)?;
        first_extractable(&tanks, |fluid| {
            self.plan_from(stack, fluid, limit, false, &tanks)
        })
        .map(|(fluid, (amount, after))| (fluid, amount, after))
    }

    /// Positive validated proposal. The caller commits the resulting stack and
    /// exact fluid change together against its observed storage preimages.
    pub fn plan(
        self,
        stack: &[u8],
        fluid: &Fluid,
        amount: u32,
        insert: bool,
    ) -> Option<(u32, Vec<u8>)> {
        let before = self.tanks(stack)?;
        self.plan_from(stack, fluid, amount, insert, &before)
    }

    fn plan_from(
        self,
        stack: &[u8],
        fluid: &Fluid,
        amount: u32,
        insert: bool,
        before: &[Tank],
    ) -> Option<(u32, Vec<u8>)> {
        if !fluid.id.contains(':')
            || fluid.id.len() > 1024
            || fluid.components.len() > abi::MAX_STACK_BYTES
        {
            return None;
        }
        let available = before.iter().fold(0_u32, |total, tank| {
            let matches = tank.fluid.as_ref() == Some(fluid);
            let n = if insert && (matches || tank.fluid.is_none()) {
                tank.capacity - tank.amount
            } else if !insert && matches {
                tank.amount
            } else {
                0
            };
            total.saturating_add(n)
        });
        let limit = amount.min(available);
        if limit == 0 {
            return None;
        }
        let mut out = Output::default();
        // SAFETY: the descriptions and output sink live only for this call.
        let moved = unsafe {
            (self.0.plan)(
                abi::Str::new(stack),
                fluid.id.as_str().into(),
                abi::Str::new(&fluid.components),
                limit,
                insert,
                abi::Sink {
                    ctx: (&raw mut out).cast(),
                    put: collect_stack,
                },
            )
        };
        let result = out.replacement?;
        if out.invalid || !(1..=limit).contains(&moved) || result == stack {
            return None;
        }
        let mut expected = balances(before);
        let total = expected.entry(fluid.clone()).or_default();
        if insert {
            *total += u64::from(moved);
        } else {
            *total -= u64::from(moved);
            if *total == 0 {
                expected.remove(fluid);
            }
        }
        (balances(&self.tanks(&result)?) == expected).then_some((moved, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_extractable_skips_denied_resources_without_collapsing_components() {
        let red = Fluid {
            id: "railways:paint".into(),
            components: vec![1],
        };
        let blue = Fluid {
            id: red.id.clone(),
            components: vec![2],
        };
        let tank = |fluid| Tank {
            fluid,
            amount: 125,
            capacity: 1000,
        };
        let tanks = [
            Tank {
                fluid: None,
                amount: 0,
                capacity: 1000,
            },
            tank(Some(red.clone())),
            tank(Some(red.clone())),
            tank(Some(blue.clone())),
        ];
        let mut attempts = Vec::new();
        let found = first_extractable(&tanks, |f| {
            attempts.push(f.clone());
            (f == &blue).then_some(125)
        });
        assert_eq!(attempts, [red, blue.clone()]);
        assert_eq!(found, Some((blue, 125)));
        assert!(first_extractable(&tanks, |_| None::<u32>).is_none());
    }
}
