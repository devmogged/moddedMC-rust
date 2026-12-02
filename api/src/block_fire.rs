//! Native fire behavior for custom blocks.
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct BlockFire(&'static abi::BlockFireV1);

pub fn require() -> Result<BlockFire, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::BLOCK_FIRE, 1) }.map(BlockFire)
}

impl BlockFire {
    pub fn set(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        spread_chance: u16,
        burn_chance: u16,
        ignited_by_lava: bool,
        infinite_burn: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registry and block identifier are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set)(
                registry.reg,
                s(block),
                spread_chance,
                burn_chance,
                ignited_by_lava,
                infinite_burn,
            )
        })
    }
}
