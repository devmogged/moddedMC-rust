//! Block-entity initialization for native features and checked spawner target changes.

use crate::{InterfaceUnavailable, Pos, abi, content, require_interface, s, worldgen_features};

#[derive(Clone, Copy)]
pub struct BlockEntities(&'static abi::WorldgenBlockEntitiesV1);

pub fn require() -> Result<BlockEntities, InterfaceUnavailable> {
    // SAFETY: the host publishes this named interface and checks its size before access.
    unsafe { require_interface::<abi::WorldgenBlockEntitiesV1>(abi::WORLDGEN_BLOCK_ENTITIES, 1) }
        .map(BlockEntities)
}

impl BlockEntities {
    /// Replace a generation cell and initialize its block entity from a named Java NBT compound.
    /// The host supplies the block entity ID and coordinates. Existing block entities are protected.
    pub fn replace_generated(
        self,
        region: &mut worldgen_features::Region<'_>,
        pos: Pos,
        expected: u32,
        state: u32,
        payload: &[u8],
    ) -> bool {
        // SAFETY: the mutable generation region and payload live for the synchronous call.
        unsafe {
            (self.0.replace_generated)(region.raw(), pos, expected, state, abi::Str::new(payload))
        }
    }

    /// Read the registry ID of a loaded ordinary spawner's current entity target.
    pub fn spawner_target(self, world: content::World<'_>, pos: Pos) -> Option<String> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: content::bytes,
        };
        // SAFETY: the world and output are borrowed for this synchronous call.
        if !unsafe { (self.0.spawner_target)(world.raw(), pos, sink) } {
            return None;
        }
        String::from_utf8(data).ok()
    }

    /// Change a loaded ordinary spawner if its current entity matches `expected`.
    pub fn replace_spawner_target(
        self,
        world: content::World<'_>,
        pos: Pos,
        expected: &str,
        next: &str,
    ) -> bool {
        // SAFETY: the world and names live for this synchronous call.
        unsafe { (self.0.replace_spawner_target)(world.raw(), pos, s(expected), s(next)) }
    }
}
