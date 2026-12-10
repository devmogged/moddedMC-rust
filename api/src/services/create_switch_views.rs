//! Read-only switch presentation snapshots supplied by the Create railway owner.
use std::ffi::c_void;

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:switch_views";
pub const VERSION: u32 = 1;

/// One placed switch and its resolved graph exits. The mask uses bits 0, 1,
/// 2 for straight, left and right respectively; selected uses those indices.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub position: Pos,
    pub target: Pos,
    pub axis: [i32; 3],
    pub forward: bool,
    pub selected: u8,
    pub exits: u8,
    /// False when the target has no resolved graph location.
    pub valid: bool,
    /// True when another edge point requires the released sideways overlay.
    pub overlap: bool,
}

/// The visitor copies its borrowed snapshot before returning and must not
/// reenter Create or retain the pointer.
pub type Visit = unsafe extern "C" fn(*mut c_void, *const View);

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub revision: extern "C" fn() -> u64,
    pub visit: unsafe extern "C" fn(abi::WorldRef, *mut c_void, Visit) -> bool,
}

#[derive(Clone, Copy)]
pub struct SwitchViews(&'static Table);

pub fn require() -> Result<SwitchViews, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(SwitchViews)
}

impl SwitchViews {
    /// Changes whenever graph topology, selected routes or switch/signal placement change.
    pub fn revision(self) -> u64 {
        (self.0.revision)()
    }

    /// Copy the current dimension's placed switches in one graph snapshot.
    pub fn snapshot(self, world: World<'_>) -> Option<Vec<View>> {
        unsafe extern "C" fn collect(ctx: *mut c_void, view: *const View) {
            // SAFETY: visit borrows our Vec and a live View for this callback.
            let (Some(out), Some(view)) = (unsafe { ctx.cast::<Vec<View>>().as_mut() }, unsafe {
                view.as_ref()
            }) else {
                return;
            };
            out.push(*view);
        }
        let mut views = Vec::<View>::new();
        // SAFETY: both the world and collector are borrowed for the call.
        unsafe { (self.0.visit)(world.raw(), (&raw mut views).cast(), collect) }.then_some(views)
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout() {
        assert_eq!(size_of::<View>(), 44);
        assert_eq!(offset_of!(View, target), 12);
        assert_eq!(offset_of!(View, axis), 24);
        assert_eq!(offset_of!(View, forward), 36);
        assert_eq!(offset_of!(View, selected), 37);
        assert_eq!(offset_of!(View, exits), 38);
        assert_eq!(offset_of!(View, valid), 39);
        assert_eq!(offset_of!(View, overlap), 40);
        assert_eq!(size_of::<Table>(), 24);
        assert_eq!(offset_of!(Table, visit), 16);
    }
}
