//! Block displays for blocks that aren't in the world, such as a moving contraption.

use crate::{InterfacePrefix, InterfaceUnavailable, Pos, abi, content::World};

pub use abi::{BlockDisplay, BlockDisplayClick, BlockDisplayClickWithPlayer, BlockDisplayUpdate};

#[derive(Clone, Copy)]
pub struct BlockDisplays(InterfacePrefix<abi::BlockDisplaysV1Batch>);

pub fn require() -> Result<BlockDisplays, InterfaceUnavailable> {
    // SAFETY: the base table is the ABI 1 prefix. Extensions check their fields separately.
    unsafe { InterfacePrefix::require(abi::BLOCK_DISPLAYS, 1, size_of::<abi::BlockDisplaysV1>()) }
        .map(BlockDisplays)
}

#[derive(Clone, Copy)]
pub struct StaticOffsets(&'static abi::BlockDisplaysV1Offset);

pub fn require_static_offsets() -> Result<StaticOffsets, InterfaceUnavailable> {
    // SAFETY: the complete appended static offset table is required.
    unsafe { crate::require_interface(abi::BLOCK_DISPLAYS, 1) }.map(StaticOffsets)
}

impl StaticOffsets {
    /// Move the existing static overlay instead of spawning a second model.
    /// The offset is transient, tied to the exact loaded state, and reset on
    /// unload or replacement. A state without such an overlay returns false.
    pub fn set(self, world: World<'_>, pos: Pos, state: u32, offset: f32) -> bool {
        // SAFETY: the world is borrowed for the duration of this call.
        unsafe { (self.0.set_static_offset)(world.raw(), pos, state, offset) }
    }
}

#[test]
fn static_offset_keeps_the_use_table_prefix() {
    assert_eq!(
        std::mem::offset_of!(abi::BlockDisplaysV1Offset, set_static_offset),
        size_of::<abi::BlockDisplaysV1Use>(),
    );
}

impl BlockDisplays {
    /// A display of a block state id; `None` when nothing spawned.
    pub fn spawn(self, world: World<'_>, state: u32, display: &BlockDisplay) -> Option<i32> {
        // SAFETY: the world and display are borrowed for the call.
        let id = unsafe {
            ((&raw const (*self.0.ptr).base.base.base.spawn).read())(world.raw(), state, display)
        };
        (id != 0).then_some(id)
    }

    /// False once the display is gone; spawn a new one then.
    pub fn update(self, world: World<'_>, id: i32, display: &BlockDisplay) -> bool {
        // SAFETY: the world and display are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).base.base.base.update).read())(world.raw(), id, display)
        }
    }

    pub fn set_state(self, world: World<'_>, id: i32, state: u32) -> bool {
        // SAFETY: the world is borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).base.base.base.set_state).read())(world.raw(), id, state)
        }
    }

    pub fn enable_use(self, world: World<'_>, id: i32) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::BlockDisplaysV1Use, enable_use))
        else {
            return false;
        };
        // SAFETY: the checked table includes the field and the world is borrowed.
        unsafe { ((&raw const (*table).base.base.enable_use).read())(world.raw(), id) }
    }

    pub fn next_click(self, world: World<'_>, id: i32) -> Option<BlockDisplayClick> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockDisplaysV1Use, next_click))?;
        let mut click = BlockDisplayClick::default();
        // SAFETY: the checked table includes the field. The world and output are borrowed.
        unsafe {
            ((&raw const (*table).base.base.next_click).read())(world.raw(), id, &raw mut click)
        }
        .then_some(click)
    }

    /// Read a click and its server-side player ID. Older hosts return player ID zero.
    pub fn next_click_with_player(
        self,
        world: World<'_>,
        id: i32,
    ) -> Option<BlockDisplayClickWithPlayer> {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::BlockDisplaysV1Use,
            next_click_with_player
        )) else {
            return self
                .next_click(world, id)
                .map(|click| BlockDisplayClickWithPlayer { click, player: 0 });
        };
        let mut click = BlockDisplayClickWithPlayer::default();
        // SAFETY: the checked table includes the field. The world and output are borrowed.
        unsafe {
            ((&raw const (*table).base.base.next_click_with_player).read())(
                world.raw(),
                id,
                &raw mut click,
            )
        }
        .then_some(click)
    }

    pub fn remove(self, world: World<'_>, id: i32) {
        // SAFETY: the world is borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).base.base.base.remove).read())(world.raw(), id) }
    }

    /// Update many block displays under one host lock, writing 1 to `applied[i]` on success and
    /// 0 when a display is gone. Falls back to individual `update` calls on older hosts.
    pub fn update_batch(
        self,
        world: World<'_>,
        entries: &[BlockDisplayUpdate],
        applied: &mut [u8],
    ) -> usize {
        if entries.len() != applied.len() || entries.is_empty() {
            return 0;
        }
        if let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::BlockDisplaysV1Batch,
            update_batch
        )) {
            let mut total = 0;
            let mut offset = 0;
            while offset < entries.len() {
                let len = (entries.len() - offset).min(abi::MAX_BATCH);
                // SAFETY: the field is size-checked and both slices cover `len` items.
                total += unsafe {
                    ((&raw const (*table).update_batch).read())(
                        world.raw(),
                        entries.as_ptr().add(offset),
                        applied.as_mut_ptr().add(offset),
                        len,
                    )
                };
                offset += len;
            }
            return total;
        }
        let mut total = 0;
        for (entry, slot) in entries.iter().zip(applied.iter_mut()) {
            let ok = self.update(world, entry.id, &entry.display);
            *slot = u8::from(ok);
            total += usize::from(ok);
        }
        total
    }

    /// Remove many block displays under one host lock, falling back on older hosts.
    pub fn remove_batch(self, world: World<'_>, ids: &[i32]) {
        if ids.is_empty() {
            return;
        }
        if let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::BlockDisplaysV1Batch,
            remove_batch
        )) {
            for chunk in ids.chunks(abi::MAX_BATCH) {
                // SAFETY: the field is size-checked and `chunk` is borrowed for the call.
                unsafe {
                    ((&raw const (*table).remove_batch).read())(
                        world.raw(),
                        chunk.as_ptr(),
                        chunk.len(),
                    )
                };
            }
            return;
        }
        for &id in ids {
            self.remove(world, id);
        }
    }
}
