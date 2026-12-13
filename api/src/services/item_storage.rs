//! Pure proposals for item-count storage carried entirely by a saved stack.
//! The caller owns the carrier and settles both sides of each transfer.

use crate::{InterfacePrefix, RegistrationError, Registry, abi, services};
use std::{ffi::c_void, sync::OnceLock};

const VERSION: u32 = 1;
const MAX_RECORDS: usize = 4096;

/// Ordered one-item samples with their actual quantities. Capacity is in items.
#[derive(Debug)]
pub struct Contents {
    pub capacity: u64,
    pub items: Vec<(Vec<u8>, u64)>,
}

type Inspect = fn(&[u8]) -> Option<Contents>;
type Plan = fn(&[u8], &[u8], u32, bool) -> Option<(u32, Vec<u8>)>;
static CALLBACKS: OnceLock<(Inspect, Plan)> = OnceLock::new();

#[repr(C)]
struct Table {
    size: usize,
    inspect: unsafe extern "C" fn(abi::Str, abi::Sink) -> u64,
    plan: unsafe extern "C" fn(abi::Str, abi::Str, u32, bool, abi::Sink) -> u32,
}

const _: () = {
    assert!(std::mem::offset_of!(Table, size) == 0);
    assert!(std::mem::offset_of!(Table, inspect) == size_of::<usize>());
    assert!(std::mem::offset_of!(Table, plan) == 2 * size_of::<usize>());
    assert!(size_of::<Table>() == 3 * size_of::<usize>());
};

static TABLE: Table = Table {
    size: size_of::<Table>(),
    inspect,
    plan,
};

/// Publish one namespace's pure item storage provider. A positive plan returns
/// the accepted amount and a complete replacement carrier, with no live writes.
pub fn publish(
    registry: &mut Registry<'_>,
    namespace: &str,
    inspect: Inspect,
    plan: Plan,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let name = super::item_service_name(namespace, "item_storage")
        .ok_or(RegistrationError::InvalidDefinition)?;
    CALLBACKS
        .set((inspect, plan))
        .map_err(|_| RegistrationError::DuplicateId)?;
    // SAFETY: the complete table is immutable and lives as long as this provider.
    unsafe { host.publish(registry, &name, VERSION, (&raw const TABLE).cast()) }
}

fn valid(stack: abi::Str) -> bool {
    (1..=abi::MAX_STACK_BYTES).contains(&stack.len) && !stack.ptr.is_null()
}

unsafe extern "C" fn inspect(stack: abi::Str, out: abi::Sink) -> u64 {
    crate::guard("inspect item storage", 0, || {
        let Some((inspect, _)) = CALLBACKS.get().filter(|_| valid(stack)) else {
            return 0;
        };
        // SAFETY: the caller lends the carrier for this call.
        let Some(contents) = inspect(unsafe { stack.bytes() }) else {
            return 0;
        };
        for (item, count) in contents.items {
            // SAFETY: the caller's sink copies the borrowed item synchronously.
            unsafe { (out.put)(out.ctx, count, abi::Str::new(&item)) };
        }
        contents.capacity
    })
}

unsafe extern "C" fn plan(
    stack: abi::Str,
    item: abi::Str,
    amount: u32,
    insert: bool,
    out: abi::Sink,
) -> u32 {
    crate::guard("plan item storage transfer", 0, || {
        let Some((_, plan)) = CALLBACKS
            .get()
            .filter(|_| valid(stack) && valid(item) && amount > 0)
        else {
            return 0;
        };
        // SAFETY: the caller lends both stacks for this call.
        let Some((moved, result)) = (unsafe { plan(stack.bytes(), item.bytes(), amount, insert) })
        else {
            return 0;
        };
        if !(1..=amount).contains(&moved) || !valid(abi::Str::new(&result)) {
            return 0;
        }
        // SAFETY: the sink copies the borrowed replacement synchronously.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&result)) };
        moved
    })
}

