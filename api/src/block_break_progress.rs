//! Transient block damage overlays for non-player miners.
use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct BlockBreakProgress(&'static abi::BlockBreakProgressV1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreakerId(i32);

pub fn require() -> Result<BlockBreakProgress, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::BLOCK_BREAK_PROGRESS, 1) }.map(BlockBreakProgress)
}

impl BlockBreakProgress {
    /// Allocate once per independent miner. Do not persist the id across restarts.
    pub fn allocate(self) -> BreakerId {
        BreakerId((self.0.allocate)())
    }

    /// Send stage 0..=9 to tracking clients, or -1 to clear the overlay.
    pub fn set_stage(self, world: World<'_>, id: BreakerId, pos: Pos, stage: i8) -> bool {
        // SAFETY: the world is borrowed for the callback.
        unsafe { (self.0.set_stage)(world.raw(), id.0, pos, stage) }
    }
}
