//! The released manual opening chase, driven by live managed-menu viewers.
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct ManualOpen {
    incarnation: Option<u64>,
    viewers: HashMap<String, u64>,
    pub(super) progress: f32,
}

impl ManualOpen {
    pub(super) fn bind(&mut self, incarnation: u64) {
        if self.incarnation != Some(incarnation) {
            *self = Self {
                incarnation: Some(incarnation),
                ..Self::default()
            };
        }
    }

    pub(super) fn opened(&mut self, incarnation: u64, viewer: &str, now: u64) {
        self.bind(incarnation);
        self.viewers.insert(viewer.to_owned(), now);
    }

    pub(super) fn observe(&mut self, incarnation: u64, viewer: &str, now: u64) {
        if self.incarnation == Some(incarnation)
            && let Some(seen) = self.viewers.get_mut(viewer)
        {
            *seen = now;
        }
    }

    pub(super) fn active(&self) -> bool {
        self.progress > 0. || !self.viewers.is_empty()
    }

    /// Managed menu validity is polled by the native player tick. Allow for
    /// its nonblocking screen lock and for either ordering of player/world
    /// ticks. A closed or disconnected menu stops producing observations.
    /// Return true exactly when the opening chase reaches fully closed.
    pub(super) fn tick(&mut self, now: u64) -> bool {
        // Keep recent successful opens for a short recovery window: a delayed
        // validity poll can resume the animation without another use packet.
        self.viewers
            .retain(|_, seen| now.saturating_sub(*seen) <= 20);
        let open = self
            .viewers
            .values()
            .any(|seen| now.saturating_sub(*seen) <= 2);
        let before = self.progress;
        self.progress = if open {
            (before + 0.35).min(1.)
        } else {
            (before - 0.35).max(0.)
        };
        before > 0. && self.progress == 0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewers_hold_the_lid_until_the_last_menu_closes() {
        let mut lid = ManualOpen::default();
        lid.opened(1, "first", 0);
        lid.opened(1, "second", 0);
        for t in 1..=5 {
            lid.observe(1, "second", t);
            assert!(!lid.tick(t));
        }
        assert_eq!(lid.progress, 1.);
        assert!(!lid.tick(6));
        assert!(!lid.tick(7));
        assert!(!lid.tick(8));
        assert!(!lid.tick(9));
        assert!(lid.tick(10));
        assert!(!lid.tick(11));
        assert!(!lid.tick(26));
        assert!(!lid.active());
    }

    #[test]
    fn a_delayed_validity_poll_resumes_a_successful_view() {
        let mut lid = ManualOpen::default();
        lid.opened(1, "first", 0);
        for t in 1..=5 {
            lid.tick(t);
        }
        assert_eq!(lid.progress, 0.);
        lid.observe(1, "first", 6);
        assert!(!lid.tick(6));
        assert_eq!(lid.progress, 0.35);
    }

    #[test]
    fn stale_and_failed_opens_do_not_follow_replacement() {
        let mut lid = ManualOpen::default();
        lid.observe(1, "failed", 0);
        assert!(!lid.active());
        lid.opened(1, "first", 1);
        lid.tick(2);
        lid.bind(2);
        lid.observe(1, "first", 3);
        assert!(!lid.active());
        assert!(!lid.tick(3));
    }
}
