//! Ordered 2.2.4 goals. Attack progress is transient, not entity save data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Action {
    #[default]
    Idle,
    Left,
    Right,
    Dash,
    Spin,
}

impl Action {
    pub(super) const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Left => "leftCannonShoot",
            Self::Right => "rightCannonShoot",
            Self::Dash => "spinChargeTeleport",
            Self::Spin => "spin",
        }
    }

    pub(super) const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Left | Self::Right => 54,
            Self::Dash => 53,
            Self::Spin => 76,
        }
    }

    pub(super) const fn faces_target(self, frame: u8) -> bool {
        frame
            < match self {
                Self::Left | Self::Right => 40,
                _ => self.duration(),
            }
    }

    pub(super) const fn sweep(self, frame: u8) -> Option<Sweep> {
        match (self, frame) {
            (Self::Dash, 16..=21) => Some(Sweep {
                radius: 1.0,
                height: 2.0,
                damage: 10.0,
                shield: 60,
                ignite: true,
            }),
            (Self::Spin, 21..=49) => Some(Sweep {
                radius: 3.0,
                height: 3.0,
                damage: 13.0,
                shield: 100,
                ignite: false,
            }),
            _ => None,
        }
    }
}

pub(super) struct Sweep {
    pub radius: f64,
    pub height: f64,
    pub damage: f32,
    pub shield: u32,
    pub ignite: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Cycle {
    spin: u8,
    delay: u8,
    right: bool,
}

impl Default for Cycle {
    fn default() -> Self {
        Self {
            spin: 80,
            delay: 0,
            right: false,
        }
    }
}

impl Cycle {
    pub(super) fn tick(&mut self) {
        self.spin = self.spin.saturating_sub(1);
        self.delay = self.delay.saturating_sub(1);
    }

    pub(super) fn finish(&mut self, action: Action, right: bool) {
        if action == Action::Spin {
            self.spin = 80;
        }
        self.right = right;
        self.delay = 3;
    }

    // Independently roll each in-range goal *before* checking its side or
    // cooldown. The spin goes between the two charge goals, not after both.
    pub(super) fn choose(self, distance: f64, mut draw: impl FnMut() -> Option<f32>) -> Action {
        if self.delay > 0 || !(0.0..12.0).contains(&distance) {
            return Action::Idle;
        }
        let mut chance = || draw().is_some_and(|roll| roll * 100.0 < 16.0);
        if chance() && !self.right {
            Action::Left
        } else if distance < 5.0 && chance() && self.spin == 0 {
            Action::Spin
        } else if chance() && self.right {
            Action::Right
        } else if distance > 5.0 && chance() {
            Action::Dash
        } else {
            Action::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Cycle};

    #[test]
    fn selector_obeys_order_side_and_strict_ranges() {
        let mut cycle = Cycle::default();
        let yes = || Some(0.0);
        assert_eq!(cycle.choose(12.0, || panic!("range")), Idle);
        assert_eq!(cycle.choose(4.0, || Some(0.16)), Idle);
        assert_eq!(cycle.choose(4.0, yes), Left);
        let mut draws = [0.9, 0.9, 0.0].into_iter();
        assert_eq!(cycle.choose(5.0, || draws.next()), Idle);
        assert_eq!(draws.next(), Some(0.0));
        let mut draws = [0.9, 0.9, 0.0].into_iter();
        assert_eq!(cycle.choose(5.01, || draws.next()), Dash);
        cycle.finish(Left, true);
        for _ in 0..3 {
            assert_eq!(cycle.choose(4.0, yes), Idle);
            cycle.tick();
        }
        assert_eq!(cycle.choose(4.0, yes), Right);
        for _ in 3..80 {
            cycle.tick();
        }
        assert_eq!(cycle.choose(4.0, yes), Spin);
        assert_eq!(cycle.choose(5.0, yes), Right);
        cycle.finish(Spin, true);
        for _ in 0..79 {
            cycle.tick();
        }
        assert_eq!(cycle.choose(4.0, yes), Right);
        cycle.tick();
        assert_eq!(cycle.choose(4.0, yes), Spin);
    }

    #[test]
    fn only_the_dash_burns_and_only_during_its_hit_window() {
        for frame in 0..=80 {
            assert_eq!(
                Dash.sweep(frame).map(|s| (s.damage, s.shield, s.ignite)),
                (16..=21).contains(&frame).then_some((10.0, 60, true))
            );
            assert_eq!(
                Spin.sweep(frame).map(|s| (s.damage, s.shield, s.ignite)),
                (21..=49).contains(&frame).then_some((13.0, 100, false))
            );
            assert!(Left.sweep(frame).is_none() && Right.sweep(frame).is_none());
            assert_eq!(Left.faces_target(frame), frame < 40);
        }
        assert_eq!(
            [Left, Right, Dash, Spin].map(|a| a.duration()),
            [54, 54, 53, 76]
        );
    }
}
