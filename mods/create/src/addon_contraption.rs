//! Native add-on block entities stay owned by the captured body until settlement.
use std::{
    collections::HashMap,
    panic::catch_unwind,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_contraption::*, create_mounted_fluid_actors as fluid_actors},
};

use crate::{
    collider::Frame,
    contraption::{Blocks, PaletteEntry, StructureTransform},
};

type Tag = HashMap<String, Value>;
type Hooks = (TransformCallback, SettledCallback);
// The native entity writer accepts at most 64 KiB (including the NBT root).
const MAX_NATIVE_NBT: usize = 64 << 10;
static DECLARED: Mutex<Option<HashMap<String, Hooks>>> = Mutex::new(None);
static HOOKS: OnceLock<HashMap<String, Hooks>> = OnceLock::new();
static MOVEMENT_DECLARED: LazyLock<Mutex<HashMap<String, MovementEffect>>> =
    LazyLock::new(Mutex::default);
static MOVEMENT: OnceLock<HashMap<String, MovementEffect>> = OnceLock::new();
struct Rotor {
    model: String,
    casing: Option<String>,
    callback: RotorCallback,
}
static ROTORS: Mutex<Option<HashMap<String, Rotor>>> = Mutex::new(None);
static TABLE: Table = Table {
    size: size_of::<Table>(),
    declare,
    declare_movement,
    declare_rotor,
    declare_cased_rotor,
};
static FLUID_ACTORS: fluid_actors::Table = fluid_actors::Table {
    size: size_of::<fluid_actors::Table>(),
    declare: declare_fluid_actor,
};

unsafe extern "C" fn declare_rotor(
    block: abi::Str,
    model: abi::Str,
    callback: RotorCallback,
) -> bool {
    register_rotor(block, model, None, callback)
}

unsafe extern "C" fn declare_cased_rotor(
    block: abi::Str,
    model: abi::Str,
    casing: abi::Str,
    callback: RotorCallback,
) -> bool {
    register_rotor(block, model, Some(casing), callback)
}

fn register_rotor(
    block: abi::Str,
    model: abi::Str,
    casing: Option<abi::Str>,
    callback: RotorCallback,
) -> bool {
    catch_unwind(|| {
        if [block, model]
            .into_iter()
            .chain(casing)
            .any(|id| id.ptr.is_null() || !(3..=256).contains(&id.len))
        {
            return false;
        }
        // SAFETY: the registering add-on borrows both IDs for the call.
        let (block, model) = unsafe { (block.str(), model.str()) };
        // SAFETY: the optional casing ID has the same borrow as the rotor ID.
        let casing = casing.map(|id| unsafe { id.str() });
        if !block_id(block)
            || !crate::display_link::valid_resource_id(model)
            || casing.is_some_and(|id| !crate::display_link::valid_resource_id(id))
        {
            return false;
        }
        let mut rotors = ROTORS.lock().unwrap_or_else(PoisonError::into_inner);
        let specs = rotors.get_or_insert_with(HashMap::new);
        let std::collections::hash_map::Entry::Vacant(slot) = specs.entry(block.to_owned()) else {
            return false;
        };
        slot.insert(Rotor {
            model: model.to_owned(),
            casing: casing.map(str::to_owned),
            callback,
        });
        true
    })
    .unwrap_or(false)
}

#[derive(Clone, Debug)]
pub(crate) struct MountedRotor {
    state: u32,
    local: [f64; 3],
    last_position: Option<([f64; 3], i64)>,
    rpm: Option<f32>,
    angle: f32,
    model: String,
    callback: RotorCallback,
    display: crate::display_model::ModelDisplay,
    casing: Option<(String, crate::display_model::ModelDisplay)>,
}

