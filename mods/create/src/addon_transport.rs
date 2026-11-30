//! Add-on processing proposals on the real belt and depot transports.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_transport::*},
};

use crate::{
    belt_inventory::{TransportedItemStack, count, with_count},
    kinetics::{Be, Kinetics},
    processing_recipes::ProcessingResult,
};

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare,
};
static DECLARED: Mutex<Option<HashMap<String, Callback>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Callback>>> = OnceLock::new();

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable service table with process lifetime.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(selector: abi::Str, callback: Callback) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: registration lends the exact selector.
        let selector = unsafe { selector.str() };
        if !selector.contains(':') || !selector.contains('[') || !selector.ends_with(']') {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        match declared
            .get_or_insert_with(HashMap::new)
            .entry(selector.into())
        {
            Entry::Vacant(entry) => {
                entry.insert(callback);
                true
            }
            Entry::Occupied(entry) => std::ptr::fn_addr_eq(*entry.get(), callback),
        }
    }))
    .unwrap_or(false)
}

fn resolved() -> &'static HashMap<u32, Option<Callback>> {
    STATES.get_or_init(|| {
        let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut states = HashMap::new();
        if let (Some(declared), Some(content)) = (declared.as_ref(), crate::CONTENT.get()) {
            for (selector, &callback) in declared {
                if let Some(state) = content.state(selector) {
                    states
                        .entry(state)
                        .and_modify(|old: &mut Option<Callback>| {
                            if !old.is_some_and(|previous| std::ptr::fn_addr_eq(previous, callback))
                            {
                                *old = None;
                            }
                        })
                        .or_insert(Some(callback));
                }
            }
        }
        states
    })
}

pub(crate) fn enabled() -> bool {
    !resolved().is_empty()
}

fn at(world: World<'_>, pos: Pos) -> Option<Callback> {
    if !enabled() {
        return None;
    }
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(())?;
    resolved().get(&state[0]).copied().flatten()
}

pub(crate) fn present(world: World<'_>, pos: Pos) -> bool {
    at(world, pos).is_some()
}

#[derive(Default)]
struct Collected {
    entity: Option<Vec<u8>>,
    stacks: Vec<Vec<u8>>,
    invalid: bool,
    stack_bytes: usize,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, bytes: abi::Str) {
    // SAFETY: the sink owns this local for the duration of the callback.
    let out = unsafe { &mut *ctx.cast::<Collected>() };
    if out.invalid {
        return;
    }
    if key == 0 && out.entity.is_none() && (1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&bytes.len) {
        out.entity = Some(unsafe { bytes.bytes() }.to_vec());
    } else if key == out.stacks.len() as u64 + 1
        && out.stacks.len() < MAX_OUTPUTS
        && (1..=abi::MAX_STACK_BYTES).contains(&bytes.len)
        && out.stack_bytes + bytes.len <= 60 * 1024
    {
        out.stack_bytes += bytes.len;
        out.stacks.push(unsafe { bytes.bytes() }.to_vec());
    } else {
        out.invalid = true;
    }
}

fn id(item: &Value) -> Option<&Value> {
    match item {
        Value::Compound(data) => data.get("id"),
        _ => None,
    }
}

fn outputs(stacks: &[Vec<u8>]) -> Option<Vec<Value>> {
    let api = crate::STACKS.get()?;
    let mut products = Vec::new();
    let mut total_bytes = 0usize;
    for bytes in stacks {
        let item: Value = fastnbt::from_bytes(bytes).ok()?;
        let mut remaining = count(&item);
        if remaining <= 0 {
            return None;
        }
        let max = api
            .info(&fastnbt::to_bytes(&with_count(&item, 1)).ok()?)?
            .max_count as i32;
        if max <= 0 {
            return None;
        }
        while remaining > 0 {
            let size = remaining.min(max);
            let stack = with_count(&item, size);
            total_bytes += fastnbt::to_bytes(&stack).ok()?.len();
            if products.len() >= MAX_OUTPUTS || total_bytes > 60 * 1024 {
                return None;
            }
            products.push(stack);
            remaining -= size;
        }
    }
    Some(products)
}

