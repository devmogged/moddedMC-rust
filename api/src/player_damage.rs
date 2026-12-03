//! Mod-global player damage veto and previous damage source.
use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    guard, require_interface,
};

#[derive(Clone, Copy)]
pub struct PlayerDamage(&'static abi::PlayerDamageV1);

/// Return true to veto the incoming hit before damage processing.
pub type PreDamage = fn(World<'_>, Player<'_>, &str) -> bool;
static CALLBACK: OnceLock<PreDamage> = OnceLock::new();

pub fn require() -> Result<PlayerDamage, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published table for the named interface.
    unsafe { require_interface(abi::PLAYER_DAMAGE, 1) }.map(PlayerDamage)
}

impl PlayerDamage {
    pub fn on_pre_damage(
        self,
        registry: &mut Registry<'_>,
        callback: PreDamage,
    ) -> Result<(), RegistrationError> {
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration and trampoline are live for their required lifetimes.
        RegistrationError::from_code(unsafe { (self.0.on_pre_damage)(registry.reg, dispatch) })
    }

    /// The previous accepted damage's registry key, absent after 40 ticks.
    pub fn last_damage_type(self, player: &Player<'_>) -> Option<String> {
        let mut bytes = Vec::new();
        // SAFETY: the player and sink are borrowed for this synchronous call.
        if !unsafe { (self.0.last_damage_type)(player.raw, content::sink(&mut bytes)) } {
            return None;
        }
        String::from_utf8(bytes).ok()
    }
}

unsafe extern "C" fn dispatch(
    world: abi::WorldRef,
    player: abi::PlayerRef,
    damage: abi::Str,
) -> bool {
    guard("player pre-damage", false, || {
        let (Some(world), Some(player), Some(callback)) =
            (World::borrowed(world), Player::new(player), CALLBACK.get())
        else {
            return false;
        };
        // SAFETY: the damage key is borrowed from the host until this callback returns.
        callback(world, player, unsafe { damage.str() })
    })
}
