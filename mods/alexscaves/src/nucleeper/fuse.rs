//! Alex's Caves 2.0.2 Nucleeper fuse clock.
use moddedmc_api::entities::Entity;

const SAVE: &str = "alexscaves:nucleeper";
const BURST_WINDUP: u8 = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Saved {
    pub(super) closed: u32,
    pub(super) charged: bool,
}

impl Saved {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: [u8; 5] = bytes.try_into().ok()?;
        let [charge, tail @ ..] = bytes;
        let charged = match charge {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Self {
            closed: u32::from_le_bytes(tail),
            charged,
        })
    }

    pub(super) fn read(mob: Entity<'_>) -> Self {
        mob.opaque_data(SAVE)
            .as_deref()
            .and_then(Self::decode)
            .unwrap_or_default()
    }

    pub(super) fn store(self, mob: Entity<'_>) -> bool {
        if self == Self::default() {
            return mob.set_opaque_data(SAVE, &[]);
        }
        let mut bytes = [u8::from(self.charged); 5];
        bytes[1..].copy_from_slice(&self.closed.to_le_bytes());
        mob.set_opaque_data(SAVE, &bytes)
    }
}

/// The shipped entity saves only charge and close time. A live trigger,
/// cat fright and explosion animation do not survive a cold mob reload.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Live {
    pub(super) armed: bool,
    pub(super) scare_until: Option<i64>,
    burst: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Idle,
    Continue,
    Disarmed,
    Ready,
}

impl Live {
    pub(super) fn active(self) -> bool {
        self.armed || self.burst.is_some()
    }

    pub(super) fn step(&mut self, saved: &mut Saved, now: i64, fuse: u32) -> Step {
        if let Some(age) = self.burst.as_mut() {
            *age = age.saturating_add(1);
            return if *age >= BURST_WINDUP {
                Step::Ready
            } else {
                Step::Continue
            };
        }
        if !self.armed {
            return Step::Idle;
        }
        if self.scare_until.is_some_and(|until| now < until) {
            if saved.closed > 0 {
                saved.closed -= 1;
                return Step::Continue;
            }
            self.armed = false;
            return Step::Disarmed;
        }
        if saved.closed < fuse {
            saved.closed += 1;
        } else {
            // Original isExploding becomes true only on the body tick
            // after reaching close time, then adds five animation ticks.
            self.burst = Some(0);
        }
        Step::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_clock_pays_full_close_and_five_windup_frames() {
        let (mut live, mut saved) = (
            Live {
                armed: true,
                ..Live::default()
            },
            Saved::default(),
        );
        for now in 1..=300 {
            assert_eq!(live.step(&mut saved, now, 300), Step::Continue);
            assert_eq!(saved.closed, now as u32);
        }
        for now in 301..306 {
            assert_eq!(live.step(&mut saved, now, 300), Step::Continue);
        }
        assert_eq!(live.step(&mut saved, 306, 300), Step::Ready);
        assert_eq!(live.step(&mut saved, 307, 300), Step::Ready);
    }

    #[test]
    fn fright_only_disarms_before_explosion_and_after_the_closed_state_reaches_zero() {
        let mut live = Live {
            armed: true,
            scare_until: Some(40),
            ..Live::default()
        };
        let mut saved = Saved {
            closed: 2,
            charged: true,
        };
        assert_eq!(live.step(&mut saved, 1, 300), Step::Continue);
        assert_eq!(saved.closed, 1);
        assert_eq!(live.step(&mut saved, 2, 300), Step::Continue);
        assert_eq!(saved.closed, 0);
        assert_eq!(live.step(&mut saved, 3, 300), Step::Disarmed);
        assert_eq!(live.step(&mut saved, 4, 300), Step::Idle);
        live.armed = true;
        saved.closed = 300;
        assert_eq!(live.step(&mut saved, 41, 300), Step::Continue);
        live.scare_until = Some(150);
        for now in 42..46 {
            assert_eq!(live.step(&mut saved, now, 300), Step::Continue);
        }
        assert_eq!(live.step(&mut saved, 46, 300), Step::Ready);
        assert_eq!(saved.closed, 300);
        assert!(saved.charged);
    }

    #[test]
    fn released_save_roundtrips_without_persisting_transient_activation() {
        let mut saved = Saved::decode(&[1, 17, 0, 0, 0]).unwrap();
        let mut live = Live::default();
        assert_eq!(live.step(&mut saved, 17, 300), Step::Idle);
        assert_eq!(saved.closed, 17);
        assert!(saved.charged);
        assert!(Saved::decode(&[0, 1]).is_none());
        assert!(Saved::decode(&[2, 0, 0, 0, 0]).is_none());
    }
}
