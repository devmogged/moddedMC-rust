//! Only the render stroke is interpolated; a moving collar never grants transfer.
use moddedmc_api::services::create_mounted_energy::CollarProfile;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Stroke {
    target: Option<f64>,
    tick: Option<i64>,
    amount: f64,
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
    ) -> Pose {
        let step = self.elapsed(now, target) * motion.step;
        let end = target.unwrap_or(0.);
        self.amount += (end - self.amount).clamp(-step, step);
        Pose {
            distance: self.amount,
            powered: target.is_some() && (end - self.amount).abs() < f64::EPSILON,
        }
    }
}
