//! Mod-global player damage veto and previous damage source.
use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard,
};

#[derive(Clone, Copy)]
pub struct PlayerDamage(InterfacePrefix<abi::PlayerDamageV1>);

/// Attributed entities borrowed for the hit's callback.
#[derive(Clone, Copy)]
pub struct DamageSource<'a> {
    pub damage_type: &'a str,
    pub direct: Option<Entity<'a>>,
    pub causing: Option<Entity<'a>>,
    /// Incoming damage before difficulty scaling or armor.
    pub amount: f32,
}

/// Return true to veto the incoming hit before damage processing.
pub type PreDamageWithSource = fn(World<'_>, Player<'_>, DamageSource<'_>) -> bool;
static SOURCE_CALLBACK: OnceLock<PreDamageWithSource> = OnceLock::new();

/// Return true to veto the incoming hit before damage processing.
pub type PreDamage = fn(World<'_>, Player<'_>, &str) -> bool;
static CALLBACK: OnceLock<PreDamage> = OnceLock::new();

pub fn require() -> Result<PlayerDamage, InterfaceUnavailable> {
    content::require()?;
    let prefix = std::mem::offset_of!(abi::PlayerDamageV1, on_pre_damage_with_source);
    // SAFETY: the named interface matches this layout and the legacy prefix is size checked.
    unsafe { InterfacePrefix::require(abi::PLAYER_DAMAGE, 1, prefix) }.map(PlayerDamage)
}

impl PlayerDamage {
    /// Require the source-aware callback and initialize borrowed entity access.
    pub fn require_source(self) -> Result<Self, InterfaceUnavailable> {
        entities::require()?;
        self.0
            .upto(std::mem::offset_of!(
                abi::PlayerDamageV1,
                on_pre_damage_with_source
            ))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:player_damage.on_pre_damage_with_source",
                version: 1,
            })?;
        Ok(self)
    }

    pub fn on_pre_damage_with_source(
        self,
        registry: &mut Registry<'_>,
        callback: PreDamageWithSource,
    ) -> Result<(), RegistrationError> {
        self.require_source()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        SOURCE_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the field is size checked and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_damage_with_source).read())(
                registry.reg,
                dispatch_with_source,
            )
        })
    }

    pub fn on_pre_damage(
        self,
        registry: &mut Registry<'_>,
        callback: PreDamage,
    ) -> Result<(), RegistrationError> {
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration and trampoline are live for their required lifetimes.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_pre_damage).read())(registry.reg, dispatch)
        })
    }

    /// The previous accepted damage's registry key, absent after 40 ticks.
    pub fn last_damage_type(self, player: &Player<'_>) -> Option<String> {
        let mut bytes = Vec::new();
        // SAFETY: the player and sink are borrowed for this synchronous call.
        if !unsafe {
            ((&raw const (*self.0.ptr).last_damage_type).read())(
                player.raw,
                content::sink(&mut bytes),
            )
        } {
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

unsafe extern "C" fn dispatch_with_source(
    world: abi::WorldRef,
    player: abi::PlayerRef,
    source: abi::PlayerDamageSource,
) -> bool {
    guard("attributed player pre-damage", false, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Player::new(player),
            SOURCE_CALLBACK.get(),
        ) else {
            return false;
        };
        callback(
            world,
            player,
            DamageSource {
                // SAFETY: the damage key is borrowed until this callback returns.
                damage_type: unsafe { source.damage_type.str() },
                direct: Entity::borrowed(source.direct),
                causing: Entity::borrowed(source.causing),
                amount: source.amount,
            },
        )
    })
}
