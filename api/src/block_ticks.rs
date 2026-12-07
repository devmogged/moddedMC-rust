//! Persistent native scheduled ticks for custom blocks.

use std::mem::offset_of;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    guard, s,
};

#[derive(Clone, Copy)]
pub struct BlockTicks(InterfacePrefix<abi::BlockTicksV1>);

/// Order for block ticks due on the same game tick.
#[derive(Clone, Copy, Debug, Default)]
#[repr(i32)]
pub enum Priority {
    ExtremelyHigh = -3,
    VeryHigh = -2,
    High = -1,
    #[default]
    Normal = 0,
    Low = 1,
    VeryLow = 2,
    ExtremelyLow = 3,
}

const PRIORITY: usize = offset_of!(abi::BlockTicksV1, schedule_with_priority);

/// Handles a block's deferred ticks and optionally schedules its first tick on placement.
pub trait ScheduledBlock {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = None;
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = None;

    fn tick(world: World<'_>, pos: Pos, state: u32);
}

pub fn require() -> Result<BlockTicks, InterfaceUnavailable> {
    // SAFETY: the host publishes the original registration and scheduling prefix.
    unsafe {
        InterfacePrefix::require(abi::BLOCK_TICKS, 1, offset_of!(abi::BlockTicksV1, schedule))
    }
    .map(BlockTicks)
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

unsafe extern "C" fn on_neighbor<B: ScheduledBlock>(raw: abi::WorldRef, pos: Pos, state: u32) {
    guard("native block neighbor change", (), || {
        if let (Some(world), Some(changed)) = (World::borrowed(raw), B::NEIGHBOR_CHANGED) {
            changed(world, pos, state);
        }
    });
}

impl BlockTicks {
    pub fn require_neighbor(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::BlockTicksV1, register_neighbor))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_ticks.register_neighbor",
                version: 1,
            })
    }

    /// Install a scheduled callback and optional initial placement callback.
    pub fn register<B: ScheduledBlock>(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let placed = B::PLACED.map(|_| on_placed::<B> as abi::ScheduledBlockTick);
        let neighbor = B::NEIGHBOR_CHANGED.map(|_| on_neighbor::<B> as abi::ScheduledBlockTick);
        if neighbor.is_some() {
            self.require_neighbor()
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        }
        // SAFETY: the registration and ID are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register).read())(reg.reg, s(id), on_tick::<B>, placed)
        })?;
        if let Some(neighbor) = neighbor {
            let api = self
                .0
                .upto(offset_of!(abi::BlockTicksV1, register_neighbor))
                .ok_or(RegistrationError::InvalidDefinition)?;
            // SAFETY: the table suffix, staging registration and ID are live for the call.
            RegistrationError::from_code(unsafe {
                ((&raw const (*api).register_neighbor).read())(reg.reg, s(id), neighbor)
            })?;
        }
        Ok(())
    }

    /// Queue the loaded block's registered callback. A pending tick for the same
    /// position and block type keeps its original deadline.
    pub fn schedule(self, world: World<'_>, pos: Pos, delay: u32) -> bool {
        // SAFETY: the world is live for this synchronous call.
        unsafe { ((&raw const (*self.0.ptr).schedule).read())(world.raw(), pos, delay) }
    }

    pub fn require_priority(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(PRIORITY)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_ticks.schedule_with_priority",
                version: 1,
            })
    }

    /// Queue at a native priority without replacing an already pending tick.
    pub fn schedule_with_priority(
        self,
        world: World<'_>,
        pos: Pos,
        delay: u32,
        priority: Priority,
    ) -> bool {
        let Some(api) = self.0.upto(PRIORITY) else {
            return false;
        };
        // SAFETY: the field is size-checked and world is borrowed through the call.
        unsafe {
            ((&raw const (*api).schedule_with_priority).read())(
                world.raw(),
                pos,
                delay,
                priority as i32,
            )
        }
    }
}
