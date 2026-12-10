//! Synchronous native living knockback policy, before resistance and velocity integration.
use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard,
};

#[derive(Clone, Copy)]
pub struct LivingKnockback(InterfacePrefix<abi::LivingKnockbackV1>);

/// Read-only policy receiving the original strength and the current composed strength.
/// The credited attacker may be absent. Returning current leaves the hit unchanged.
pub type Strength = fn(World<'_>, Entity<'_>, Option<Entity<'_>>, f64, f64) -> f64;
static CALLBACK: OnceLock<Strength> = OnceLock::new();

pub fn require() -> Result<LivingKnockback, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: this named interface has the checked V1 layout.
    unsafe {
        InterfacePrefix::require(
            abi::LIVING_KNOCKBACK,
            1,
            size_of::<abi::LivingKnockbackV1>(),
        )
    }
    .map(LivingKnockback)
}

impl LivingKnockback {
    pub fn on_strength(
        self,
        registry: &mut Registry<'_>,
        callback: Strength,
    ) -> Result<(), RegistrationError> {
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the full interface prefix was checked, registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_strength).read())(registry.reg, dispatch)
        })
    }
}

unsafe extern "C" fn dispatch(
    world: abi::WorldRef,
    victim: abi::EntityRef,
    credit: abi::EntityRef,
    original: f64,
    current: f64,
) -> f64 {
    guard("living knockback strength", current, || {
        let (Some(world), Some(victim), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(victim),
            CALLBACK.get(),
        ) else {
            return current;
        };
        callback(world, victim, Entity::borrowed(credit), original, current)
    })
}
