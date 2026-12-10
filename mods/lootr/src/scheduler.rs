//! In-memory index of loaded sites only; the shard is authoritative.
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) type Position = [i32; 3];
pub(crate) const BUDGET: usize = 16;

/// Match the release's delay plus a 0..20-tick per-container offset without
/// polling idle containers. The persisted identity supplies a stable offset.
pub(crate) fn next_check(at: i64, id: &str, delay: i64) -> Option<i64> {
    let offset = id
        .get(..2)
        .and_then(|prefix| u8::from_str_radix(prefix, 16).ok())
        .unwrap_or(0)
        % 21;
    let period = (delay + i64::from(offset)).max(1);
    let remainder = at.rem_euclid(period);
    at.checked_add((period - remainder) % period)
}

#[derive(Default)]
pub(crate) struct Queue {
    due: BTreeSet<(i64, Position)>,
    deadlines: HashMap<Position, i64>,
    epochs: HashMap<Position, i64>,
    menu_expiries: HashMap<Position, Option<i64>>,
    decaying: HashSet<Position>,
    next_epoch: i64,
}

impl Queue {
    pub fn schedule(&mut self, pos: Position, deadline: Option<i64>) {
        if let Some(old) = self.deadlines.remove(&pos) {
            self.due.remove(&(old, pos));
        }
        if let Some(at) = deadline {
            self.deadlines.insert(pos, at);
            self.due.insert((at, pos));
        }
    }

    pub fn unload(&mut self, pos: Position) {
        self.schedule(pos, None);
        self.invalidate(pos);
    }

    pub fn ready(&mut self, now: i64) -> Vec<Position> {
        let mut ready = Vec::with_capacity(BUDGET);
        while ready.len() < BUDGET {
            let Some(&(at, pos)) = self.due.first() else {
                break;
            };
            if at > now {
                break;
            }
            self.schedule(pos, None);
            ready.push(pos);
        }
        ready
    }

    /// Never reuse a token after refresh, unload or replacement.
    pub fn epoch(&mut self, pos: Position) -> Option<i64> {
        if let Some(epoch) = self.epochs.get(&pos) {
            return Some(*epoch);
        }
        self.next_epoch = self.next_epoch.checked_add(1)?;
        self.epochs.insert(pos, self.next_epoch);
        Some(self.next_epoch)
    }

    pub fn valid(&self, pos: Position, epoch: i64) -> bool {
        // The world CAS runs with the mod's archive mutex released so the
        // host may synchronously close affected screens. During that window
        // a still-present block is no longer a usable private container.
        // After a failed CAS the same epoch becomes usable again; a
        // successful replacement retires the epoch in finish_decay.
        !self.decaying.contains(&pos) && self.epochs.get(&pos) == Some(&epoch)
    }

    /// Only live view identities need a cached deadline. Probe times and
    /// retry times are deliberately kept in the separate scheduling index.
    pub fn set_menu_expiry(&mut self, pos: Position, expiry: Option<i64>) {
        if self.epochs.contains_key(&pos) {
            self.menu_expiries.insert(pos, expiry);
        }
    }

    pub fn valid_at(
        &self,
        pos: Position,
        epoch: i64,
        now: i64,
        opened_expiry: Option<i64>,
    ) -> bool {
        self.valid(pos, epoch)
            && self
                .menu_expiries
                .get(&pos)
                .copied()
                .unwrap_or(opened_expiry)
                .is_none_or(|expiry| now < expiry)
    }

    pub fn invalidate(&mut self, pos: Position) {
        self.epochs.remove(&pos);
        self.menu_expiries.remove(&pos);
    }

    /// Reserve a single in-flight CAS. Unload/state callbacks cannot clear
    /// this reservation; the caller releases it after the host returns.
    pub fn reserve_decay(&mut self, pos: Position) -> bool {
        self.decaying.insert(pos)
    }

    pub fn decaying(&self, pos: Position) -> bool {
        self.decaying.contains(&pos)
    }

    pub fn finish_decay(&mut self, pos: Position, committed: bool) {
        self.decaying.remove(&pos);
        if committed {
            self.invalidate(pos);
        }
    }
}
