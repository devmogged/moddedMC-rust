//! Register and place persistent variants of the native minecart.

use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World};

#[derive(Clone, Copy)]
pub struct Minecarts(&'static abi::NativeMinecartsV1);

pub fn require() -> Result<Minecarts, InterfaceUnavailable> {
    // SAFETY: this is the published named v1 ABI table.
    unsafe { crate::require_interface(abi::NATIVE_MINECARTS, 1) }.map(Minecarts)
}

impl Minecarts {
    /// Register a variant ID and its default displayed block.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        display: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration handle and strings are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, id.into(), display.into())
        })
    }

    /// Place the cart on a loaded rail. The caller debits the placing stack after success.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        pos: Pos,
        id: &str,
        stack: &[u8],
    ) -> bool {
        // SAFETY: the world, player, and stack are borrowed for the synchronous call.
        unsafe {
            (self.0.place)(
                world.raw(),
                player.raw(),
                pos,
                id.into(),
                abi::Str::new(stack),
            )
        }
    }
}
