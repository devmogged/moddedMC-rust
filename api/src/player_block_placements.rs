//! Observe committed player block-item placements.

use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, require_interface,
};

pub type Observer = fn(World<'_>, Entity<'_>, Pos, u32, bool);

static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct PlayerBlockPlacements(&'static abi::PlayerBlockPlacementsV1);

pub fn require() -> Result<PlayerBlockPlacements, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the published player_block_placements v1 table.
    unsafe { require_interface(abi::PLAYER_BLOCK_PLACEMENTS, 1) }.map(PlayerBlockPlacements)
}

impl PlayerBlockPlacements {
    /// Register one observer for successful block-item placements after the hand is synced.
    /// The final argument identifies the main hand when true and the offhand when false.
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
    main_hand: bool,
) {
    guard("committed player block placement", (), || {
        if let (Some(world), Some(player), Some(observer)) = (
            World::borrowed(raw),
            Entity::borrowed(actor),
            OBSERVER.get(),
        ) {
            observer(world, player, pos, state, main_hand);
        }
    });
}
