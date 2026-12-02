//! Crash-durable custom cell transitions with a native item output.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    saved_data::Key,
};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub struct BlockOutputs(InterfacePrefix<abi::BlockOutputV1Protected>);

pub fn require() -> Result<BlockOutputs, InterfaceUnavailable> {
    // SAFETY: the whole published v1 table is required.
    unsafe { InterfacePrefix::require(abi::BLOCK_OUTPUT, 1, size_of::<abi::BlockOutputV1>()) }
        .map(BlockOutputs)
}

pub type Break = fn(World<'_>, Pos, u32) -> bool;
static BREAK: OnceLock<Break> = OnceLock::new();

unsafe extern "C" fn protected_break(raw: abi::WorldRef, pos: Pos, state: u32) -> bool {
    crate::guard("protected block break", false, || {
        World::borrowed(raw)
            .zip(BREAK.get())
            .is_some_and(|(world, callback)| callback(world, pos, state))
    })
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
    pub fn require_protection(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockOutputV1Protected, protect))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_OUTPUT,
                version: 1,
            })
    }

    /// All custom blocks owned by this mod become journal-only cells.
    /// The callback must return false unless it durably replaced the cell.
    pub fn protect(self, reg: &mut Registry<'_>, callback: Break) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockOutputV1Protected, protect))
            .ok_or(RegistrationError::InvalidDefinition)?;
        BREAK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the full appended field and registration are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).protect).read())(reg.reg, protected_break)
        })
    }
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
            ((&raw const (*self.0.ptr).base.item).read())(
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
