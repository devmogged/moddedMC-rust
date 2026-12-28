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

/// Exact direct and causing entities from this native hit; never a victim's old credit.
pub type StrengthWithSource =
    fn(World<'_>, Entity<'_>, Option<Entity<'_>>, Option<Entity<'_>>, f64, f64) -> f64;
static SOURCE_CALLBACK: OnceLock<StrengthWithSource> = OnceLock::new();

pub fn require() -> Result<LivingKnockback, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: the original V1 prefix remains valid before the optional source-aware member.
    unsafe {
        InterfacePrefix::require(
            abi::LIVING_KNOCKBACK,
            1,
            std::mem::offset_of!(abi::LivingKnockbackV1, on_strength_with_source),
        )
    }
    .map(LivingKnockback)
}

impl LivingKnockback {
    pub fn require_source(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::LivingKnockbackV1,
                on_strength_with_source
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:living_knockback.on_strength_with_source",
                version: 1,
            })
    }

    /// Observe the actual direct and causing entities before resistance and motion integration.
    /// Returning `current` leaves this particular native living knockback unchanged.
    pub fn on_strength_with_source(
        self,
        registry: &mut Registry<'_>,
        callback: StrengthWithSource,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::LivingKnockbackV1,
                on_strength_with_source
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        SOURCE_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the optional member is size checked, and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_strength_with_source).read())(registry.reg, dispatch_source)
        })
    }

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

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn source_member_is_an_append_only_v1_suffix() {
    assert_eq!(std::mem::offset_of!(abi::LivingKnockbackV1, on_strength), 8);
    assert_eq!(
        std::mem::offset_of!(abi::LivingKnockbackV1, on_strength_with_source),
        16
    );
    assert_eq!(size_of::<abi::LivingKnockbackV1>(), 24);
}

unsafe extern "C" fn dispatch_source(
    world: abi::WorldRef,
    victim: abi::EntityRef,
    direct: abi::EntityRef,
    causing: abi::EntityRef,
    original: f64,
    current: f64,
) -> f64 {
    guard("source-aware living knockback strength", current, || {
        let (Some(world), Some(victim), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(victim),
            SOURCE_CALLBACK.get(),
        ) else {
            return current;
        };
        callback(
            world,
            victim,
            Entity::borrowed(direct),
            Entity::borrowed(causing),
            original,
            current,
        )
    })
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
