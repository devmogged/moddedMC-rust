//! Crash-durable custom cell transitions with a native item output.
use crate::{InterfaceUnavailable, Pos, abi, content::World, saved_data::Key};

#[derive(Clone, Copy)]
pub struct BlockOutputs(&'static abi::BlockOutputV1);

pub fn require() -> Result<BlockOutputs, InterfaceUnavailable> {
    // SAFETY: the whole published v1 table is required.
    unsafe { crate::require_interface(abi::BLOCK_OUTPUT, 1) }.map(BlockOutputs)
}

pub struct CellEdit<'a> {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Option<&'a [u8]>,
    pub replacement_state: u32,
    pub replacement: Option<&'a [u8]>,
}

pub struct ArchiveEdit<'a> {
    pub key: Key,
    pub expected: Option<&'a [u8]>,
    pub replacement: &'a [u8],
}

impl BlockOutputs {
    /// Move ownership to one persistent item entity at the cell. On success,
    /// publication may be deferred until the next tick or server recovery.
    /// Call outside native block mutation locks. The mod owns item accounting.
    pub fn item(
        self,
        world: World<'_>,
        cell: CellEdit<'_>,
        archive: Option<ArchiveEdit<'_>>,
        stack: &[u8],
    ) -> bool {
        if (cell.incarnation == 0) != cell.expected.is_none()
            || cell.expected.is_some_and(<[u8]>::is_empty)
            || cell.replacement.is_some_and(<[u8]>::is_empty)
            || stack.is_empty()
        {
            return false;
        }
        let cell = abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        };
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: world, descriptors and every borrowed byte live for the call.
        unsafe {
            (self.0.item)(
                world.raw(),
                &cell,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(stack),
            )
        }
    }
}
