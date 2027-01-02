//! Reviewed 2.2.4 constructor order. The importer keeps the six vanilla
//! target/look registrations separate from the ten custom goal records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Action {
    #[default]
    Idle,
    Wake,     // state 2
    Waves,    // state 5
    Smash,    // state 6
    Lunge,    // state 9
    Windup,   // state 10
    Charge,   // state 11
    Recovery, // state 12
    Swing,    // state 13
}

#[derive(Debug, PartialEq)]
pub(super) struct Sweep {
    pub radius: f64,
    pub height: f64,
    pub arc: f64,
    pub damage: f32,
    pub shield: u32,
}

impl Action {
    pub(super) const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Wake => "AWAKE",
            Self::Waves => "POISONSHOCKWAVE",
            Self::Smash => "SlamNew",
            Self::Lunge => "uppercut",
            Self::Windup => "charge_pre",
            Self::Charge => "charge",
            Self::Recovery => "charge_end",
            Self::Swing => "hammerSlash",
        }
    }

    pub(super) const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Wake | Self::Windup => 20,
            Self::Lunge => 44,
            Self::Swing => 37,
            Self::Smash => 46,
            Self::Waves => 85,
            // IStateGoal continues at finalTick, unlike IAttackGoal.
            Self::Charge => 26,
            Self::Recovery => 21,
        }
    }

    pub(super) const fn tracks(self, frame: u8) -> bool {
        match self {
            Self::Idle | Self::Wake => false,
            Self::Charge => frame <= 3,
            Self::Recovery => true,
            Self::Lunge | Self::Swing | Self::Windup => frame < self.duration(),
            Self::Smash | Self::Waves => true,
        }
    }

    pub(super) const fn next(self) -> Self {
        match self {
            Self::Windup => Self::Charge,
            Self::Charge => Self::Recovery,
            _ => Self::Idle,
        }
    }

    pub(super) const fn sweep(self, frame: u8) -> Option<Sweep> {
        let (radius, height, arc, damage, shield) = match (self, frame) {
            (Self::Lunge, 20) => (4.75, 5.0, 120.0, 15.0, 100),
            (Self::Swing, 18) => (5.0, 5.0, 180.0, 15.0, 120),
            (Self::Smash, 17) => (6.25, 6.0, 180.0, 16.0, 120),
            (Self::Charge, _) => (2.5, 4.0, 360.0, 10.0, 100),
            _ => return None,
        };
        Some(Sweep {
            radius,
            height,
            arc,
            damage,
            shield,
        })
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Cooldowns {
    lunge: u8,
    swing: u8,
    waves: u8,
    charge: u8,
}

impl Cooldowns {
    pub(super) fn tick(&mut self) {
        self.lunge = self.lunge.saturating_sub(1);
        self.swing = self.swing.saturating_sub(1);
        self.waves = self.waves.saturating_sub(1);
        self.charge = self.charge.saturating_sub(1);
    }

    pub(super) fn finish(&mut self, action: Action) {
        match action {
            Action::Lunge => self.lunge = 100,
            Action::Swing => self.swing = 160,
            Action::Waves => self.waves = 160,
            Action::Recovery => self.charge = 160,
            _ => {}
        }
    }

    pub(super) fn choose(
        self,
        asleep: bool,
        distance: f64,
        mut draw: impl FnMut() -> Option<f32>,
    ) -> Action {
        if !(0.0..15.0).contains(&distance) {
            return Action::Idle;
        }
        if asleep {
            return Action::Wake;
        }
        // Each anonymous canUse calls super, rolls, then checks cooldown.
        // A successful goal changes attackState, so later goals can't start.
        let mut roll = |scale, threshold| draw().is_some_and(|r| r * scale < threshold);
        if distance < 3.75 && roll(25.0, 16.0) && self.lunge == 0 {
            Action::Lunge
        } else if distance < 5.0 && roll(35.0, 16.0) && self.swing == 0 {
            Action::Swing
        } else if distance < 5.0 {
            Action::Smash
        } else if distance < 8.0 && roll(20.0, 9.0) && self.waves == 0 {
            Action::Waves
        } else if roll(20.0, 9.0) && self.charge == 0 {
            Action::Windup
        } else {
            Action::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Cooldowns};

    #[test]
    fn wake_and_melee_obey_strict_ranges_and_roll_order() {
        let mut cd = Cooldowns::default();
        assert_eq!(cd.choose(true, 15.0, || panic!("too far")), Idle);
        assert_eq!(cd.choose(true, 14.99, || panic!("wake never rolls")), Wake);
        assert_eq!(cd.choose(false, f64::NAN, || panic!("invalid")), Idle);
        assert_eq!(cd.choose(false, 3.74, || Some(0.0)), Lunge);
        assert_eq!(cd.choose(false, 3.75, || Some(0.0)), Swing);
        assert_eq!(cd.choose(false, 4.99, || Some(0.99)), Smash);
        assert_eq!(cd.choose(false, 5.0, || Some(0.0)), Waves);
        assert_eq!(cd.choose(false, 8.0, || Some(0.0)), Windup);
        assert_eq!(cd.choose(false, 8.0, || Some(0.45)), Idle);
        cd.finish(Lunge);
        let mut rolls = [0.0, 0.99].into_iter();
        assert_eq!(cd.choose(false, 3.0, || rolls.next()), Smash);
        assert!(rolls.next().is_none());
        for _ in 0..99 {
            cd.tick();
        }
        assert_eq!(cd.choose(false, 3.0, || Some(0.0)), Swing);
        cd.tick();
        assert_eq!(cd.choose(false, 3.0, || Some(0.0)), Lunge);
    }

    #[test]
    fn charge_is_a_three_part_action_and_cools_only_after_recovery() {
        let mut cd = Cooldowns::default();
        assert_eq!(Windup.next(), Charge);
        assert_eq!(Charge.next(), Recovery);
        assert_eq!(Recovery.next(), Idle);
        assert_eq!(
            (Windup.duration(), Charge.duration(), Recovery.duration()),
            (20, 26, 21)
        );
        assert!(Charge.tracks(3));
        assert!(!Charge.tracks(4));
        cd.finish(Charge);
        assert_eq!(cd.choose(false, 10.0, || Some(0.0)), Windup);
        cd.finish(Recovery);
        for _ in 0..159 {
            cd.tick();
        }
        assert_eq!(cd.choose(false, 10.0, || Some(0.0)), Idle);
        cd.tick();
        assert_eq!(cd.choose(false, 10.0, || Some(0.0)), Windup);
    }

    #[test]
    fn each_melee_impact_uses_its_own_frame_and_shield_duration() {
        for (action, tick, damage, shield) in [
            (Swing, 18, 15.0, 120),
            (Lunge, 20, 15.0, 100),
            (Smash, 17, 16.0, 120),
        ] {
            let frames: Vec<_> = (1..=action.duration())
                .filter_map(|f| action.sweep(f).map(|h| (f, h.damage, h.shield)))
                .collect();
            assert_eq!(frames, [(tick, damage, shield)]);
        }
        assert_eq!(Charge.sweep(8).unwrap().arc, 360.0);
        assert!(Wake.sweep(1).is_none());
    }
}
