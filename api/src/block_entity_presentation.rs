//! Public visual snapshots for live mod block entities.

use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct Presentation(&'static abi::BlockEntityPresentationV1);

pub fn require() -> Result<Presentation, InterfaceUnavailable> {
    // SAFETY: this is the size-prefixed v1 table for the named interface.
    unsafe { require_interface(abi::BLOCK_ENTITY_PRESENTATION, 1) }.map(Presentation)
}

impl Presentation {
    /// Publish public JSON or an empty string to clear the snapshot.
    pub fn publish(self, world: World<'_>, pos: Pos, distance: u16, snapshot: &str) -> bool {
        // SAFETY: the world and snapshot bytes are borrowed for this call.
        unsafe {
            (self.0.publish)(
                world.raw(),
                pos,
                distance,
                abi::Str::new(snapshot.as_bytes()),
            )
        }
    }
}
