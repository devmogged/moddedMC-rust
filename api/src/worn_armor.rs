//! Opt-in protection from ordinary native fire while four worn items qualify.
use std::sync::OnceLock;

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface};

pub struct ArmorSet<'a> {
    pub head: &'a [u8],
    pub chest: &'a [u8],
    pub legs: &'a [u8],
    pub feet: &'a [u8],
}

pub type Qualifies = fn(ArmorSet<'_>) -> bool;
static QUALIFIES: OnceLock<Qualifies> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct FireImmunity(&'static abi::ArmorSetFireImmunityV1);

pub fn require_fire_immunity() -> Result<FireImmunity, InterfaceUnavailable> {
    // SAFETY: the named v1 interface has this fixed layout.
    unsafe { require_interface(abi::ARMOR_SET_FIRE_IMMUNITY, 1) }.map(FireImmunity)
}

impl FireImmunity {
    /// Register a pure qualification predicate for a complete, matching worn set.
    /// Called with fresh equipment and no inventory lock; never retain the stack data.
    pub fn qualify(
        self,
        registry: &mut Registry<'_>,
        head: &str,
        rule: Qualifies,
    ) -> Result<(), RegistrationError> {
        QUALIFIES
            .set(rule)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the mod owns the live registrar and keeps the trampoline loaded.
        RegistrationError::from_code(unsafe {
            (self.0.qualify)(registry.reg, abi::Str::from(head), dispatch)
        })
    }
}

unsafe extern "C" fn dispatch(armor: abi::WornArmorSet) -> bool {
    guard("armor set fire immunity", false, || {
        let Some(rule) = QUALIFIES.get() else {
            return false;
        };
        // SAFETY: the host lends the immutable encoded shapes for this call.
        let armor = unsafe {
            ArmorSet {
                head: armor.head.bytes(),
                chest: armor.chest.bytes(),
                legs: armor.legs.bytes(),
                feet: armor.feet.bytes(),
            }
        };
        rule(armor)
    })
}
