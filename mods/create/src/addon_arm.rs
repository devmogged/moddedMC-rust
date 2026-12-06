//! Registered add-on points. State selectors are resolved once;
//! the stable block name is saved with each arm point.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_arm::*},
};

use crate::belt_inventory::count;

static TABLE: TransferTable = TransferTable {
    base: Table {
        size: size_of::<TransferTable>(),
        declare_state,
    },
    declare_transfer,
};
static DECLARED: Mutex<Option<HashMap<String, Actions>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Point>>> = OnceLock::new();

#[derive(Clone, Copy)]
struct Actions {
    deposit: Callback,
    take: Option<TakeCallback>,
}

impl Actions {
    fn same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.deposit, other.deposit)
            && match (self.take, other.take) {
                (Some(a), Some(b)) => std::ptr::fn_addr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

struct Point {
    name: String,
    actions: Actions,
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime service table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare_state(selector: abi::Str, callback: Callback) -> bool {
    // SAFETY: forwarded from the borrowed selector supplied by the registrar.
    unsafe {
        declare(
            selector,
            Actions {
                deposit: callback,
                take: None,
            },
        )
    }
}

unsafe extern "C" fn declare_transfer(
    selector: abi::Str,
    deposit: Callback,
    take: TakeCallback,
) -> bool {
    // SAFETY: forwarded from the borrowed selector supplied by the registrar.
    unsafe {
        declare(
            selector,
            Actions {
                deposit,
                take: Some(take),
            },
        )
    }
}

unsafe fn declare(selector: abi::Str, actions: Actions) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: borrowed selector is valid for this call.
        let selector = unsafe { selector.str() };
        if block_name(selector).is_none() {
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
                entry.insert(actions);
                true
            }
            Entry::Occupied(entry) => entry.get().same(actions),
        }
    }))
    .unwrap_or(false)
}

pub(crate) fn block_name(selector: &str) -> Option<&str> {
    let (block, _) = selector.split_once('[')?;
    let (namespace, path) = block.split_once(':')?;
    (!namespace.is_empty() && !path.is_empty() && selector.ends_with(']')).then_some(block)
}

fn resolve(
    declarations: &HashMap<String, Actions>,
    mut state: impl FnMut(&str) -> Option<u32>,
) -> HashMap<u32, Option<Point>> {
    let mut resolved = HashMap::new();
    for (selector, &actions) in declarations {
        if let (Some(id), Some(name)) = (state(selector), block_name(selector)) {
            resolved
                .entry(id)
                .and_modify(|old: &mut Option<Point>| {
                    if !old
                        .as_ref()
                        .is_some_and(|point| point.name == name && point.actions.same(actions))
                    {
                        *old = None;
                    }
                })
                .or_insert_with(|| {
                    Some(Point {
                        name: name.into(),
                        actions,
                    })
                });
        }
    }
    resolved
}

fn at(state: u32) -> Option<&'static Point> {
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
            declared
                .as_ref()
                .map_or_else(HashMap::new, |map| resolve(map, |s| content.state(s)))
        })
        .get(&state)?
        .as_ref()
}

pub(crate) fn name(state: u32) -> Option<&'static str> {
    at(state).map(|point| point.name.as_str())
}

pub(crate) fn can_take(state: u32, name: &str) -> bool {
    at(state).is_some_and(|point| point.name == name && point.actions.take.is_some())
}

#[derive(Default)]
struct Replacement {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, key: u64, bytes: abi::Str) {
    // SAFETY: ctx and bytes are live for this synchronous callback.
    let result = unsafe { &mut *ctx.cast::<Replacement>() };
    if key != 0
        || result.bytes.is_some()
        || bytes.len == 0
        || bytes.len > moddedmc_api::stacks::MAX_STACK_BYTES
    {
        result.invalid = true;
        return;
    }
    // SAFETY: callback lends these bytes for this call.
    result.bytes = Some(unsafe { bytes.bytes() }.to_vec());
}

