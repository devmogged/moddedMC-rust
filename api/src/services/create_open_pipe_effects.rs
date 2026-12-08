//! Effects that consume fluid transferred into an open Create pipe.
use crate::{InterfaceUnavailable, abi, content::World, services};

pub const NAME: &str = "create:open_pipe_effects";
pub const VERSION: u32 = 1;

/// Return true after consuming the entire amount in millibuckets.
pub type Consume = unsafe extern "C" fn(abi::WorldRef, abi::CollisionBox, u32) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, Consume) -> bool,
}

pub trait OpenPipeEffect {
    /// Apply an admitted open-end transfer. False leaves the fluid available to its source.
    fn consume(world: World<'_>, area: abi::CollisionBox, amount: u32) -> bool;
}

#[derive(Clone, Copy)]
pub struct OpenPipeEffects(&'static Table);

pub fn require() -> Result<OpenPipeEffects, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the complete immutable table.
    unsafe { services::require(NAME, VERSION) }.map(OpenPipeEffects)
}

impl OpenPipeEffects {
    pub fn declare<B: OpenPipeEffect>(self, fluid: &str) -> bool {
        unsafe extern "C" fn consume<B: OpenPipeEffect>(
            world: abi::WorldRef,
            area: abi::CollisionBox,
            amount: u32,
        ) -> bool {
            crate::guard("open pipe effect", false, || {
                World::borrowed(world).is_some_and(|world| B::consume(world, area, amount))
            })
        }
        // SAFETY: the fluid id is borrowed synchronously and the callback is static.
        unsafe { (self.0.declare)(fluid.into(), consume::<B>) }
    }
}