fn validate(
    outcome: Outcome,
    out: &Collected,
    item: &TransportedItemStack,
) -> Option<ProcessingResult> {
    if out.invalid || (!item.locked && !matches!(outcome.action, PASS | HOLD)) {
        return None;
    }
    if out
        .entity
        .as_ref()
        .is_some_and(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(bytes).is_err())
    {
        return None;
    }
    match outcome.action {
        PASS if outcome.consumed == 0 && out.entity.is_none() && out.stacks.is_empty() => {
            Some(ProcessingResult::Pass)
        }
        HOLD if outcome.consumed == 0 && out.stacks.is_empty() => Some(ProcessingResult::Hold),
        REPLACE if outcome.consumed == 0 && out.entity.is_some() && out.stacks.len() == 1 => {
            let stack: Value = fastnbt::from_bytes(&out.stacks[0]).ok()?;
            let info = crate::STACKS.get()?.info(&out.stacks[0])?;
            (id(&stack).is_some()
                && id(&stack) == id(&item.item)
                && count(&stack) == count(&item.item)
                && info.count as i32 == count(&stack))
            .then_some(ProcessingResult::ReplaceHeld(stack))
        }
        CONVERT
            if out.entity.is_some()
                && outcome.consumed > 0
                && outcome.consumed <= count(&item.item).max(0) as u32 =>
        {
            Some(ProcessingResult::Convert {
                consumed: outcome.consumed as i32,
                outputs: outputs(&out.stacks)?,
                lock_belt_outputs: false,
                hold_remainder: true,
            })
        }
        _ => None,
    }
}

pub(crate) fn process(
    world: World<'_>,
    kinetics: &Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
) -> Option<ProcessingResult> {
    let callback = at(world, pos)?;
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return Some(ProcessingResult::Pass);
    };
    if !resolved()
        .get(&snapshot.state)
        .copied()
        .flatten()
        .is_some_and(|current| std::ptr::fn_addr_eq(current, callback))
    {
        return Some(ProcessingResult::Pass);
    }
    let Some(bytes) = item.bytes() else {
        return Some(ProcessingResult::Pass);
    };
    let mut out = Collected::default();
    let input = Input {
        world_id: world.id(),
        position: pos,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        rpm: kinetics.get(pos).map_or(0., Be::get_speed),
        held: item.locked,
        entity: abi::Str::new(&snapshot.nbt),
        stack: abi::Str::new(&bytes),
    };
    // SAFETY: the input and output sink are borrowed synchronously.
    let outcome = unsafe {
        callback(
            &raw const input,
            abi::Sink {
                ctx: (&raw mut out).cast(),
                put: collect,
            },
        )
    };
    let Some(result) = validate(outcome, &out, item) else {
        return Some(ProcessingResult::Pass);
    };
    if let Some(entity) = out.entity
        && !world.compare_entity(pos, &snapshot, &entity)
    {
        return Some(if item.locked {
            ProcessingResult::Hold
        } else {
            ProcessingResult::Pass
        });
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_arrival_and_overconsumption_cannot_commit() {
        let mut stack = TransportedItemStack::new(Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:gold_ingot".into())),
            ("count".into(), Value::Int(2)),
        ])));
        let data = fastnbt::to_bytes(&HashMap::<String, Value>::new()).unwrap();
        let proposal = Collected {
            entity: Some(data),
            ..Collected::default()
        };
        assert!(
            validate(
                Outcome {
                    action: CONVERT,
                    consumed: 1
                },
                &proposal,
                &stack
            )
            .is_none()
        );
        assert!(matches!(
            validate(
                Outcome {
                    action: HOLD,
                    consumed: 0
                },
                &proposal,
                &stack
            ),
            Some(ProcessingResult::Hold)
        ));
        stack.locked = true;
        assert!(
            validate(
                Outcome {
                    action: CONVERT,
                    consumed: 3
                },
                &proposal,
                &stack
            )
            .is_none()
        );
        assert!(
            validate(
                Outcome {
                    action: PASS,
                    consumed: 0
                },
                &proposal,
                &stack
            )
            .is_none()
        );
    }

    #[test]
    fn duplicate_or_sparse_sink_keys_are_invalid() {
        let mut collected = Collected::default();
        let context = (&raw mut collected).cast();
        let bytes = abi::Str::new(&[1, 2, 3]);
        // SAFETY: the local sink context and bytes remain live.
        unsafe {
            collect(context, 1, bytes);
            collect(context, 1, bytes);
        }
        assert!(collected.invalid);
        let mut sparse = Collected::default();
        unsafe {
            collect((&raw mut sparse).cast(), 2, bytes);
        }
        assert!(sparse.invalid);
    }
}
