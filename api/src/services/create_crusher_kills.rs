//! Living entities killed between Create crushing wheels, and ejecting stacks from a controller.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:crusher_kills";
pub const VERSION: u32 = 1;

/// A living entity died from crush damage. `facing` is the controller's output direction and
/// `experience` the entity's experience reward.
pub type Killed = unsafe extern "C" fn(abi::WorldRef, Pos, u8, u32);

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Add an observer before worlds open.
    pub observe: unsafe extern "C" fn(Killed) -> bool,
    /// Eject a saved `ItemStack` from the controller's output, marked to bypass that controller.
    pub eject: unsafe extern "C" fn(abi::WorldRef, Pos, u8, abi::Str) -> bool,
}

pub trait CrusherKill {
    fn killed(world: World<'_>, controller: Pos, facing: u8, experience: u32);
}

#[derive(Clone, Copy)]
pub struct CrusherKills(&'static Table);

pub fn require() -> Result<CrusherKills, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the complete immutable table.
    unsafe { services::require(NAME, VERSION) }.map(CrusherKills)
}

impl CrusherKills {
    pub fn observe<K: CrusherKill>(self) -> bool {
        unsafe extern "C" fn killed<K: CrusherKill>(
            world: abi::WorldRef,
            controller: Pos,
            facing: u8,
            experience: u32,
        ) {
            crate::guard("crusher kill", (), || {
                if let Some(world) = World::borrowed(world) {
                    K::killed(world, controller, facing, experience);
                }
            });
        }
        // SAFETY: the callback is static.
        unsafe { (self.0.observe)(killed::<K>) }
    }

    pub fn eject(self, world: World<'_>, controller: Pos, facing: u8, stack: &[u8]) -> bool {
        // SAFETY: the world and stack are borrowed for the call.
        unsafe { (self.0.eject)(world.raw(), controller, facing, abi::Str::new(stack)) }
    }
}
