//! Synchronous fluid insertion into the tanks carried by a Create contraption.
use std::{ffi::c_void, marker::PhantomData};

use crate::{InterfaceUnavailable, abi, content::World, services};

pub const NAME: &str = "create:mounted_fluid_actors";
pub const VERSION: u32 = 1;

pub type Insert = unsafe extern "C" fn(*mut c_void, abi::Str, u32, bool) -> u32;

#[repr(C)]
pub struct TickInput {
    pub center: abi::Vec3,
    pub state: u32,
    pub storage: *mut c_void,
    pub insert: Insert,
}

pub type Callback = unsafe extern "C" fn(abi::WorldRef, *const TickInput);

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, Callback) -> bool,
}

pub struct MountedFluids<'a> {
    storage: *mut c_void,
    insert: Insert,
    borrow: PhantomData<&'a mut ()>,
}

impl MountedFluids<'_> {
    /// Return the accepted mB of a component-free fluid. Simulation leaves all tanks untouched.
    pub fn insert(&mut self, fluid: &str, amount: u32, simulate: bool) -> u32 {
        // SAFETY: the provider lends the storage for the actor callback's lifetime.
        unsafe { (self.insert)(self.storage, fluid.into(), amount, simulate) }
    }
}

pub trait MountedFluidActor {
    /// Runs during the body's tick. The callback must not reenter Create.
    fn tick(world: World<'_>, state: u32, center: [f64; 3], fluids: MountedFluids<'_>);
}

#[derive(Clone, Copy)]
pub struct Actors(&'static Table);

pub fn require() -> Result<Actors, InterfaceUnavailable> {
    // SAFETY: the name and version identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Actors)
}

impl Actors {
    pub fn declare<A: MountedFluidActor>(self, block: &str) -> bool {
        unsafe extern "C" fn tick<A: MountedFluidActor>(
            raw: abi::WorldRef,
            input: *const TickInput,
        ) {
            crate::guard("mounted fluid actor", (), || {
                // SAFETY: the provider lends the input and storage for this call.
                let (Some(world), Some(input)) = (World::borrowed(raw), unsafe { input.as_ref() })
                else {
                    return;
                };
                A::tick(
                    world,
                    input.state,
                    input.center.0,
                    MountedFluids {
                        storage: input.storage,
                        insert: input.insert,
                        borrow: PhantomData,
                    },
                );
            });
        }
        // SAFETY: the block ID is borrowed synchronously and the callback is static.
        unsafe { (self.0.declare)(block.into(), tick::<A>) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn v1_layout() {
        assert_eq!(offset_of!(Table, size), 0);
        assert_eq!(offset_of!(Table, declare), size_of::<usize>());
        assert_eq!(size_of::<Table>(), 2 * size_of::<usize>());
        assert_eq!(offset_of!(TickInput, center), 0);
        assert_eq!(offset_of!(TickInput, state), 24);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(offset_of!(TickInput, storage), 32);
            assert_eq!(offset_of!(TickInput, insert), 40);
            assert_eq!(size_of::<TickInput>(), 48);
        }
    }
}
