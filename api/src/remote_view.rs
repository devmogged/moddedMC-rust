//! A short-lived companion camera lease with authenticated look input.

use crate::{InterfaceUnavailable, abi, entities::Entity, require_interface};

#[derive(Clone, Copy)]
pub struct RemoteView(&'static abi::RemoteViewV1);

pub enum Input {
    Waiting,
    Steering(abi::RemoteViewInput),
    Closed,
}

pub fn require() -> Result<RemoteView, InterfaceUnavailable> {
    // SAFETY: the interface ID and version uniquely identify the fixed table.
    unsafe { require_interface(abi::REMOTE_VIEW, 1) }.map(RemoteView)
}

impl RemoteView {
    /// Send the target to a same-world player's companion.
    pub fn begin(self, pilot: Entity<'_>, target: Entity<'_>) -> bool {
        // SAFETY: the entities are borrowed for this call.
        unsafe { (self.0.begin)(pilot.raw(), target.raw()) }
    }

    /// Read the latest look angles for a camera lease on these same live entities.
    pub fn input(self, pilot: Entity<'_>, target: Entity<'_>) -> Input {
        let mut state = abi::RemoteViewInput::default();
        // SAFETY: the entities and the writable output are borrowed for the call.
        match unsafe { (self.0.input)(pilot.raw(), target.raw(), &raw mut state) } {
            0 => Input::Waiting,
            1 => Input::Steering(state),
            _ => Input::Closed,
        }
    }

    pub fn end(self, pilot: Entity<'_>, target: Entity<'_>) -> bool {
        // SAFETY: the entities are borrowed for this call.
        unsafe { (self.0.end)(pilot.raw(), target.raw()) }
    }
}
