//! The released manual opening chase, driven by live managed-menu viewers.
use super::super::viewers::Viewers;

#[derive(Default)]
pub(super) struct ManualOpen {
    viewers: Viewers,
    pub(super) progress: f32,
}

impl ManualOpen {
    pub(super) fn bind(&mut self, incarnation: u64) {
        if self.viewers.bind(incarnation) {
            self.progress = 0.;
        }
    }

    pub(super) fn opened(&mut self, incarnation: u64, viewer: &str, now: u64) {
        self.bind(incarnation);
        self.viewers.opened(incarnation, viewer, now);
    }

    pub(super) fn observe(&mut self, incarnation: u64, viewer: &str, now: u64) {
        self.viewers.observe(incarnation, viewer, now);
    }

    pub(super) fn active(&self) -> bool {
        self.progress > 0. || self.viewers.active()
    }

    /// Managed menu validity is polled by the native player tick. Allow for
    /// its nonblocking screen lock and for either ordering of player/world
    /// ticks. A closed or disconnected menu stops producing observations.
    /// Return true exactly when the opening chase reaches fully closed.
    pub(super) fn tick(&mut self, now: u64) -> bool {
        let open = self.viewers.tick(now);
        let before = self.progress;
        self.progress = if open {
            (before + 0.35).min(1.)
        } else {
            (before - 0.35).max(0.)
        };
        before > 0. && self.progress == 0.
    }
}
