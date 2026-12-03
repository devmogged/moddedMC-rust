//! Guarded bidirectional interaction points for independently loaded add-ons.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    services::{self, create_arm_io::*},
    stacks::MAX_STACK_BYTES,
};

use crate::{addon_arm, belt_inventory::count, processing_recipes::item_id};

static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare_state,
};
static DECLARED: Mutex<Option<HashMap<String, Callbacks>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Option<Point>>> = OnceLock::new();

#[derive(Clone, Copy)]
struct Callbacks {
    insert: InsertCallback,
    extract: ExtractCallback,
}

impl Callbacks {
    fn same(self, other: Self) -> bool {
        std::ptr::fn_addr_eq(self.insert, other.insert)
            && std::ptr::fn_addr_eq(self.extract, other.extract)
    }
}

struct Point {
    name: String,
    callbacks: Callbacks,
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare_state(
    selector: abi::Str,
    insert: InsertCallback,
    extract: ExtractCallback,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 {
            return false;
        }
        // SAFETY: caller lends selector for this call.
        let selector = unsafe { selector.str() };
        if addon_arm::block_name(selector).is_none() {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        let callbacks = Callbacks { insert, extract };
        match declared
            .get_or_insert_with(HashMap::new)
            .entry(selector.into())
        {
            Entry::Vacant(entry) => {
                entry.insert(callbacks);
                true
            }
            Entry::Occupied(entry) => entry.get().same(callbacks),
        }
    }))
    .unwrap_or(false)
}

fn resolve(
    declarations: &HashMap<String, Callbacks>,
    mut state: impl FnMut(&str) -> Option<u32>,
) -> HashMap<u32, Option<Point>> {
    let mut resolved = HashMap::new();
    for (selector, &callbacks) in declarations {
        if let (Some(id), Some(name)) = (state(selector), addon_arm::block_name(selector)) {
            resolved
                .entry(id)
                .and_modify(|old: &mut Option<Point>| {
                    if !old
                        .as_ref()
                        .is_some_and(|point| point.name == name && point.callbacks.same(callbacks))
                    {
                        *old = None;
                    }
                })
                .or_insert_with(|| {
                    Some(Point {
                        name: name.into(),
                        callbacks,
                    })
                });
        }
    }
    resolved
}

fn at(state: u32) -> Option<&'static Point> {
    // Preserve existing deposit-only declarations even if an IO declaration
    // accidentally claims the same state.
    if addon_arm::name(state).is_some() {
        return None;
    }
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
            declared.as_ref().map_or_else(HashMap::new, |map| {
                resolve(map, |selector| content.state(selector))
            })
        })
        .get(&state)?
        .as_ref()
}

pub(crate) fn name(state: u32) -> Option<&'static str> {
    at(state).map(|point| point.name.as_str())
}

#[derive(Default)]
pub(crate) struct Proposal {
    entity: Option<Vec<u8>>,
    item: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, key: u64, bytes: abi::Str) {
    // SAFETY: context and data are valid for the synchronous callback.
    let proposal = unsafe { &mut *ctx.cast::<Proposal>() };
    let (slot, limit) = match key {
        0 => (&mut proposal.entity, abi::MAX_BLOCK_ENTITY_BYTES),
        1 => (&mut proposal.item, MAX_STACK_BYTES),
        _ => {
            proposal.invalid = true;
            return;
        }
    };
    if slot.is_some() || bytes.len == 0 || bytes.len > limit {
        proposal.invalid = true;
        return;
    }
    // SAFETY: bytes are borrowed for this callback.
    *slot = Some(unsafe { bytes.bytes() }.to_vec());
}

impl Proposal {
    pub(crate) fn sink(&mut self) -> abi::Sink {
        abi::Sink {
            ctx: (self as *mut Self).cast(),
            put: receive,
        }
    }

    pub(crate) fn validate(
        self,
        old: &[u8],
        state_changed: bool,
    ) -> Option<(Vec<u8>, Option<Value>)> {
        if self.invalid {
            return None;
        }
        let entity = self.entity?;
        let before = fastnbt::from_bytes::<HashMap<String, Value>>(old).ok()?;
        let after = fastnbt::from_bytes::<HashMap<String, Value>>(&entity).ok()?;
        if (!state_changed && before == after)
            || ["id", "x", "y", "z"]
                .iter()
                .any(|key| before.get(*key) != after.get(*key))
        {
            return None;
        }
        let item = match self.item {
            Some(bytes) => {
                let item = fastnbt::from_bytes::<Value>(&bytes).ok()?;
                if item_id(&item).is_none() || count(&item) != 1 {
                    return None;
                }
                Some(item)
            }
            None => None,
        };
        Some((entity, item))
    }
}

