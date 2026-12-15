//! Block-state pathfinding rules on loaded terrain.
use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct BlockPath(&'static abi::BlockPathV1);

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum PathType {
    Land = abi::block_path::LAND,
    Water = abi::block_path::WATER,
    Air = abi::block_path::AIR,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Passage {
    pub pathfindable: bool,
    pub water: bool,
}

pub fn require() -> Result<BlockPath, InterfaceUnavailable> {
    // SAFETY: the identifier and version select this exact table.
    unsafe { require_interface(abi::BLOCK_PATH, 1) }.map(BlockPath)
}

impl BlockPath {
    /// Check the block's path rule and water tag together. This does not test mob clearance.
    #[must_use]
    pub fn inspect(self, world: World<'_>, pos: Pos, path: PathType) -> Option<Passage> {
        // SAFETY: the world stays borrowed until this synchronous query returns.
        let flags = unsafe { (self.0.inspect)(world.raw(), pos, path as u8) };
        (flags >= 0).then_some(Passage {
            pathfindable: flags & abi::block_path::PATHFINDABLE != 0,
            water: flags & abi::block_path::WATER_FLUID != 0,
        })
    }
}
