//! The native server scoreboard and online player statistics.

use std::ffi::c_void;

use crate::{InterfaceUnavailable, abi, guard, require_interface};

#[derive(Clone, Copy)]
pub struct Scoreboard(&'static abi::ScoreboardV1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoreRow {
    pub holder: String,
    pub value: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectiveRows {
    Unavailable,
    Missing,
    Found(Vec<ScoreRow>),
}

pub fn require() -> Result<Scoreboard, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:scoreboard v1.
    unsafe { require_interface(abi::SCOREBOARD, 1) }.map(Scoreboard)
}

unsafe extern "C" fn row(ctx: *mut c_void, holder: abi::Str, value: i32) {
    guard("scoreboard row visitor", (), || {
        // SAFETY: the caller supplies a live local Vec and the host borrows the holder.
        let rows = unsafe { &mut *ctx.cast::<Vec<ScoreRow>>() };
        let holder = unsafe { holder.str() }.to_owned();
        rows.push(ScoreRow { holder, value });
    });
}

impl Scoreboard {
    pub fn rows(self, objective: &str) -> ObjectiveRows {
        let mut rows = Vec::new();
        // SAFETY: the name and context are borrowed for this synchronous call.
        let status = unsafe { (self.0.rows)(crate::s(objective), (&raw mut rows).cast(), row) };
        match status {
            abi::SCOREBOARD_FOUND => ObjectiveRows::Found(rows),
            abi::SCOREBOARD_MISSING => ObjectiveRows::Missing,
            _ => ObjectiveRows::Unavailable,
        }
    }

    /// Create the named dummy objective if absent; never repurpose another criterion.
    pub fn ensure_dummy(self, objective: &str, display_name: &str) -> bool {
        // SAFETY: both strings are borrowed until the call returns.
        unsafe { (self.0.ensure_dummy)(crate::s(objective), crate::s(display_name)) }
    }

    /// Set a score only while the named objective exists and has the dummy criterion.
    pub fn set_dummy_score(self, objective: &str, holder: &str, value: i32) -> bool {
        // SAFETY: both strings are borrowed until the call returns.
        unsafe { (self.0.set_dummy_score)(crate::s(objective), crate::s(holder), value) }
    }

    /// Current online players' values, using their scoreboard names rather than display names.
    /// An empty vector is valid when nobody is online.
    pub fn online_statistics(self, category: &str, stat: &str) -> Option<Vec<ScoreRow>> {
        let mut rows = Vec::new();
        // SAFETY: both strings and the context are borrowed for the synchronous visitor.
        unsafe {
            (self.0.online_statistics)(
                crate::s(category),
                crate::s(stat),
                (&raw mut rows).cast(),
                row,
            )
        }
        .then_some(rows)
    }
}
