//! Deferred loot chests in newly generated structure pieces.
use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct PieceChests(&'static abi::WorldgenPieceChestsV1);

pub fn require() -> Result<PieceChests, InterfaceUnavailable> {
    // SAFETY: this is the published piece chest v1 interface.
    unsafe { require_interface(abi::WORLDGEN_PIECE_CHESTS, 1) }.map(PieceChests)
}

impl PieceChests {
    /// Reserve a local position before the piece builds its walls. The caller
    /// must choose a spot that stays clear. Currently supports minecraft:swamp_hut.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        piece: &str,
        local: Pos,
        loot_table: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration handle and strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, s(piece), local, s(loot_table))
        })
    }
}
