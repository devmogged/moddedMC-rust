//! Loaded block-state capture and transformations for structures.
use crate::{
    InterfaceUnavailable, Pos, abi,
    content::{World, sink},
    require_interface,
};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirror {
    None = 0,
    LeftRight = 1,
    FrontBack = 2,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    None = 0,
    Clockwise90 = 1,
    Rotate180 = 2,
    CounterClockwise90 = 3,
}

#[derive(Clone, Copy)]
pub struct StructureCells(&'static abi::StructureCellsV1);

pub fn require() -> Result<StructureCells, InterfaceUnavailable> {
    // SAFETY: the size check in require_interface covers the published v1 table.
    unsafe { require_interface(abi::STRUCTURE_CELLS, 1) }.map(StructureCells)
}

impl StructureCells {
    /// Capture the block states of an inclusive loaded box as structure-template NBT.
    pub fn capture(self, world: World<'_>, first: Pos, second: Pos) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        // SAFETY: the world and output sink live through the synchronous call.
        unsafe { (self.0.capture)(world.raw(), first, second, sink(&mut bytes)) }.then_some(bytes)
    }

    /// Apply a mirror and clockwise rotation to a registered runtime state.
    pub fn transform_state(self, state: u32, mirror: Mirror, rotation: Rotation) -> Option<u32> {
        // SAFETY: all arguments are numeric and the complete v1 table was checked.
        let id = unsafe { (self.0.transform_state)(state, mirror as u8, rotation as u8) };
        (id != abi::UNLOADED_STATE).then_some(id)
    }
}

#[test]
fn structure_cells_v1_layout() {
    use std::mem::{align_of, offset_of, size_of};

    let word = size_of::<usize>();
    assert_eq!(offset_of!(abi::StructureCellsV1, size), 0);
    assert_eq!(offset_of!(abi::StructureCellsV1, capture), word);
    assert_eq!(offset_of!(abi::StructureCellsV1, transform_state), word * 2);
    assert_eq!(size_of::<abi::StructureCellsV1>(), word * 3);
    assert_eq!(align_of::<abi::StructureCellsV1>(), align_of::<usize>());
}