#[derive(Clone, Copy)]
pub struct ItemStorage(&'static Table);

/// Resolve the item's own provider after registration, without a load-order dependency.
pub fn for_item(id: &str) -> Option<ItemStorage> {
    let name = super::item_provider_name(id, "item_storage")?;
    // SAFETY: the service publishes this immutable, process-lifetime table.
    let table = unsafe { InterfacePrefix::<Table>::lookup(&name, VERSION, size_of::<Table>())? };
    // SAFETY: lookup checked the complete size of the v1 table.
    Some(ItemStorage(unsafe { &*table.ptr }))
}

#[derive(Default)]
struct Output {
    records: Vec<(Vec<u8>, u64)>,
    bytes: usize,
    invalid: bool,
}

impl Output {
    fn sink(&mut self) -> abi::Sink {
        abi::Sink {
            ctx: std::ptr::from_mut(self).cast(),
            put: collect,
        }
    }
}

unsafe extern "C" fn collect(raw: *mut c_void, key: u64, stack: abi::Str) {
    // SAFETY: the output and sample are borrowed for this synchronous visit.
    let out = unsafe { &mut *raw.cast::<Output>() };
    if !valid(stack)
        || out.records.len() >= MAX_RECORDS
        || out.bytes + stack.len > 2 * abi::MAX_STACK_BYTES
    {
        out.invalid = true;
        return;
    }
    out.bytes += stack.len;
    // SAFETY: the provider lends this bounded stack until the visit returns.
    out.records.push((unsafe { stack.bytes() }.to_vec(), key));
}

impl ItemStorage {
    pub fn inspect(self, stack: &[u8]) -> Option<Contents> {
        let stack = abi::Str::new(stack);
        valid(stack).then_some(())?;
        let mut out = Output::default();
        // SAFETY: the stack and sink are live for the entire call.
        let capacity = unsafe { (self.0.inspect)(stack, out.sink()) };
        if capacity == 0 || out.invalid {
            return None;
        }
        let mut remaining = capacity;
        for (_, count) in &out.records {
            if *count == 0 {
                return None;
            }
            remaining = remaining.checked_sub(*count)?;
        }
        Some(Contents {
            capacity,
            items: out.records,
        })
    }

    /// Check the exact item delta with a component-aware key for one-item samples.
    /// The caller must check carrier identity and compare its original preimage.
    pub fn plan<K: PartialEq>(
        self,
        stack: &[u8],
        sample: &[u8],
        amount: u32,
        insert: bool,
        key: impl Fn(&[u8]) -> Option<K>,
    ) -> Option<(u32, Vec<u8>)> {
        if amount == 0 || !valid(abi::Str::new(sample)) {
            return None;
        }
        let before = self.inspect(stack)?;
        let mut out = Output::default();
        // SAFETY: both stacks and the sink are borrowed until the planner returns.
        let moved = unsafe {
            (self.0.plan)(
                abi::Str::new(stack),
                abi::Str::new(sample),
                amount,
                insert,
                out.sink(),
            )
        };
        let (replacement, tag) = out.records.pop()?;
        if out.invalid || !out.records.is_empty() || tag != 0 || !(1..=amount).contains(&moved) {
            return None;
        }
        let after = self.inspect(&replacement)?;
        if after.capacity != before.capacity {
            return None;
        }
        // Saved compounds may have different byte ordering across providers.
        let requested = key(sample)?;
        let separate = |contents: Contents| {
            let mut count = 0u64;
            let mut others = Vec::new();
            for (raw, n) in contents.items {
                let resource = key(&raw)?;
                if requested == resource {
                    count = count.checked_add(n)?;
                } else {
                    others.push((resource, n));
                }
            }
            Some((count, others))
        };
        let (old, others) = separate(before)?;
        let (new, remaining) = separate(after)?;
        let delta = if insert {
            new.checked_sub(old)?
        } else {
            old.checked_sub(new)?
        };
        (delta == u64::from(moved) && others == remaining).then_some((moved, replacement))
    }
}

#[test]
fn checks_storage_proposals_across_the_service_boundary() {
    fn read(stack: &[u8]) -> Option<Contents> {
        let [count, other, capacity] = *stack else {
            return None;
        };
        Some(Contents {
            capacity: u64::from(capacity),
            items: vec![(vec![1], u64::from(count)), (vec![other], 1)],
        })
    }
    fn change(stack: &[u8], _: &[u8], amount: u32, insert: bool) -> Option<(u32, Vec<u8>)> {
        let mut result = stack.to_vec();
        result[0] = if insert { result[0] + 1 } else { result[0] - 1 };
        // Bad providers mutate a second resource, change capacity or overstate the transfer.
        match amount {
            2 => result[1] += 1,
            3 => result[2] += 1,
            4 => return Some((2, result)),
            _ => {}
        }
        Some((1, result))
    }
    assert!(CALLBACKS.set((read, change)).is_ok());
    let service = ItemStorage(&TABLE);
    let key = |item: &[u8]| item.first().copied();
    let original = [5, 2, 10];
    assert_eq!(
        service.plan(&original, &[1], 1, true, key),
        Some((1, vec![6, 2, 10]))
    );
    assert_eq!(
        service.plan(&original, &[1], 1, false, key),
        Some((1, vec![4, 2, 10]))
    );
    for amount in [2, 3, 4] {
        assert!(service.plan(&original, &[1], amount, true, key).is_none());
    }
    assert!(service.plan(&original, &[2], 1, true, key).is_none());
    assert!(service.inspect(&[5, 2, 5]).is_none());
    assert!(service.inspect(&[0, 2, 5]).is_none());
}
