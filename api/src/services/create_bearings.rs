//! External controllers for Create's rotating contraptions.
//! The provider owns the moved blocks, collision and persistence; the caller
//! owns its electrical or other control logic. All calls borrow a live world.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:bearings";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub assemble: unsafe extern "C" fn(abi::WorldRef, Pos, u8) -> bool,
    pub rotate: unsafe extern "C" fn(abi::WorldRef, Pos, f32, *mut f32) -> bool,
    pub disassemble: unsafe extern "C" fn(abi::WorldRef, Pos, f32) -> bool,
    pub read: unsafe extern "C" fn(abi::WorldRef, Pos, *mut f32) -> bool,
    pub detach: unsafe extern "C" fn(abi::WorldRef, Pos, u64, bool) -> bool,
}

/// Prefix-compatible extension; legacy callers still borrow just `Table`.
/// The provider reads the host's exact serial-content-tick identity directly;
/// no caller-supplied phase flag can admit physical movement.
#[repr(C)]
pub struct CheckedTable {
    pub base: Table,
    pub begin: unsafe extern "C" fn(abi::WorldRef, Pos, u8, u8, f32, *mut u64) -> u8,
    pub commit: unsafe extern "C" fn(abi::WorldRef, Pos, u64) -> bool,
    pub cancel: unsafe extern "C" fn(abi::WorldRef, Pos, u64),
}

pub const ACTION_ASSEMBLE: u8 = 0;
pub const ACTION_DISASSEMBLE: u8 = 1;
pub const ACTION_REJECTED: u8 = 0;
pub const ACTION_COMPLETED: u8 = 1;
pub const ACTION_NEEDS_TICK: u8 = 2;

#[derive(Clone, Copy)]
pub enum Action {
    Assemble(u8),
    Disassemble(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionResult {
    Rejected,
    Completed,
    /// No physical action occurred. The provider retained only a transient
    /// geometry preimage. Commit the exact token at the next live game tick
    /// after revalidating the original actor/controller, or cancel it.
    NeedsTick(u64),
}

#[test]
fn checked_bearing_service_keeps_the_complete_v1_prefix() {
    use std::mem::{offset_of, size_of};
    assert_eq!(offset_of!(CheckedTable, base), 0);
    assert_eq!(offset_of!(CheckedTable, begin), size_of::<Table>());
    assert_eq!(offset_of!(CheckedTable, commit), size_of::<Table>() + size_of::<usize>());
    assert_eq!(offset_of!(CheckedTable, cancel), size_of::<Table>() + 2 * size_of::<usize>());
}

#[derive(Clone, Copy)]
pub struct Bearings(&'static Table);

pub fn require() -> Result<Bearings, InterfaceUnavailable> {
    // SAFETY: the service name and version identify this C layout.
    unsafe { services::require(NAME, VERSION) }.map(Bearings)
}

impl Bearings {
    fn checked(self) -> Option<&'static CheckedTable> {
        if self.0.size < std::mem::size_of::<CheckedTable>() {
            return None;
        }
        // SAFETY: the service's unchanged name/version and published size
        // identify the immutable repr(C) table, with Table at offset zero.
        Some(unsafe { &*std::ptr::from_ref(self.0).cast::<CheckedTable>() })
    }

    /// Report actual completion, not acceptance of work for a later tick.
    /// Old providers retain their original synchronous bool semantics.
    pub fn action(self, world: World<'_>, pos: Pos, action: Action) -> ActionResult {
        let (kind, facing, angle) = match action {
            Action::Assemble(facing) if facing < 6 => (ACTION_ASSEMBLE, facing, 0.0),
            Action::Disassemble(angle) if angle.is_finite() => (ACTION_DISASSEMBLE, 0, angle),
            _ => return ActionResult::Rejected,
        };
        let Some(checked) = self.checked() else {
            return if match action {
                Action::Assemble(facing) => self.assemble(world, pos, facing),
                Action::Disassemble(angle) => self.disassemble(world, pos, angle),
            } { ActionResult::Completed } else { ActionResult::Rejected };
        };
        let mut token = 0;
        // SAFETY: the immutable checked suffix was size checked; the world
        // and output are borrowed. The provider reads the real Host phase.
        let result = unsafe {
            (checked.begin)(world.raw(), pos, kind, facing, angle, &raw mut token)
        };
        match (result, token) {
            (ACTION_COMPLETED, 0) => ActionResult::Completed,
            (ACTION_NEEDS_TICK, token) if token != 0 => ActionResult::NeedsTick(token),
            _ => ActionResult::Rejected,
        }
    }

    /// Autonomous servo logic already runs during a real content tick.
    /// Never leave a queued token behind if the provider declines completion.
    pub fn in_tick_action(self, world: World<'_>, pos: Pos, action: Action) -> bool {
        if self.checked().is_some() && !world.in_content_tick() {
            return false;
        }
        match self.action(world, pos, action) {
            ActionResult::Completed => true,
            ActionResult::Rejected => false,
            ActionResult::NeedsTick(token) => {
                self.cancel(world, pos, token);
                false
            }
        }
    }

    pub fn commit(self, world: World<'_>, pos: Pos, token: u64) -> bool {
        token != 0 && world.in_content_tick() && self.checked().is_some_and(|checked| {
            // SAFETY: the caller is in the real same-world content tick.
            unsafe { (checked.commit)(world.raw(), pos, token) }
        })
    }

    pub fn cancel(self, world: World<'_>, pos: Pos, token: u64) {
        if let Some(checked) = self.checked().filter(|_| token != 0) {
            // SAFETY: borrowed live world and opaque provider token.
            unsafe { (checked.cancel)(world.raw(), pos, token) };
        }
    }

    /// Release only the specified controller incarnation on unload or removal.
    pub fn detach(self, world: World<'_>, pos: Pos, incarnation: u64, unload: bool) -> bool {
        // SAFETY: the world is borrowed for this synchronous call.
        unsafe { (self.0.detach)(world.raw(), pos, incarnation, unload) }
    }
    /// Assemble from the face adjacent to the controller.
    pub fn assemble(self, world: World<'_>, pos: Pos, facing: u8) -> bool {
        facing < 6 && unsafe { (self.0.assemble)(world.raw(), pos, facing) }
    }

    /// Request an absolute angle; return the actual angle after collision checks.
    pub fn rotate(self, world: World<'_>, pos: Pos, angle: f32) -> Option<f32> {
        let mut actual = 0.0;
        (angle.is_finite() && unsafe { (self.0.rotate)(world.raw(), pos, angle, &raw mut actual) })
            .then_some(actual)
    }

    /// Place the structure at the requested angle. Failure retains ownership.
    pub fn disassemble(self, world: World<'_>, pos: Pos, angle: f32) -> bool {
        angle.is_finite() && unsafe { (self.0.disassemble)(world.raw(), pos, angle) }
    }

    /// Read the current angle of an assembled, live controller.
    pub fn read(self, world: World<'_>, pos: Pos) -> Option<f32> {
        let mut actual = 0.0;
        unsafe { (self.0.read)(world.raw(), pos, &raw mut actual) }.then_some(actual)
    }
}
