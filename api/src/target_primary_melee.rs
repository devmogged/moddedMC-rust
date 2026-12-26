//! Modify direct player hits against this mod's own mob kinds after the existing item-owner and equipment modifiers.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface};

/// Mod packages may use a different stateless handler for each staged mob kind.
pub trait Modifier {
    fn damage(item: &str, target_kind: &str, damage: f32) -> f32;
}

#[derive(Clone, Copy)]
pub struct TargetPrimaryMelee(&'static abi::TargetPrimaryMeleeV1);

pub fn require() -> Result<TargetPrimaryMelee, InterfaceUnavailable> {
    // SAFETY: v1 is this complete size-prefixed table.
    unsafe { require_interface(abi::TARGET_PRIMARY_MELEE, 1) }.map(TargetPrimaryMelee)
}

unsafe extern "C" fn dispatch<M: Modifier>(item: abi::Str, target: abi::Str, damage: f32) -> f32 {
    guard("target-primary melee", damage, || {
        // SAFETY: both identifiers are borrowed for this synchronous callback.
        let changed = unsafe { M::damage(item.str(), target.str(), damage) };
        if changed.is_finite() && changed >= 0.0 {
            changed
        } else {
            damage
        }
    })
}

impl TargetPrimaryMelee {
    /// Register after this mod stages the target mob. Existing generic item-owner and equipment
    /// modifiers run first; this callback receives their validated damage. For a same-owner item,
    /// skip this callback only if the generic item-owner handler actually ran. An independent
    /// equipment hit hook is not that registration; a target-only subscription still runs once.
    pub fn on_hit<M: Modifier>(
        self,
        reg: &mut Registry<'_>,
        target_kind: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and kind live through this call; the callback is static.
        RegistrationError::from_code(unsafe {
            (self.0.on_hit)(reg.reg, target_kind.into(), dispatch::<M>)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe;

    impl Modifier for Probe {
        fn damage(item: &str, target_kind: &str, original: f32) -> f32 {
            match (item, target_kind) {
                ("minecraft:iron_sword", "example:dragon") => 0.0,
                ("minecraft:stick", "example:dragon") => f32::NAN,
                _ => original,
            }
        }
    }

    #[test]
    fn bridge_preserves_argument_order_zero_and_invalid_return_fallback() {
        let hit = |item: &'static str, target: &'static str| {
            // SAFETY: both static identifiers outlive the synchronous call.
            unsafe { dispatch::<Probe>(item.into(), target.into(), 6.0) }
        };
        assert_eq!(hit("minecraft:iron_sword", "example:dragon"), 0.0);
        assert_eq!(hit("minecraft:stick", "example:dragon"), 6.0);
        assert_eq!(hit("minecraft:iron_sword", "example:other"), 6.0);
    }
}
