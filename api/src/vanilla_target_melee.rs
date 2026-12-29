//! Modify direct player hits with vanilla items against this mod's own mob kinds.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface};

/// Mod packages may use a different stateless handler for each staged mob kind.
pub trait Modifier {
    fn damage(item: &str, target_kind: &str, damage: f32) -> f32;
}

#[derive(Clone, Copy)]
pub struct VanillaTargetMelee(&'static abi::VanillaTargetMeleeV1);

pub fn require() -> Result<VanillaTargetMelee, InterfaceUnavailable> {
    // SAFETY: v1 is this complete size-prefixed table.
    unsafe { require_interface(abi::VANILLA_TARGET_MELEE, 1) }.map(VanillaTargetMelee)
}

unsafe extern "C" fn dispatch<M: Modifier>(item: abi::Str, target: abi::Str, damage: f32) -> f32 {
    guard("vanilla-target melee", damage, || {
        // SAFETY: both identifiers are borrowed for this synchronous callback.
        let changed = unsafe { M::damage(item.str(), target.str(), damage) };
        if changed.is_finite() && changed >= 0.0 {
            changed
        } else {
            damage
        }
    })
}

impl VanillaTargetMelee {
    /// Must follow this mod's registration of the target mob. Attacks using custom
    /// items keep their item owner's independent melee path.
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
