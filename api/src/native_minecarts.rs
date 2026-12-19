//! Register and place persistent variants of the native minecart.

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
};

const BLOCK_USE_OFFSET: usize = std::mem::offset_of!(abi::NativeMinecartsV1, enable_block_use);
const STRAIGHT_RAIL_OFFSET: usize =
    std::mem::offset_of!(abi::NativeMinecartsV1, register_straight_rail);

#[derive(Clone, Copy)]
pub struct Minecarts(InterfacePrefix<abi::NativeMinecartsV1>);

pub fn require() -> Result<Minecarts, InterfaceUnavailable> {
    // SAFETY: this is the published named v1 ABI table.
    unsafe { InterfacePrefix::require(abi::NATIVE_MINECARTS, 1, BLOCK_USE_OFFSET) }.map(Minecarts)
}

impl Minecarts {
    pub fn require_block_use(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(BLOCK_USE_OFFSET)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.enable_block_use",
                version: 1,
            })
    }

    pub fn enable_block_use(
        self,
        registry: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(BLOCK_USE_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table covers the appended field and both arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).enable_block_use).read())(registry.reg, id.into())
        })
    }

    /// Require the optional straight content rail interface.
    pub fn require_straight_rails(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(STRAIGHT_RAIL_OFFSET)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.register_straight_rail",
                version: 1,
            })
    }

    /// Opt an already staged entity block into flat rail motion and read-only passage.
    ///
    /// Every state must have `shape=east_west` or `shape=north_south`. The engine does not
    /// provide any powered-rail behavior. Revalidate the receipt on a later normal world tick
    /// before using gameplay APIs.
    pub fn register_straight_rail(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        callback: abi::NativeRailPassFn,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(STRAIGHT_RAIL_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the tail is size-checked and the registration arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_straight_rail).read())(registry.reg, id.into(), callback)
        })
    }

    /// Register a variant ID and its default displayed block.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        display: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration handle and strings are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register).read())(registry.reg, id.into(), display.into())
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
            ((&raw const (*self.0.ptr).place).read())(
                world.raw(),
                player.raw(),
                pos,
                id.into(),
                abi::Str::new(stack),
            )
        }
    }
}
