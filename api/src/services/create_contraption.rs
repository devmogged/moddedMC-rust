//! Native add-on block transformations and post-placement notifications.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfacePrefix, InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:contraption_hooks";
pub const VERSION: u32 = 1;
pub const REJECTED: u32 = u32::MAX;

#[repr(C)]
pub struct Input {
    pub state: u32,
    pub destination: Pos,
    /// X=0, Y=1, Z=2; right-handed quarter turns in 0..=3.
    pub axis: u8,
    pub turns: u8,
    pub nbt: abi::Str,
}

/// Return the replacement state and emit exactly one complete NBT compound at key zero.
pub type TransformCallback = unsafe extern "C" fn(*const Input, abi::Sink) -> u32;
/// All positions belong to the successfully placed body, excluding its controller.
pub type SettledCallback = unsafe extern "C" fn(abi::WorldRef, Pos, *const Pos, usize);

#[repr(C)]
pub struct MovementInput {
    pub state: u32,
    /// World-space center of the captured cell.
    pub center: [f64; 3],
    /// World-space direction of the captured cell's local up axis.
    pub up: [f64; 3],
    /// World-space movement of the cell center since the previous tick.
    pub displacement: [f64; 3],
    pub nbt: abi::Str,
}

pub type MovementCallback = unsafe extern "C" fn(abi::WorldRef, *const MovementInput);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RotorPose {
    /// Local orientation of the unspun model, which spins around local Y.
    pub rotation: [f32; 4],
    pub rpm: f32,
}

pub type RotorCallback = unsafe extern "C" fn(u32, f64, *mut RotorPose) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, TransformCallback, SettledCallback) -> bool,
    pub declare_movement: unsafe extern "C" fn(abi::Str, MovementCallback) -> bool,
    pub declare_rotor: unsafe extern "C" fn(abi::Str, abi::Str, RotorCallback) -> bool,
    pub declare_cased_rotor:
        unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, RotorCallback) -> bool,
}

pub struct Offer<'a> {
    pub state: u32,
    pub destination: Pos,
    pub axis: u8,
    pub turns: u8,
    pub nbt: &'a [u8],
}

pub struct Replacement {
    pub state: u32,
    pub nbt: Vec<u8>,
}

pub type Transform = fn(Offer<'_>) -> Option<Replacement>;
pub type Settled = fn(World<'_>, Pos, &[Pos]);
static CALLBACKS: OnceLock<(Transform, Settled)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Hooks(InterfacePrefix<Table>);

pub fn require() -> Result<Hooks, InterfaceUnavailable> {
    // SAFETY: immutable process-lifetime v1 service table.
    unsafe {
        InterfacePrefix::require(NAME, VERSION, std::mem::offset_of!(Table, declare_movement))
    }
    .map(Hooks)
}

pub struct Movement<'a> {
    pub state: u32,
    pub center: [f64; 3],
    pub up: [f64; 3],
    pub displacement: [f64; 3],
    pub nbt: &'a [u8],
}

pub type MoveEffect = for<'a> fn(World<'a>, Movement<'a>);
static MOVEMENT: OnceLock<MoveEffect> = OnceLock::new();
type Rotor = fn(u32, f64) -> Option<RotorPose>;
static ROTOR: OnceLock<Rotor> = OnceLock::new();

impl Hooks {
    /// Attach a rotating model to the block while a Create body carries it.
    pub fn declare_rotor(self, block: &str, model: &str, pose: Rotor) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, declare_rotor)) else {
            return false;
        };
        if !std::ptr::fn_addr_eq(*ROTOR.get_or_init(|| pose), pose) {
            return false;
        }
        // SAFETY: the provider copies the strings and the trampoline lives until unloading.
        unsafe { ((&raw const (*table).declare_rotor).read())(block.into(), model.into(), rotor) }
    }

    /// Replace the carried block display with a casing and rotor in the same local orientation.
    pub fn declare_cased_rotor(self, block: &str, model: &str, casing: &str, pose: Rotor) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, declare_cased_rotor))
        else {
            return false;
        };
        if !std::ptr::fn_addr_eq(*ROTOR.get_or_init(|| pose), pose) {
            return false;
        }
        // SAFETY: the provider copies the strings and the trampoline lives until unloading.
        unsafe {
            ((&raw const (*table).declare_cased_rotor).read())(
                block.into(),
                model.into(),
                casing.into(),
                rotor,
            )
        }
    }

    /// Declare a native block-entity ID before worlds load. One dispatcher pair
    /// per add-on. Transform is pure; settled may inspect/update the add-on's
    /// own world data but must not reenter Create. Never retain borrowed data.
    pub fn declare(self, block: &str, transform: Transform, settled: Settled) -> bool {
        let &(old_transform, old_settled) = CALLBACKS.get_or_init(|| (transform, settled));
        if !std::ptr::fn_addr_eq(old_transform, transform)
            || !std::ptr::fn_addr_eq(old_settled, settled)
        {
            return false;
        }
        // SAFETY: the block ID is lent synchronously; trampolines are permanent.
        unsafe {
            ((&raw const (*self.0.ptr).declare).read())(abi::Str::from(block), propose, notify)
        }
    }

    /// Observe each tick of a captured block on a moving body. The callback may
    /// emit effects without reentering Create. It cannot retain the supplied handles.
    pub fn declare_movement(self, block: &str, effect: MoveEffect) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, declare_movement)) else {
            return false;
        };
        if !std::ptr::fn_addr_eq(*MOVEMENT.get_or_init(|| effect), effect) {
            return false;
        }
        // SAFETY: the appended field is present and the block ID is borrowed.
        unsafe { ((&raw const (*table).declare_movement).read())(block.into(), movement) }
    }
}

