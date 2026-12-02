//! Override custom block physics, including native landing damage.
use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, s};

#[derive(Clone, Copy)]
pub struct BlockPhysics(InterfacePrefix<abi::BlockPhysicsV1>);

pub fn require() -> Result<BlockPhysics, InterfaceUnavailable> {
    // SAFETY: the original version-one prefix ends before the appended landing field.
    unsafe {
        InterfacePrefix::require(
            abi::BLOCK_PHYSICS,
            1,
            std::mem::offset_of!(abi::BlockPhysicsV1, set_landing_damage_multiplier),
        )
    }
    .map(BlockPhysics)
}

impl BlockPhysics {
    pub fn set(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        hardness: f32,
        blast_resistance: f32,
        tool_required: bool,
        sound_from: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and both strings live through the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).set).read())(
                registry.reg,
                s(block),
                hardness,
                blast_resistance,
                tool_required,
                s(sound_from),
            )
        })
    }

    pub fn require_landing_damage_multiplier(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_damage_multiplier
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Override the landing damage multiplier for every state of a staged block.
    /// Finite nonnegative values are accepted; 0 prevents damage and 1 is normal damage.
    pub fn set_landing_damage_multiplier(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        multiplier: f32,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_damage_multiplier
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and registration and block ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_landing_damage_multiplier).read())(
                registry.reg,
                s(block),
                multiplier,
            )
        })
    }
}
