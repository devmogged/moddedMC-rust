//! The exact Create 6.0.10 EntityLauncher curve, in horizontal block units and ticks.
//!
//! This is for the logical item flight, not a ballistic approximation using a live
//! item entity. The item stays in the ejector's saved custody until settlement.
#[derive(Clone, Copy, Debug)]
pub(super) struct Trajectory {
    horizontal: f64,
    vertical: f64,
    initial_horizontal: f64,
    initial_vertical: f64,
    ticks: f64,
}

impl Trajectory {
    /// The configured distance is also the absolute vertical limit.
    pub(super) fn new(horizontal: i32, vertical: i32, limit: i32) -> Option<Self> {
        if limit < 1 {
            return None;
        }
        // The placement UI enforces one, but the released saved launcher can
        // carry zero. Its measured drift is small, not the one-block arc.
        let h = f64::from(horizontal.clamp(0, limit));
        let v = f64::from(vertical.clamp(-limit, limit));
        let horizontal_correction = -0.0007 * (h + 0.5).powi(2) + 0.484
            - v.min(5.0) / 5.0 * (0.076 * h - 0.0014 * h * h).min(1.0);
        let apex = (v + (h + 0.5) / 8.0).max(0.0) + if h <= 1.0 { 1.0 } else { 4.0 };
        let initial_vertical = (2.0 * apex / 13.0).sqrt() + 0.015 * apex;
        let drag_ticks = (98.0 / (25.0 * initial_vertical + 98.0)).ln()
            / (2.0 * 7.0_f64.ln() - 2.0 * 5.0_f64.ln() - 2.0 * 2.0_f64.ln());
        let descent = apex - initial_vertical;
        let ticks = descent.sqrt() * 4.87 + 0.115 * descent + drag_ticks;
        let initial_horizontal =
            (h - horizontal_correction + 0.5) / (-10.6033 * (0.91_f64.powf(ticks) - 1.0));
        (ticks.is_finite() && ticks > 0.0 && initial_horizontal.is_finite()).then_some(Self {
            horizontal: h,
            vertical: v,
            initial_horizontal,
            initial_vertical,
            ticks,
        })
    }

    // EntityLauncher.applyMotion takes one more drag step than the
    // initial velocity used to evaluate the virtual item-flight curve.
    pub(super) fn launch_motion(self) -> [f64; 2] {
        [self.initial_horizontal * 0.91, self.initial_vertical * 0.98]
    }

    pub(super) fn duration(self) -> f64 {
        self.ticks
    }

    pub(super) fn sample(self, tick: f64) -> FlightSample {
        let tick = tick.clamp(0.0, self.ticks);
        let horizontal_drag = 0.91_f64.powf(tick);
        let vertical_drag = 0.98_f64.powf(tick);
        // The released x/y helpers return floats before the final cubic correction.
        let x = (self.initial_horizontal * -10.6033 * (horizontal_drag - 1.0)) as f32;
        let y = (-49.4983 * self.initial_vertical * vertical_drag + 49.4983 * self.initial_vertical
            - 194.033 * vertical_drag
            - 3.92 * tick
            + 194.033) as f32;
        let ease = (tick / self.ticks).powi(3);
        FlightSample {
            horizontal: f64::from(x) + f64::from(self.horizontal as f32 - x) * ease,
            vertical: f64::from(y) + f64::from(self.vertical as f32 - y) * ease * 0.5,
            velocity_horizontal: f64::from((self.initial_horizontal * horizontal_drag) as f32),
            velocity_vertical: f64::from(
                (self.initial_vertical * vertical_drag
                    + (vertical_drag - 1.0) / -0.020000000000000018 * -0.0784)
                    as f32,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FlightSample {
    pub horizontal: f64,
    pub vertical: f64,
    pub velocity_horizontal: f64,
    pub velocity_vertical: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: f64, expected: f64) {
        assert!((got - expected).abs() < 0.000_01, "{got} != {expected}");
    }

    #[test]
    fn release_reference_flights_keep_distinct_uphill_and_downhill_curves() {
        let level = Trajectory::new(4, 0, 16).unwrap();
        near(level.duration(), 10.02410887114113);
        near(level.sample(level.duration() / 2.0).horizontal, 2.6723359);
        near(level.sample(level.duration() / 2.0).vertical, 3.1478908);
        near(level.sample(level.duration()).horizontal, 4.0);
        for (vertical, ticks, mid_y) in [(2, 12.883692042, 5.1517704), (-2, 9.287359494, 2.6080767)]
        {
            let arc = Trajectory::new(8, vertical, 16).unwrap();
            near(arc.duration(), ticks);
            near(arc.sample(ticks / 2.0).vertical, mid_y);
            near(arc.sample(1.0e12).horizontal, 8.0);
        }
    }

    #[test]
    fn guarded_target_clamp_and_start_velocity() {
        assert!(Trajectory::new(1, 0, 0).is_none());
        let arc = Trajectory::new(1, 0, 4).unwrap();
        let start = arc.sample(0.0);
        near(start.horizontal, 0.0);
        near(start.vertical, 0.0);
        near(start.velocity_horizontal, 0.28091816);
        near(start.velocity_vertical, 0.44523771);
        near(arc.sample(1.0e12).horizontal, 1.0);
        near(
            Trajectory::new(90, -40, 4)
                .unwrap()
                .sample(1.0e12)
                .horizontal,
            4.0,
        );
        assert!(arc.sample(arc.duration()).velocity_vertical < start.velocity_vertical);
    }

    #[test]
    fn saved_vertical_route_keeps_the_released_near_vertical_launch() {
        let arc = Trajectory::new(0, 8, 8).unwrap();
        let [x, y] = arc.launch_motion();
        assert!((0.001..0.003).contains(&x));
        assert!(y > 1.2);
        near(arc.sample(arc.duration()).horizontal, 0.0);
        assert!(Trajectory::new(1, 8, 8).unwrap().launch_motion()[0] > x * 50.0);
    }
}
