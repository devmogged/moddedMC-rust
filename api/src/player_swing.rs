//! Server-initiated player hand animations.
use crate::{InterfaceUnavailable, Player, abi, require_interface};

#[derive(Clone, Copy)]
pub struct PlayerSwing(&'static abi::PlayerSwingV1);

pub fn require() -> Result<PlayerSwing, InterfaceUnavailable> {
    // SAFETY: the host advertises the complete version-one table.
    unsafe { require_interface(abi::PLAYER_SWING, 1) }.map(PlayerSwing)
}

impl PlayerSwing {
    /// Show the swing to the player and observers after a successful interaction.
    /// Returns false if the request is unavailable or a native swing policy suppresses it.
    pub fn swing(self, player: Player<'_>, main_hand: bool) -> bool {
        // SAFETY: the player is borrowed for this synchronous call.
        unsafe { (self.0.swing)(player.raw, main_hand) }
    }
}