fn snapshot(world: World<'_>, pos: Pos, name: &str) -> Option<(EntitySnapshot, &'static Point)> {
    let old = world.entity_snapshot(pos)?;
    let point = at(old.state)?;
    (point.name == name).then_some((old, point))
}

fn commit(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    destination: u32,
    entity: &[u8],
) -> bool {
    if old.state == destination {
        world.compare_entity(pos, old, entity)
    } else {
        world.compare_replace_entity(pos, old, destination, Some(entity))
    }
}

pub(crate) fn insert(
    world: World<'_>,
    pos: Pos,
    name: &str,
    item: &Value,
    simulate: bool,
) -> Option<(i32, Option<Value>)> {
    let (old, point) = snapshot(world, pos, name)?;
    let bytes = fastnbt::to_bytes(item).ok()?;
    if count(item) <= 0 || bytes.len() > MAX_STACK_BYTES {
        return None;
    }
    let mut proposal = Proposal::default();
    // SAFETY: registered pure callback receives borrowed data and sink.
    let destination = unsafe {
        (point.callbacks.insert)(
            old.state,
            abi::Str::new(&old.nbt),
            abi::Str::new(&bytes),
            proposal.sink(),
        )
    };
    if destination == UNLOADED_STATE
        || !at(destination)
            .is_some_and(|next| next.name == point.name && next.callbacks.same(point.callbacks))
    {
        return None;
    }
    let (entity, returned) = proposal.validate(&old.nbt, destination != old.state)?;
    if returned.is_some() && count(item) != 1 {
        return None;
    }
    (simulate || commit(world, pos, &old, destination, &entity)).then_some((1, returned))
}

pub(crate) fn extract(
    world: World<'_>,
    pos: Pos,
    name: &str,
    amount: i32,
    simulate: bool,
    expected: Option<&Value>,
) -> Option<Value> {
    if amount < 1 {
        return None;
    }
    let (old, point) = snapshot(world, pos, name)?;
    let mut proposal = Proposal::default();
    // SAFETY: registered pure callback receives borrowed data and sink.
    if !unsafe { (point.callbacks.extract)(old.state, abi::Str::new(&old.nbt), proposal.sink()) } {
        return None;
    }
    let (entity, item) = proposal.validate(&old.nbt, false)?;
    let item = item?;
    if expected.is_some_and(|expected| expected != &item) {
        return None;
    }
    (simulate || world.compare_entity(pos, &old, &entity)).then_some(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(count: i32) -> Value {
        Value::Compound(HashMap::from([
            (
                "id".into(),
                Value::String("minecraft:enchanted_book".into()),
            ),
            ("count".into(), Value::Int(count)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("Marker".into(), Value::Int(17))])),
                )])),
            ),
        ]))
    }

    #[test]
    fn extraction_proposal_preserves_components_and_rejects_noop_and_overcount() {
        let mut before = HashMap::from([
            ("id".to_owned(), Value::String("addon:machine".into())),
            ("x".into(), Value::Int(1)),
            ("HeldItem".into(), stack(1)),
        ]);
        let old = fastnbt::to_bytes(&before).unwrap();
        before.remove("HeldItem");
        let after = fastnbt::to_bytes(&before).unwrap();
        let proposal = |entity: Vec<u8>, item: Value| Proposal {
            entity: Some(entity),
            item: Some(fastnbt::to_bytes(&item).unwrap()),
            invalid: false,
        };
        assert_eq!(
            proposal(after.clone(), stack(1)).validate(&old, false),
            Some((after.clone(), Some(stack(1))))
        );
        assert!(
            proposal(old.clone(), stack(1))
                .validate(&old, false)
                .is_none()
        );
        assert!(
            proposal(old.clone(), stack(1))
                .validate(&old, true)
                .is_some()
        );
        assert!(proposal(after, stack(2)).validate(&old, false).is_none());
        before.insert("x".into(), Value::Int(2));
        assert!(
            proposal(fastnbt::to_bytes(&before).unwrap(), stack(1))
                .validate(&old, false)
                .is_none()
        );
    }

    #[test]
    fn duplicate_or_unknown_sink_keys_invalidate_proposal() {
        let mut proposal = Proposal::default();
        let sink = proposal.sink();
        // SAFETY: sink and bytes are live for these calls.
        unsafe {
            (sink.put)(sink.ctx, 0, abi::Str::new(b"entity"));
            (sink.put)(sink.ctx, 0, abi::Str::new(b"duplicate"));
        }
        assert!(proposal.invalid);
        let mut proposal = Proposal::default();
        let sink = proposal.sink();
        // SAFETY: sink and bytes are live for this call.
        unsafe {
            (sink.put)(sink.ctx, 2, abi::Str::new(b"unknown"));
        }
        assert!(proposal.invalid);
    }
}
