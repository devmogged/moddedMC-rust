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

/// Present the native Java camera without changing the real Survival player's body or game mode.
#[derive(Clone, Copy)]
pub struct BorrowedCamera(&'static abi::BorrowedCameraV1);

/// Get the optional bounded server-directed camera API.
pub fn require_borrowed_camera() -> Result<BorrowedCamera, InterfaceUnavailable> {
    // SAFETY: the ID and version uniquely identify the camera table.
    unsafe { require_interface(abi::BORROWED_CAMERA, 1) }.map(BorrowedCamera)
}

impl BorrowedCamera {
    /// Acquire an idle view for these exact live actors.
    pub fn begin(self, player: Entity<'_>, subject: Entity<'_>) -> bool {
        // SAFETY: the actors are borrowed for this call.
        unsafe { (self.0.begin)(player.raw(), subject.raw()) }
    }

    /// Renew the live view and report whether any of the ordinary movement keys are held.
    pub fn movement_keys(self, player: Entity<'_>, subject: Entity<'_>) -> Option<bool> {
        // SAFETY: the actors are borrowed for this call.
        match unsafe { (self.0.movement_keys)(player.raw(), subject.raw()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Return this exact active view to the player's own camera.
    pub fn end(self, player: Entity<'_>, subject: Entity<'_>) -> bool {
        // SAFETY: the actors are borrowed for this call.
        unsafe { (self.0.end)(player.raw(), subject.raw()) }
    }
}
