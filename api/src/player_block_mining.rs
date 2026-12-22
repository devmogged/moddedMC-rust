//! Observe successful native player block removal, never reversible dig starts.
use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, require_interface,
};

pub type Observer = fn(World<'_>, Entity<'_>, Pos, u32, &[u8]);
static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct PlayerBlockMining(&'static abi::PlayerBlockMiningV1);

pub fn require() -> Result<PlayerBlockMining, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the published player_block_mining v1 table.
    unsafe { require_interface(abi::PLAYER_BLOCK_MINING, 1) }.map(PlayerBlockMining)
}

impl PlayerBlockMining {
    /// Register one observer per mod. The state is the removed state, and the
    /// tool bytes encode the main hand before the break (empty for no tool).
    /// The native cell is committed and mutation locks are no longer held.
    /// This is a notification, not a veto or a loot substitution callback.
    pub fn observe(
        self,
        registry: &mut Registry<'_>,
        observer: Observer,
    ) -> Result<(), RegistrationError> {
        OBSERVER
            .set(observer)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registrar is live and the trampoline remains loaded.
        RegistrationError::from_code(unsafe { (self.0.observe)(registry.reg, dispatch) })
    }
}

unsafe extern "C" fn dispatch(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    pos: Pos,
    state: u32,
    tool: abi::Str,
) {
    guard("committed player block mining", (), || {
        if let (Some(world), Some(player), Some(observer)) = (
            World::borrowed(raw),
            Entity::borrowed(actor),
            OBSERVER.get(),
        ) {
            // SAFETY: the host lends the canonical tool image to this callback only.
            observer(world, player, pos, state, unsafe { tool.bytes() });
        }
    });
}