unsafe extern "C" fn rotor(state: u32, speed: f64, out: *mut RotorPose) -> bool {
    let Ok(Some(pose)) = catch_unwind(|| ROTOR.get().and_then(|pose| pose(state, speed))) else {
        return false;
    };
    if out.is_null() || !pose.rpm.is_finite() || !pose.rotation.into_iter().all(f32::is_finite) {
        return false;
    }
    // SAFETY: the service supplies an exclusive RotorPose output for this call.
    unsafe { out.write(pose) };
    true
}

unsafe extern "C" fn movement(raw: abi::WorldRef, input: *const MovementInput) {
    // SAFETY: the provider lends the input during the synchronous call.
    let (Some(input), Some(effect)) = (unsafe { input.as_ref() }, MOVEMENT.get()) else {
        return;
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the provider lends both the world and the NBT for this call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                effect(
                    world,
                    Movement {
                        state: input.state,
                        center: input.center,
                        up: input.up,
                        displacement: input.displacement,
                        nbt: input.nbt.bytes(),
                    },
                )
            })
        }
    }));
}

unsafe extern "C" fn propose(input: *const Input, sink: abi::Sink) -> u32 {
    // SAFETY: the provider lends the input and its bytes during the call.
    let (Some(input), Some(&(transform, _))) = (unsafe { input.as_ref() }, CALLBACKS.get()) else {
        return REJECTED;
    };
    let result = catch_unwind(|| {
        transform(Offer {
            state: input.state,
            destination: input.destination,
            axis: input.axis,
            turns: input.turns,
            // SAFETY: the provider lends this compound until the callback returns.
            nbt: unsafe { input.nbt.bytes() },
        })
    });
    let Ok(Some(replacement)) = result else {
        return REJECTED;
    };
    // SAFETY: the provider copies the output synchronously.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&replacement.nbt)) };
    replacement.state
}

unsafe extern "C" fn notify(raw: abi::WorldRef, pos: Pos, positions: *const Pos, len: usize) {
    let Some(&(_, settled)) = CALLBACKS.get() else {
        return;
    };
    if positions.is_null() || len == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the provider lends a nonempty positions array and live world for this call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                settled(world, pos, std::slice::from_raw_parts(positions, len));
            })
        };
    }));
}