fn outcome(item: &Value, consumed: u32, replacement: Replacement) -> Option<(i32, Option<Value>)> {
    let consumed = i32::try_from(consumed).ok()?;
    if replacement.invalid || consumed <= 0 || consumed > count(item) {
        return None;
    }
    let next = match replacement.bytes {
        None => None,
        Some(bytes) => {
            if consumed != count(item) {
                return None;
            }
            let value = fastnbt::from_bytes::<Value>(&bytes).ok()?;
            if crate::processing_recipes::item_id(&value).is_none() || count(&value) <= 0 {
                return None;
            }
            Some(value)
        }
    };
    Some((consumed, next))
}

pub(crate) fn insert(
    world: World<'_>,
    pos: Pos,
    name: &str,
    item: &Value,
    simulate: bool,
) -> Option<(i32, Option<Value>)> {
    let point = at(crate::belt_tunnel::read(world, pos))?;
    if point.name != name || count(item) <= 0 {
        return None;
    }
    let bytes = fastnbt::to_bytes(item).ok()?;
    let mut replacement = Replacement::default();
    let sink = abi::Sink {
        ctx: (&raw mut replacement).cast(),
        put: receive,
    };
    // SAFETY: callback implements the registered v1 contract; world and sink
    // are borrowed for this call only.
    let consumed = unsafe { invoke(point.actions.deposit, world, pos, &bytes, simulate, sink) };
    outcome(item, consumed, replacement)
}

pub(crate) fn extract(
    world: World<'_>,
    pos: Pos,
    name: &str,
    amount: i32,
    simulate: bool,
    expected: Option<&Value>,
) -> Option<Value> {
    let point = at(crate::belt_tunnel::read(world, pos))?;
    let take = point.actions.take?;
    if point.name != name || amount <= 0 {
        return None;
    }
    let expected = if simulate {
        Vec::new()
    } else {
        fastnbt::to_bytes(expected?).ok()?
    };
    let mut output = Replacement::default();
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: receive,
    };
    // SAFETY: the registered take callback borrows the live world and expected stack.
    let ok = unsafe { invoke_take(take, world, pos, amount as u32, &expected, sink) };
    if !ok || output.invalid {
        return None;
    }
    let value = fastnbt::from_bytes::<Value>(&output.bytes?).ok()?;
    (crate::processing_recipes::item_id(&value).is_some() && (1..=amount).contains(&count(&value)))
        .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn handler(
        _: abi::WorldRef,
        _: Pos,
        _: abi::Str,
        _: bool,
        _: abi::Sink,
    ) -> u32 {
        0
    }

    #[test]
    fn identity_survives_state_transitions_and_conflicts_fail_closed() {
        let actions = Actions {
            deposit: handler,
            take: None,
        };
        let declarations = HashMap::from([
            ("addon:cooler[heat=idle]".into(), actions),
            ("addon:cooler[heat=active]".into(), actions),
            ("addon:other[heat=idle]".into(), actions),
        ]);
        let states = resolve(&declarations, |s| match s {
            "addon:cooler[heat=idle]" => Some(1),
            "addon:cooler[heat=active]" => Some(2),
            _ => Some(3),
        });
        assert_eq!(
            states[&1].as_ref().unwrap().name,
            states[&2].as_ref().unwrap().name
        );
        assert_ne!(
            states[&1].as_ref().unwrap().name,
            states[&3].as_ref().unwrap().name
        );
        let conflict = resolve(&declarations, |_| Some(1));
        assert!(conflict[&1].is_none());
    }

    #[test]
    fn replacement_preserves_components_and_cannot_overwrite_residual_input() {
        let input = Value::Compound(HashMap::from([
            (
                "id".into(),
                Value::String("minecraft:powder_snow_bucket".into()),
            ),
            ("count".into(), Value::Int(2)),
        ]));
        let replacement = Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:bucket".into())),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("kept".into()),
                )])),
            ),
        ]));
        let replacement_bytes = fastnbt::to_bytes(&replacement).unwrap();
        let output = || Replacement {
            bytes: Some(replacement_bytes.clone()),
            invalid: false,
        };
        assert!(outcome(&input, 1, output()).is_none());
        assert!(outcome(&input, 3, output()).is_none());
        assert_eq!(outcome(&input, 2, output()), Some((2, Some(replacement))));
        assert_eq!(outcome(&input, 1, Replacement::default()), Some((1, None)));
    }
}
