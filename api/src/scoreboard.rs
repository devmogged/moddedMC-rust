//! The native server scoreboard and online player statistics.

use std::ffi::c_void;

use crate::{InterfacePrefix, InterfaceUnavailable, abi, guard};

#[derive(Clone, Copy)]
pub struct Scoreboard(InterfacePrefix<abi::ScoreboardV1>);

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamLookup {
    Unavailable,
    Missing,
    Found(String),
}

fn team_result(status: i32, bytes: Vec<u8>) -> TeamLookup {
    match status {
        abi::SCOREBOARD_MISSING => TeamLookup::Missing,
        abi::SCOREBOARD_FOUND => String::from_utf8(bytes)
            .ok()
            .filter(|name| !name.is_empty())
            .map_or(TeamLookup::Unavailable, TeamLookup::Found),
        _ => TeamLookup::Unavailable,
    }
}

pub fn require() -> Result<Scoreboard, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:scoreboard v1.
    unsafe {
        InterfacePrefix::require(
            abi::SCOREBOARD,
            1,
            std::mem::offset_of!(abi::ScoreboardV1, set_friendly_invisibles),
        )
    }
    .map(Scoreboard)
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
        let status = unsafe {
            ((&raw const (*self.0.ptr).rows).read())(
                crate::s(objective),
                (&raw mut rows).cast(),
                row,
            )
        };
        match status {
            abi::SCOREBOARD_FOUND => ObjectiveRows::Found(rows),
            abi::SCOREBOARD_MISSING => ObjectiveRows::Missing,
            _ => ObjectiveRows::Unavailable,
        }
    }

    /// Create the named dummy objective if absent; never repurpose another criterion.
    pub fn ensure_dummy(self, objective: &str, display_name: &str) -> bool {
        // SAFETY: both strings are borrowed until the call returns.
        unsafe {
            ((&raw const (*self.0.ptr).ensure_dummy).read())(
                crate::s(objective),
                crate::s(display_name),
            )
        }
    }

    /// Set a score only while the named objective exists and has the dummy criterion.
    pub fn set_dummy_score(self, objective: &str, holder: &str, value: i32) -> bool {
        // SAFETY: both strings are borrowed until the call returns.
        unsafe {
            ((&raw const (*self.0.ptr).set_dummy_score).read())(
                crate::s(objective),
                crate::s(holder),
                value,
            )
        }
    }

    /// Current online players' values, using their scoreboard names rather than display names.
    /// An empty vector is valid when nobody is online.
    pub fn online_statistics(self, category: &str, stat: &str) -> Option<Vec<ScoreRow>> {
        let mut rows = Vec::new();
        // SAFETY: both strings and the context are borrowed for the synchronous visitor.
        unsafe {
            ((&raw const (*self.0.ptr).online_statistics).read())(
                crate::s(category),
                crate::s(stat),
                (&raw mut rows).cast(),
                row,
            )
        }
        .then_some(rows)
    }

    pub fn require_friendly_invisibles(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ScoreboardV1,
                set_friendly_invisibles
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:scoreboard.friendly_invisibles",
                version: 1,
            })
    }

    /// Update one existing team, or all existing teams when None is supplied.
    pub fn set_friendly_invisibles(self, team: Option<&str>, enabled: bool) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::ScoreboardV1,
            set_friendly_invisibles
        )) else {
            return false;
        };
        // SAFETY: the appended slot is size checked and the name is borrowed.
        unsafe {
            ((&raw const (*api).set_friendly_invisibles).read())(
                crate::s(team.unwrap_or_default()),
                enabled,
            )
        }
    }

    pub fn require_team_membership(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, remove_team))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:scoreboard.team_membership",
                version: 1,
            })
    }

    pub fn team_exists(self, team: &str) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, team_exists))?;
        // SAFETY: the appended slot is size checked and the team name is borrowed.
        match unsafe { ((&raw const (*api).team_exists).read())(crate::s(team)) } {
            abi::SCOREBOARD_FOUND => Some(true),
            abi::SCOREBOARD_MISSING => Some(false),
            _ => None,
        }
    }

    /// Reconcile a team's metadata and player names, retaining non-player UUID holders.
    pub fn sync_team(
        self,
        team: &str,
        display_name: &str,
        color: u8,
        friendly_fire: bool,
        friendly_invisibles: bool,
        players: &[&str],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, sync_team))
        else {
            return false;
        };
        let players: Vec<_> = players.iter().map(|name| crate::s(name)).collect();
        let options = u8::from(friendly_fire) | (u8::from(friendly_invisibles) << 1);
        // SAFETY: the slot is size checked; strings and array remain live until return.
        unsafe {
            ((&raw const (*api).sync_team).read())(
                crate::s(team),
                crate::s(display_name),
                color,
                options,
                players.as_ptr(),
                players.len(),
            )
        }
    }

    pub fn set_team_member(self, team: &str, holder: &str, present: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, set_team_member))
        else {
            return false;
        };
        // SAFETY: the slot is size checked and both strings are borrowed.
        unsafe {
            ((&raw const (*api).set_team_member).read())(crate::s(team), crate::s(holder), present)
        }
    }

    pub fn remove_team(self, team: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, remove_team))
        else {
            return false;
        };
        // SAFETY: the slot is size checked and the team name is borrowed.
        unsafe { ((&raw const (*api).remove_team).read())(crate::s(team)) }
    }

    /// Synchronously checkpoint the native scoreboard. Older hosts return false.
    pub fn flush(self) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::ScoreboardV1, flush)) else {
            return false;
        };
        // SAFETY: the appended slot is size checked.
        unsafe { ((&raw const (*api).flush).read())() }
    }

    pub fn require_team_lookup(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, player_team))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:scoreboard.team_lookup",
                version: 1,
            })
    }

    /// Read native membership for a named holder without requiring an online player.
    pub fn holder_team(self, holder: &str) -> TeamLookup {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, holder_team))
        else {
            return TeamLookup::Unavailable;
        };
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the appended slot is size checked, and the name and sink are borrowed.
        let status = unsafe { ((&raw const (*api).holder_team).read())(crate::s(holder), sink) };
        team_result(status, bytes)
    }

    /// Read membership for a player UUID using a live or cached profile name.
    pub fn player_team(self, uuid: [u8; 16]) -> TeamLookup {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, player_team))
        else {
            return TeamLookup::Unavailable;
        };
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the appended slot is size checked; UUID and sink are borrowed.
        let status = unsafe { ((&raw const (*api).player_team).read())(&uuid, sink) };
        team_result(status, bytes)
    }

    pub fn require_friendly_fire(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, set_friendly_fire))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:scoreboard.friendly_fire",
                version: 1,
            })
    }

    /// Update one existing team, or all existing teams when None is supplied.
    pub fn set_friendly_fire(self, team: Option<&str>, enabled: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ScoreboardV1, set_friendly_fire))
        else {
            return false;
        };
        // SAFETY: the appended slot is size checked and the name is borrowed.
        unsafe {
            ((&raw const (*api).set_friendly_fire).read())(
                crate::s(team.unwrap_or_default()),
                enabled,
            )
        }
    }
}
