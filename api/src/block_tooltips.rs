//! Read-only, owner-dispatched information for a viewer's equipped inspection item.
//!
//! A provider registers on its own staged block. The host selects the live
//! crosshair target, borrows its snapshot, and sends only the resulting tooltip
//! to the equipped viewer. Providers neither own the HUD nor modify the world.
use crate::{InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World};

pub const NAME: &str = "moddedmc:block_tooltips";
pub const VERSION: u32 = 1;
pub const MAX_JSON_BYTES: usize = 8192;

#[repr(C)]
pub struct Context {
    pub size: usize,
    pub world: abi::WorldRef,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub sneaking: bool,
    /// Canonical block-entity NBT, borrowed for this synchronous call.
    pub nbt: abi::Str,
}

/// Extended host context. Keep `Context` as the original, independently
/// borrowable v1 prefix so providers built for older hosts remain sound.
#[repr(C)]
pub struct HitContext {
    pub base: Context,
    /// Exact world-space intersection of the viewer's validated outline ray.
    pub location: abi::Vec3,
}

/// Read the optional hit location without assuming an older host allocated
/// the extension. A missing extension must not be treated as a center hit.
///
/// # Safety
/// `context` must be the original pointer borrowed from the live provider
/// callback (or null); its advertised size must describe the live allocation.
pub unsafe fn hit_location(context: *const Context) -> Option<abi::Vec3> {
    // SAFETY: the caller guarantees a live v1 prefix or null.
    let base = unsafe { context.as_ref() }?;
    if base.size < size_of::<HitContext>() {
        return None;
    }
    // SAFETY: the size check establishes the full extension is present;
    // the original raw pointer retains the entire host allocation.
    Some(unsafe { (*context.cast::<HitContext>()).location })
}

/// Return false for no information. Emit exactly one UTF-8 JSON document
/// at sink key zero: {"lines":[{"parts":[{"text":"...","color":16777215}]}]}.
/// See MOD-ABI.md for translation, number, indentation and icon fields.
/// Never retain the borrowed context or sink, mutate the world, or unwind.
pub type Read = unsafe extern "C" fn(*const Context, abi::Sink) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, Read) -> i32,
    pub update: unsafe extern "C" fn(abi::WorldRef, u64, abi::Str) -> bool,
    /// Appended within v1; check `size` first. Like `update`, and the players whose
    /// 16-byte UUIDs are concatenated in the last argument wear the item in another slot.
    pub update_worn: unsafe extern "C" fn(abi::WorldRef, u64, abi::Str, abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct BlockTooltips(&'static Table);

pub fn require() -> Result<BlockTooltips, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable size-prefixed C table.
    unsafe { crate::require_interface(NAME, VERSION) }.map(BlockTooltips)
}

impl BlockTooltips {
    /// Register a provider on a block already staged by this mod.
    /// An empty block id attaches the same provider to all its staged blocks.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        read: Read,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registry and identifier are borrowed; the callback is static.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, abi::Str::from(block), read)
        })
    }

    /// Update the viewer-local lease for players wearing this exact head item.
    /// Call once per world tick, outside any owner locks.
    pub fn update(self, world: World<'_>, tick: u64, head_item: &str) -> bool {
        // SAFETY: the world and item id are borrowed for the call.
        unsafe { (self.0.update)(world.as_raw(), tick, abi::Str::from(head_item)) }
    }

    /// Like `update`, also counting these players as wearing the item outside the head
    /// slot (for example a Curios head slot). Older hosts only see the head slot.
    pub fn update_worn(
        self,
        world: World<'_>,
        tick: u64,
        head_item: &str,
        wearers: &[[u8; 16]],
    ) -> bool {
        if self.0.size < std::mem::offset_of!(Table, update_worn) + size_of::<usize>() {
            return self.update(world, tick, head_item);
        }
        let wearers = wearers.concat();
        // SAFETY: the world, item id and wearer list are borrowed for the call.
        unsafe {
            (self.0.update_worn)(
                world.as_raw(),
                tick,
                abi::Str::from(head_item),
                abi::Str::new(&wearers),
            )
        }
    }
}

/// Copy a provider's complete JSON result to the host.
///
/// # Safety
/// The sink must be the live sink supplied for this provider invocation.
pub unsafe fn emit(sink: abi::Sink, json: &[u8]) -> bool {
    if json.is_empty() || json.len() > MAX_JSON_BYTES {
        return false;
    }
    // SAFETY: the caller guarantees that the sink is live and copies synchronously.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(json)) };
    true
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn v1_layout() {
        assert_eq!(offset_of!(Context, world), 8);
        assert_eq!(offset_of!(Context, position), 16);
        assert_eq!(offset_of!(Context, state), 28);
        assert_eq!(offset_of!(Context, incarnation), 32);
        assert_eq!(offset_of!(Context, sneaking), 40);
        assert_eq!(offset_of!(Context, nbt), 48);
        assert_eq!(size_of::<Context>(), 64);
        assert_eq!(offset_of!(HitContext, base), 0);
        assert_eq!(offset_of!(HitContext, location), 64);
        assert_eq!(size_of::<HitContext>(), 88);
        assert_eq!(offset_of!(Table, update_worn), 24);
        assert_eq!(size_of::<Table>(), 32);
    }

    #[test]
    fn hit_extension_is_optional_for_an_original_prefix() {
        let mut base = Context {
            size: size_of::<Context>(),
            world: std::ptr::null(),
            position: Pos { x: 2, y: 3, z: 4 },
            state: 1,
            incarnation: 1,
            sneaking: false,
            nbt: abi::Str::new(&[]),
        };
        // SAFETY: this is a live original-size prefix.
        assert_eq!(unsafe { hit_location(&raw const base) }, None);
        base.size = size_of::<HitContext>();
        let location = abi::Vec3([2.25, 3.5, 4.0]);
        let context = HitContext { base, location };
        // SAFETY: the original pointer covers the complete extended context.
        assert_eq!(
            unsafe { hit_location((&raw const context).cast()) },
            Some(location)
        );
    }
}