impl MountedRotor {
    pub(crate) fn collect(blocks: &Blocks) -> HashMap<usize, Self> {
        let rotors = ROTORS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(rotors) = rotors.as_ref() else {
            return HashMap::new();
        };
        blocks
            .block_list
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let block_state = blocks.palette.get(block.palette_index())?;
                let rotor = rotors.get(&block_state.name)?;
                Some((
                    index,
                    Self {
                        state: block_state.state()?,
                        local: block.local_pos().map(|axis| f64::from(axis) + 0.5),
                        last_position: None,
                        rpm: None,
                        angle: 0.0,
                        model: rotor.model.clone(),
                        callback: rotor.callback,
                        display: crate::display_model::ModelDisplay::default(),
                        casing: rotor
                            .casing
                            .clone()
                            .map(|model| (model, Default::default())),
                    },
                ))
            })
            .collect()
    }

    pub(crate) fn replaces_block_display(&self) -> bool {
        self.casing.is_some()
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        frame: StructureTransform,
        shift: [f32; 3],
        time: i64,
    ) {
        let mut pose = frame.item_display(
            moddedmc_api::stacks::ItemDisplay {
                position: self.local,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                context: 0,
                interpolation: 1,
            },
            shift,
        );
        let (speed, elapsed) = self.last_position.map_or((0.0, 0), |(last, tick)| {
            let delta = time.saturating_sub(tick);
            let distance = pose
                .position
                .into_iter()
                .zip(last)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt();
            (distance / delta.max(1) as f64, delta.clamp(0, 20))
        });
        let mut rotor = RotorPose::default();
        // SAFETY: the declaration owns the callback while loaded and borrows this output.
        if !unsafe { (self.callback)(self.state, speed, &raw mut rotor) } {
            self.clear(world);
            return;
        }
        self.last_position = Some((pose.position, time));
        let rpm = self.rpm.get_or_insert(rotor.rpm);
        let smoothing = 1.0 - 0.95_f32.powi(elapsed as i32);
        *rpm += (rotor.rpm - *rpm) * smoothing;
        self.angle = (self.angle + *rpm * 0.3 * elapsed as f32).rem_euclid(360.0);
        let (sin, cos) = (self.angle.to_radians() * 0.5).sin_cos();
        pose.rotation = crate::steam_engine::compose(pose.rotation, rotor.rotation);
        if let Some((model, display)) = &mut self.casing {
            display.show(world, model, &pose);
        }
        pose.rotation = crate::steam_engine::compose(pose.rotation, [0.0, sin, 0.0, cos]);
        self.display.show(world, &self.model, &pose);
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        self.display.clear(world);
        if let Some((_, display)) = &mut self.casing {
            display.clear(world);
        }
        self.last_position = None;
    }
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: both tables are immutable and live for the process lifetime.
    unsafe {
        host.publish(reg, NAME, VERSION, (&raw const TABLE).cast())?;
        host.publish(
            reg,
            fluid_actors::NAME,
            fluid_actors::VERSION,
            (&raw const FLUID_ACTORS).cast(),
        )
    }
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
        if !block_id(id) {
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

fn block_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && !path.is_empty()
        && !matches!(namespace, "minecraft" | "create")
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

unsafe extern "C" fn declare_movement(id: abi::Str, callback: MovementCallback) -> bool {
    register_movement(id, MovementEffect::Observe(callback))
}

unsafe extern "C" fn declare_fluid_actor(id: abi::Str, callback: fluid_actors::Callback) -> bool {
    register_movement(id, MovementEffect::Fluid(callback))
}

#[derive(Clone, Copy, Debug)]
enum MovementEffect {
    Observe(MovementCallback),
    Fluid(fluid_actors::Callback),
}

fn register_movement(id: abi::Str, callback: MovementEffect) -> bool {
    catch_unwind(|| {
        if id.ptr.is_null() || !(3..=256).contains(&id.len) {
            return false;
        }
        // SAFETY: the provider lends the block ID for this call.
        let id = unsafe { id.str() };
        let mut declared = MOVEMENT_DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !block_id(id) || MOVEMENT.get().is_some() {
            return false;
        }
        if let Some(&old) = declared.get(id) {
            return match (old, callback) {
                (MovementEffect::Observe(a), MovementEffect::Observe(b)) => {
                    std::ptr::fn_addr_eq(a, b)
                }
                (MovementEffect::Fluid(a), MovementEffect::Fluid(b)) => std::ptr::fn_addr_eq(a, b),
                _ => false,
            };
        }
        declared.insert(id.to_owned(), callback);
        true
    })
    .unwrap_or(false)
}

#[derive(Clone, Debug)]
pub(crate) struct MovingBlock {
    index: usize,
    state: u32,
    nbt: Vec<u8>,
    callback: MovementEffect,
}

pub(crate) fn has_movement(blocks: &mut Blocks) -> bool {
    !blocks
        .movement_effects
        .get_or_insert_with(|| {
            let effects = MOVEMENT.get_or_init(|| {
                std::mem::take(
                    &mut *MOVEMENT_DECLARED
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner),
                )
            });
            if effects.is_empty() {
                return Vec::new();
            }
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    let entry = blocks.palette.get(block.palette_index())?;
                    let callback = *effects.get(&entry.name)?;
                    let nbt = block
                        .nbt
                        .as_ref()
                        .map(fastnbt::to_bytes)
                        .transpose()
                        .ok()?
                        .unwrap_or_default();
                    let state = entry.state()?;
                    Some(MovingBlock {
                        index,
                        state,
                        nbt,
                        callback,
                    })
                })
                .collect()
        })
        .is_empty()
}

