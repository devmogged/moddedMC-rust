//! Persistent native scheduled ticks for custom blocks.

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, guard, s,
};

#[derive(Clone, Copy)]
pub struct BlockTicks(&'static abi::BlockTicksV1);

/// Handles a block's deferred ticks and optionally schedules its first tick on placement.
pub trait ScheduledBlock {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = None;

    fn tick(world: World<'_>, pos: Pos, state: u32);
}

pub fn require() -> Result<BlockTicks, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete block ticks v1 table.
    unsafe { crate::require_interface(abi::BLOCK_TICKS, 1) }.map(BlockTicks)
}

unsafe extern "C" fn on_tick<B: ScheduledBlock>(raw: abi::WorldRef, pos: Pos, state: u32) {
    guard("scheduled block tick", (), || {
        if let Some(world) = World::borrowed(raw) {
            B::tick(world, pos, state);
        }
    });
}

unsafe extern "C" fn on_placed<B: ScheduledBlock>(raw: abi::WorldRef, pos: Pos, state: u32) {
    guard("scheduled block placement", (), || {
        if let (Some(world), Some(placed)) = (World::borrowed(raw), B::PLACED) {
            placed(world, pos, state);
        }
    });
}

impl BlockTicks {
    /// Install a scheduled callback and optional initial placement callback.
    pub fn register<B: ScheduledBlock>(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let placed = B::PLACED.map(|_| on_placed::<B> as abi::ScheduledBlockTick);
        // SAFETY: the registration and ID are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, s(id), on_tick::<B>, placed)
        })
    }

    /// Queue the loaded block's registered callback. A pending tick for the same
    /// position and block type keeps its original deadline.
    pub fn schedule(self, world: World<'_>, pos: Pos, delay: u32) -> bool {
        // SAFETY: the world is live for this synchronous call.
        unsafe { (self.0.schedule)(world.raw(), pos, delay) }
    }
}
