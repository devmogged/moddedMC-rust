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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_rounds_up_to_the_container_tick_interval() {
        assert_eq!(next_check(101, "00", 20), Some(120));
        assert_eq!(next_check(120, "00", 20), Some(120));
        assert_eq!(next_check(101, "14", 20), Some(120));
        assert_eq!(next_check(101, "00", 0), Some(101));
    }

    #[test]
    fn persisted_timer_updates_override_open_time_without_confusing_probes() {
        let pos = [1, 2, 3];
        let mut q = Queue::default();
        let epoch = q.epoch(pos).unwrap();
        q.set_menu_expiry(pos, Some(100));
        q.schedule(pos, Some(80));
        assert_eq!(q.ready(80), vec![pos]);
        assert!(q.valid_at(pos, epoch, 99, Some(100)));
        assert!(!q.valid_at(pos, epoch, 100, Some(100)));
        // A durable manual reset extends the same open view's expiry.
        q.set_menu_expiry(pos, Some(150));
        q.schedule(pos, Some(150));
        assert!(q.valid_at(pos, epoch, 100, Some(100)));
        assert!(!q.valid_at(pos, epoch, 150, Some(100)));
        q.set_menu_expiry(pos, None);
        assert!(q.valid_at(pos, epoch, 200, Some(100)));
        q.invalidate(pos);
        assert!(!q.valid_at(pos, epoch, 200, None));
        let new = q.epoch(pos).unwrap();
        assert!(q.valid_at(pos, new, 100, Some(110)));
        assert!(!q.valid_at(pos, new, 110, Some(110)));
    }

    #[test]
    fn queue_deduplicates_bounds_work_and_never_reuses_epoch() {
        let mut q = Queue::default();
        for x in 0..40 {
            q.schedule([x, 0, 0], Some(10));
            q.schedule([x, 0, 0], Some(20));
        }
        assert!(q.ready(19).is_empty());
        assert_eq!(q.ready(20).len(), BUDGET);
        assert_eq!(q.ready(20).len(), BUDGET);
        assert_eq!(q.ready(20).len(), 8);
        assert!(q.ready(20).is_empty());
        let pos = [0, 0, 0];
        let epoch = q.epoch(pos).unwrap();
        assert_eq!(q.epoch(pos), Some(epoch));
        q.schedule(pos, Some(30));
        q.unload(pos);
        assert!(!q.valid(pos, epoch));
        assert!(q.ready(30).is_empty());
        let new = q.epoch(pos).unwrap();
        assert!(new > epoch);
        q.invalidate(pos);
        assert!(!q.valid(pos, new));
    }

    #[test]
    fn decay_reservation_is_exclusive_and_failure_keeps_epoch() {
        let mut q = Queue::default();
        let pos = [1, 2, 3];
        let epoch = q.epoch(pos).unwrap();
        assert!(q.reserve_decay(pos));
        assert!(!q.reserve_decay(pos));
        assert!(q.decaying(pos));
        assert!(!q.valid(pos, epoch));
        q.finish_decay(pos, false);
        assert!(!q.decaying(pos));
        assert!(q.valid(pos, epoch));
        assert!(q.reserve_decay(pos));
        q.finish_decay(pos, true);
        assert!(!q.valid(pos, epoch));
    }
}
