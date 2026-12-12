//! Read immutable block state properties from live or generation callbacks.
use std::mem::MaybeUninit;

use crate::{InterfaceUnavailable, abi, require_interface};

#[derive(Clone, Copy)]
pub struct StateProperties(&'static abi::BlockStatePropertiesV1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Properties {
    /// Vanilla note block instrument key, e.g. `basedrum`.
    pub instrument: &'static str,
    pub map_color: u8,
    pub replaceable: bool,
    pub liquid: bool,
    sturdy_faces: u8,
}

impl Properties {
    /// Down, up, north, south, west, east in vanilla direction order.
    pub fn face_sturdy(self, face: u8) -> bool {
        face < 6 && self.sturdy_faces & (1 << face) != 0
    }
}

pub fn require() -> Result<StateProperties, InterfaceUnavailable> {
    // SAFETY: this is the complete v1 state properties table.
    unsafe { require_interface(abi::BLOCK_STATE_PROPERTIES, 1) }.map(StateProperties)
}

impl StateProperties {
    /// Resolve a registered runtime state without loading a world or chunk.
    pub fn get(self, state: u32) -> Option<Properties> {
        let mut out = MaybeUninit::uninit();
        // SAFETY: the host initializes all fields on success and retains no pointer.
        if !unsafe { (self.0.read)(state, out.as_mut_ptr()) } {
            return None;
        }
        // SAFETY: the successful call provides an initialized value and a static key.
        let props = unsafe { out.assume_init() };
        Some(Properties {
            // SAFETY: v1 lends an immutable process-lifetime UTF-8 key.
            instrument: unsafe { props.instrument.str() },
            map_color: props.map_color,
            replaceable: props.replaceable,
            liquid: props.liquid,
            sturdy_faces: props.sturdy_faces,
        })
    }
}
