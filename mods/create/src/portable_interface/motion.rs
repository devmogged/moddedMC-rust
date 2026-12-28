//! Only the render stroke is interpolated; a moving collar never grants transfer.
use moddedmc_api::services::create_mounted_energy::CollarProfile;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Stroke {
    target: Option<f64>,
    tick: Option<i64>,
    amount: f64,
    previous_amount: f64,
    reach: f64,
    pending: bool,
}

pub(super) struct Pose {
    pub distance: f64,
    pub powered: bool,
}

impl Stroke {
    pub const fn pending(self) -> bool {
        self.pending
    }

    fn elapsed(&mut self, now: Option<i64>, target: Option<f64>) -> f64 {
        let last = std::mem::replace(&mut self.tick, now);
        // Repeated position callbacks within one tick must not speed up a stroke.
        // A newly resolved target must not consume any preceding idle time.
        let changed = std::mem::replace(&mut self.target, target) != target;
        match (now, last) {
            (Some(tick), Some(last)) if tick == last => 0.,
            (Some(tick), Some(last)) if !changed => tick.saturating_sub(last).clamp(1, 4) as f64,
            _ => 1.,
        }
    }

    pub fn stationary(
        &mut self,
        now: Option<i64>,
        target: Option<f64>,
        motion: CollarProfile,
    ) -> (Pose, bool) {
        let step = self.elapsed(now, target) / f64::from(motion.ramp);
        if let Some(reach) = target {
            self.reach = reach;
            self.amount = (self.amount + step).min(1.);
        } else {
            self.amount = (self.amount - step).max(0.);
        }
        let shown = Pose {
            distance: self.reach * self.amount.powf(motion.exponent),
            powered: target.is_some() && self.amount == 1.,
        };
        self.pending = self.amount != f64::from(u8::from(target.is_some()));
        (shown, self.pending)
    }

    pub fn mounted(
        &mut self,
        now: Option<i64>,
        target: Option<f64>,
        motion: CollarProfile,
        light_when_settled: bool,
    ) -> Pose {
        let elapsed = self.elapsed(now, target);
        let step = elapsed * motion.step;
        let end = target.unwrap_or(0.);
        if light_when_settled && elapsed > 0. {
            // The release's linear animation retains its previous tick value.
            // A bounded skipped age may already have reached the target on its
            // preceding tick. Repeated callbacks in one age must not settle it.
            let earlier_step = (elapsed - 1.).max(0.) * motion.step;
            self.previous_amount =
                self.amount + (end - self.amount).clamp(-earlier_step, earlier_step);
        }
        self.amount += (end - self.amount).clamp(-step, step);
        let at_target = (end - self.amount).abs() < f64::EPSILON;
        Pose {
            distance: self.amount,
            powered: if light_when_settled {
                at_target && (self.previous_amount - self.amount).abs() < f64::EPSILON
            } else {
                target.is_some() && at_target
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAA: CollarProfile = CollarProfile {
        ramp: 4,
        exponent: 2.0,
        divisor: 2.0,
        step: 0.25,
        scale: 0.5,
        offset: 0.375,
    };

    #[test]
    fn carried_settled_light_waits_for_the_previous_value_and_lights_at_zero() {
        let mut stroke = Stroke::default();
        let idle = stroke.mounted(Some(10), None, CAA, true);
        assert_eq!(idle.distance, 0.0);
        assert!(idle.powered);

        let first = stroke.mounted(Some(11), Some(0.5), CAA, true);
        assert_eq!(first.distance, 0.25);
        assert!(!first.powered);
        let arrival = stroke.mounted(Some(12), Some(0.5), CAA, true);
        assert_eq!(arrival.distance, 0.5);
        assert!(!arrival.powered);
        assert!(!stroke.mounted(Some(12), Some(0.5), CAA, true).powered);
        assert!(stroke.mounted(Some(13), Some(0.5), CAA, true).powered);

        let release = stroke.mounted(Some(14), None, CAA, true);
        assert_eq!(release.distance, 0.25);
        assert!(!release.powered);
        let arrival = stroke.mounted(Some(15), None, CAA, true);
        assert_eq!(arrival.distance, 0.0);
        assert!(!arrival.powered);
        assert!(!stroke.mounted(Some(15), None, CAA, true).powered);
        assert!(stroke.mounted(Some(16), None, CAA, true).powered);
    }

    #[test]
    fn a_bounded_skipped_age_keeps_the_same_previous_tick_meaning() {
        let mut stroke = Stroke::default();
        assert!(!stroke.mounted(Some(10), Some(0.75), CAA, true).powered);
        let arrival = stroke.mounted(Some(12), Some(0.75), CAA, true);
        assert_eq!(arrival.distance, 0.75);
        assert!(!arrival.powered);
        assert!(stroke.mounted(Some(13), Some(0.75), CAA, true).powered);
        assert!(!stroke.mounted(Some(14), None, CAA, true).powered);
        let settled = stroke.mounted(Some(17), None, CAA, true);
        assert_eq!(settled.distance, 0.0);
        assert!(settled.powered);
    }

    #[test]
    fn other_carried_models_and_the_stationary_profile_keep_their_existing_light() {
        let mut stroke = Stroke::default();
        assert!(!stroke.mounted(Some(10), None, CAA, false).powered);
        assert!(!stroke.mounted(Some(11), Some(0.5), CAA, false).powered);
        assert!(stroke.mounted(Some(12), Some(0.5), CAA, false).powered);
        assert!(!stroke.mounted(Some(13), None, CAA, false).powered);
        assert!(!stroke.mounted(Some(14), None, CAA, false).powered);
        assert!(!stroke.mounted(Some(15), None, CAA, false).powered);

        let mut stationary = Stroke::default();
        for tick in 0..3 {
            assert!(!stationary.stationary(Some(tick), Some(0.5), CAA).0.powered);
        }
        let (connected, _) = stationary.stationary(Some(3), Some(0.5), CAA);
        assert_eq!(connected.distance, 0.5);
        assert!(connected.powered);
        let (release, _) = stationary.stationary(Some(4), None, CAA);
        assert_eq!(release.distance, 0.28125);
        assert!(!release.powered);
    }
}
