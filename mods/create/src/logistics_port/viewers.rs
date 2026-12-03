//! Transient viewers of a successful managed package-port menu.
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Viewers {
    incarnation: Option<u64>,
    seen: HashMap<String, u64>,
}

impl Viewers {
    /// Return whether this is a different block entity.
    pub(super) fn bind(&mut self, incarnation: u64) -> bool {
        if self.incarnation == Some(incarnation) {
            return false;
        }
        self.incarnation = Some(incarnation);
        self.seen.clear();
        true
    }

    pub(super) fn opened(&mut self, incarnation: u64, viewer: &str, now: u64) {
        self.bind(incarnation);
        self.seen.insert(viewer.to_owned(), now);
    }

    pub(super) fn observe(&mut self, incarnation: u64, viewer: &str, now: u64) {
        if self.incarnation == Some(incarnation)
            && let Some(seen) = self.seen.get_mut(viewer)
        {
            *seen = now;
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.seen.is_empty()
    }

    /// Native menu validity is polled on player ticks. Permit two ticks for
    /// nonblocking locks and differing world/player tick order, while keeping
    /// recently successful views long enough to recover from a delayed poll.
    pub(super) fn tick(&mut self, now: u64) -> bool {
        self.seen.retain(|_, seen| now.saturating_sub(*seen) <= 20);
        self.seen
            .values()
            .any(|seen| now.saturating_sub(*seen) <= 2)
    }
}
