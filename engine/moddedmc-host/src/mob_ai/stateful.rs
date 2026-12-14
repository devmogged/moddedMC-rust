//! Transient state owned by one runtime goal. Only factories are staged or cloned.

use std::{ffi::c_void, ptr::NonNull};

use moddedmc_api::abi::{self, EntityRef, Reg, Str, WorldRef, code, goal_control};

use super::{Handler, StagedGoal};

pub static STATEFUL_GOALS: abi::MobGoalsV3 = abi::MobGoalsV3 {
    size: size_of::<abi::MobGoalsV3>(),
    add,
};

unsafe extern "C" fn add(
    reg: Reg,
    kind: Str,
    key: u64,
    priority: u8,
    controls: u32,
    factory: *const abi::GoalFactory,
) -> i32 {
    let allowed = goal_control::MOVE
        | goal_control::LOOK
        | goal_control::JUMP
        | goal_control::TARGET
        | goal_control::REDUCED_TICK;
    if kind.ptr.is_null() || kind.len > 256 || controls & !allowed != 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod borrows the factory until registration returns.
    let Some(&factory) = (unsafe { factory.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registration and the checked species ID are live for the call.
    let Some(ai) = (unsafe { super::staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    ai.goals.push(StagedGoal {
        key,
        priority,
        controls,
        handler: Handler::Stateful(factory),
    });
    code::OK
}

pub(super) struct Instance {
    ptr: NonNull<c_void>,
    factory: abi::GoalFactory,
}

// SAFETY: the factory contract requires thread-safe instances. Only the
// selector with exclusive access to the goal can call or release its state.
unsafe impl Send for Instance {}
// SAFETY: no shared reference gives access to the pointed-to state.
unsafe impl Sync for Instance {}

impl Instance {
    pub(super) fn new(factory: abi::GoalFactory) -> Option<Self> {
        // SAFETY: registered native libraries live for the process lifetime.
        let ptr = NonNull::new(unsafe { (factory.create)() })?;
        Some(Self { ptr, factory })
    }

    pub(super) fn ask(&mut self, phase: u32, world: WorldRef, mob: EntityRef) -> bool {
        // SAFETY: our factory owns this live state. The caller lends the world and mob for this phase.
        unsafe { (self.factory.call)(self.ptr.as_ptr(), phase, world, mob) }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: each successfully created instance has one owner and its library is still loaded.
        unsafe { (self.factory.destroy)(self.ptr.as_ptr()) }
    }
}
