//! Native add-on block entities stay owned by the captured body until settlement.
use std::{
    collections::HashMap,
    panic::catch_unwind,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_contraption::*},
};

use crate::contraption::{PaletteEntry, StructureTransform};

type Tag = HashMap<String, Value>;
type Hooks = (TransformCallback, SettledCallback);
// The native entity writer accepts at most 64 KiB (including the NBT root).
const MAX_NATIVE_NBT: usize = 64 << 10;
static DECLARED: Mutex<Option<HashMap<String, Hooks>>> = Mutex::new(None);
static HOOKS: OnceLock<HashMap<String, Hooks>> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
};

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime v1 table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare(
    id: abi::Str,
    transform: TransformCallback,
    settled: SettledCallback,
) -> bool {
    catch_unwind(|| {
        if id.len > 256 {
            return false;
        }
        // SAFETY: registration lends the block ID synchronously.
        let id = unsafe { id.str() };
        let Some((namespace, path)) = id.split_once(':') else {
            return false;
        };
        if namespace.is_empty()
            || path.is_empty()
            || namespace == "minecraft"
            || namespace == "create"
            || !namespace
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
            || !path
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
        {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if HOOKS.get().is_some() {
            return false;
        }
        let hooks = declared.get_or_insert_with(HashMap::new);
        if let Some(&(a, b)) = hooks.get(id) {
            return std::ptr::fn_addr_eq(a, transform) && std::ptr::fn_addr_eq(b, settled);
        }
        hooks.insert(id.into(), (transform, settled));
        true
    })
    .unwrap_or(false)
}

fn hooks(id: &str) -> Option<Hooks> {
    HOOKS
        .get_or_init(|| {
            DECLARED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .unwrap_or_default()
        })
        .get(id)
        .copied()
}

pub(crate) fn registered(id: &str) -> bool {
    hooks(id).is_some()
}

pub(crate) fn capture(world: World<'_>, position: Pos, entry: &PaletteEntry) -> Option<Tag> {
    let snapshot = world.entity_snapshot(position)?;
    if snapshot.state != entry.state()? {
        return None;
    }
    let mut tag: Tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    Some(tag)
}

#[derive(Default)]
struct Output {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the proposal call lends its live output accumulator.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    if key != 0 || out.bytes.is_some() || value.len == 0 || value.len > MAX_NATIVE_NBT {
        out.invalid = true;
        return;
    }
    // SAFETY: the caller lends output bytes until the sink returns.
    out.bytes = Some(unsafe { value.bytes() }.to_vec());
}

pub(crate) fn transform(
    entry: &PaletteEntry,
    tag: &Tag,
    rotation: StructureTransform,
    position: Pos,
) -> Option<(u32, Vec<u8>)> {
    let (callback, _) = hooks(&entry.name)?;
    let bytes = fastnbt::to_bytes(tag).ok()?;
    let input = Input {
        state: entry.state()?,
        destination: position,
        axis: rotation.axis,
        turns: rotation.quarter_turns() as u8,
        nbt: abi::Str::new(&bytes),
    };
    let mut out = Output::default();
    // SAFETY: input and output accumulator live for this synchronous pure proposal.
    let state = unsafe {
        callback(
            &raw const input,
            abi::Sink {
                ctx: (&raw mut out).cast(),
                put: receive,
            },
        )
    };
    if state == REJECTED || out.invalid {
        return None;
    }
    let selector = crate::CONTENT.get()?.describe_state(state)?;
    if PaletteEntry::parse(&selector).name != entry.name {
        return None;
    }
    let bytes = out.bytes?;
    let mut tag: Tag = fastnbt::from_bytes(&bytes).ok()?;
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    let bytes = fastnbt::to_bytes(&tag).ok()?;
    (bytes.len() <= MAX_NATIVE_NBT).then_some((state, bytes))
}

pub(crate) fn settled(world: World<'_>, id: &str, position: Pos, positions: &[Pos]) {
    if let Some((_, callback)) = hooks(id) {
        // SAFETY: world and positions remain live for the synchronous notification.
        unsafe {
            callback(
                world.as_raw(),
                position,
                positions.as_ptr(),
                positions.len(),
            )
        };
    }
}
