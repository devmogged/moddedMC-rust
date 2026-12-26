//! Opt-in protection from ordinary native fire while four worn items qualify.
use std::sync::OnceLock;

use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface};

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

pub type FluidAdjustment = fn(&str, &mut abi::WornFluidFrame) -> bool;
static ADJUST_FLUID: OnceLock<FluidAdjustment> = OnceLock::new();

pub type SwimStartVeto = fn(&str) -> bool;
static BLOCK_SWIM_START: OnceLock<SwimStartVeto> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct FluidMotion(InterfacePrefix<abi::WornFluidMotionV1>);

pub fn require_fluid_motion() -> Result<FluidMotion, InterfaceUnavailable> {
    // SAFETY: the original v1 travel prefix is unchanged before the optional member.
    unsafe {
        InterfacePrefix::require(
            abi::WORN_FLUID_MOTION,
            1,
            std::mem::offset_of!(abi::WornFluidMotionV1, block_swim_start),
        )
    }
    .map(FluidMotion)
}

impl FluidMotion {
    pub fn require_swim_start(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::WornFluidMotionV1, block_swim_start))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:worn_fluid_motion.block_swim_start",
                version: 1,
            })
    }

    /// Called only for a new native water swim, after ordinary admission. No movement edits.
    pub fn block_swim_start(
        self,
        registry: &mut Registry<'_>,
        rule: SwimStartVeto,
    ) -> Result<(), RegistrationError> {
        let api = self.0
            .upto(std::mem::offset_of!(abi::WornFluidMotionV1, block_swim_start))
            .ok_or(RegistrationError::InvalidDefinition)?;
        BLOCK_SWIM_START
            .set(rule)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: optional member is size checked, registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).block_swim_start).read())(registry.reg, dispatch_swim_start)
        })
    }

    pub fn adjust(
        self,
        registry: &mut Registry<'_>,
        rule: FluidAdjustment,
    ) -> Result<(), RegistrationError> {
        ADJUST_FLUID
            .set(rule)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the mod owns the live registrar and keeps the trampoline loaded.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).adjust).read())(registry.reg, dispatch_fluid)
        })
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn swim_start_is_an_append_only_v1_suffix() {
    assert_eq!(std::mem::offset_of!(abi::WornFluidMotionV1, adjust), 8);
    assert_eq!(std::mem::offset_of!(abi::WornFluidMotionV1, block_swim_start), 16);
    assert_eq!(size_of::<abi::WornFluidMotionV1>(), 24);
    assert_eq!(abi::WORN_FLUID_WATER_BEFORE_TRAVEL, 0);
    assert_eq!(abi::WORN_FLUID_LAVA_AFTER_MOVE, 1);
}

unsafe extern "C" fn dispatch_swim_start(feet: abi::Str) -> bool {
    guard("worn fluid swim start", false, || {
        let Some(rule) = BLOCK_SWIM_START.get() else {
            return false;
        };
        // SAFETY: the host lends the actual UTF-8 footwear identifier for this call.
        rule(unsafe { feet.str() })
    })
}

unsafe extern "C" fn dispatch_fluid(feet: abi::Str, frame: *mut abi::WornFluidFrame) -> bool {
    guard("worn fluid travel", false, || {
        let Some(rule) = ADJUST_FLUID.get() else {
            return false;
        };
        // SAFETY: the host lends the feet identifier and gives us exclusive frame access.
        let Some(frame) = (unsafe { frame.as_mut() }) else {
            return false;
        };
        // SAFETY: the host lends the UTF-8 footwear identifier for this call.
        let feet = unsafe { feet.str() };
        rule(feet, frame)
    })
}