pub(crate) fn movement_effects(
    blocks: &mut Blocks,
    world: World<'_>,
    before: Frame,
    after: Frame,
) -> bool {
    if !has_movement(blocks) {
        return false;
    }
    let actors = blocks.movement_effects.take().unwrap_or_default();
    let mut changed = false;
    for actor in &actors {
        let Some(block) = blocks.block_list.get(actor.index) else {
            continue;
        };
        let Some(entry) = blocks.palette.get(block.palette_index()) else {
            continue;
        };
        if blocks.disabled_actors.disables(&entry.name) {
            continue;
        }
        let [x, y, z] = block.local_pos().map(|axis| f64::from(axis) + 0.5);
        let old = before.to_world([x, y, z]);
        let center = after.to_world([x, y, z]);
        let above = after.to_world([x, y + 1.0, z]);
        let input = MovementInput {
            state: actor.state,
            center,
            up: std::array::from_fn(|axis| above[axis] - center[axis]),
            displacement: std::array::from_fn(|axis| center[axis] - old[axis]),
            nbt: abi::Str::new(&actor.nbt),
        };
        match actor.callback {
            // SAFETY: the input, NBT and world are borrowed for this call.
            MovementEffect::Observe(callback) => unsafe {
                callback(world.as_raw(), &raw const input)
            },
            MovementEffect::Fluid(callback) => {
                let mut storage = ActorStorage {
                    blocks,
                    changed: false,
                };
                let input = fluid_actors::TickInput {
                    center: abi::Vec3(center),
                    state: actor.state,
                    storage: (&raw mut storage).cast(),
                    insert: insert_fluid,
                };
                // SAFETY: the actor borrows the world and storage until it returns.
                unsafe { callback(world.as_raw(), &raw const input) };
                changed |= storage.changed;
            }
        }
    }
    blocks.movement_effects = Some(actors);
    changed
}

struct ActorStorage<'a> {
    blocks: &'a mut Blocks,
    changed: bool,
}

unsafe extern "C" fn insert_fluid(
    storage: *mut std::ffi::c_void,
    fluid: abi::Str,
    amount: u32,
    simulate: bool,
) -> u32 {
    catch_unwind(std::panic::AssertUnwindSafe(|| {
        if fluid.ptr.is_null() || !(3..=256).contains(&fluid.len) || amount == 0 {
            return 0;
        }
        // SAFETY: the ABI lends the ID, and storage is the current ActorStorage supplied above.
        let (Ok(id), storage) = (unsafe {
            (
                std::str::from_utf8(fluid.bytes()),
                storage.cast::<ActorStorage<'_>>().as_mut(),
            )
        }) else {
            return 0;
        };
        let Some(storage) = storage.filter(|_| crate::display_link::valid_resource_id(id)) else {
            return 0;
        };
        let fluid = crate::fluids::pipe_connection::FluidStack {
            id: id.into(),
            amount,
            components: None,
        };
        let accepted = crate::fluids::mounted_transfer::insert(storage.blocks, &fluid, simulate);
        storage.changed |= !simulate && accepted > 0;
        accepted
    }))
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fluid_actor_simulates_and_persists_only_the_accepted_volume() {
        let mut blocks = Blocks::default();
        let tank = blocks.push(
            Pos { x: 0, y: 0, z: 0 },
            PaletteEntry::parse("create:fluid_tank"),
            &mut HashMap::new(),
        );
        tank.nbt = Some(HashMap::new());
        let mut storage = ActorStorage {
            blocks: &mut blocks,
            changed: false,
        };
        let input = fluid_actors::TickInput {
            center: abi::Vec3([0.5; 3]),
            state: 0,
            storage: (&raw mut storage).cast(),
            insert: insert_fluid,
        };
        let insert = |fluid: &str, amount, simulate| {
            // SAFETY: the fixture keeps storage and the fluid ID live for each call.
            unsafe { (input.insert)(input.storage, fluid.into(), amount, simulate) }
        };
        assert_eq!(insert("minecraft:water", 9000, true), 8000);
        assert!(!storage.changed);
        assert!(crate::fluids::mounted_tank::first_fluid(storage.blocks).is_none());
        assert_eq!(insert("minecraft:water", 9000, false), 8000);
        assert!(storage.changed);
        assert_eq!(insert("minecraft:lava", 1000, false), 0);
        let fluid = crate::fluids::mounted_tank::first_fluid(storage.blocks).unwrap();
        assert_eq!((fluid.id.as_str(), fluid.amount), ("minecraft:water", 8000));
    }
}
