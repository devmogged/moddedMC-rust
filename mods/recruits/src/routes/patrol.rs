//! Per-leader travel policy. Never mutate the owner's reusable route to
//! change a single patrol, and never reset its current wait on a pace change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Patrol {
    leg: Leg,
    pace: Pace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Leg {
    Loop,
    #[default]
    Outbound,
    Returning,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pace {
    Fast,
    #[default]
    Normal,
    Slow,
}

impl Patrol {
    // AbstractLeaderEntity.updateWaypointIndex changes direction *at* a
    // terminal. The next advance, after that stop's wait, takes the next leg.
    pub(super) fn advance(&mut self, index: usize, count: usize) -> usize {
        match self.leg {
            Leg::Loop => (index + 1) % count,
            Leg::Outbound if index + 1 < count => index + 1,
            Leg::Returning if index > 0 => index - 1,
            Leg::Outbound => {
                self.leg = Leg::Returning;
                index
            }
            Leg::Returning => {
                self.leg = Leg::Outbound;
                index
            }
        }
    }

    pub(super) fn reset_direction(&mut self) {
        if self.leg == Leg::Returning {
            self.leg = Leg::Outbound;
        }
    }

    pub(super) fn speed(self) -> f64 {
        // Recruits 1.15.2 PatrolSpeed.toSpeed, for land navigation only.
        match self.pace {
            Pace::Slow => 0.4,
            Pace::Normal => 0.6,
            Pace::Fast => 1.0,
        }
    }

    pub(super) fn configure(&mut self, pattern: &str, pace: &str) -> bool {
        let leg = match pattern {
            "loop" => Leg::Loop,
            "return" if self.leg == Leg::Returning => Leg::Returning,
            "return" => Leg::Outbound,
            _ => return false,
        };
        let pace = match pace {
            "slow" => Pace::Slow,
            "normal" => Pace::Normal,
            "fast" => Pace::Fast,
            _ => return false,
        };
        *self = Self { leg, pace };
        true
    }

    // The original route word stored retreat/id in bits 15/14, with 9 bits
    // needed for an index (512 points). Bit 13 marks extended values.
    // Older saves used a fast loop and must not change course on load.
    pub(super) fn flags(self) -> u16 {
        let leg = match self.leg {
            Leg::Loop => 0,
            Leg::Outbound => 0x0200,
            Leg::Returning => 0x0400,
        };
        let pace = match self.pace {
            Pace::Fast => 0,
            Pace::Normal => 0x0800,
            Pace::Slow => 0x1000,
        };
        if leg | pace == 0 {
            0
        } else {
            0x2000 | leg | pace
        }
    }

    pub(super) fn decode(word: u16) -> Option<(usize, Self)> {
        const _: () = assert!(super::MAX_POINTS == 512);
        let leg = match word & 0x0600 {
            0 => Leg::Loop,
            0x0200 => Leg::Outbound,
            0x0400 => Leg::Returning,
            _ => return None,
        };
        let pace = match word & 0x1800 {
            0 => Pace::Fast,
            0x0800 => Pace::Normal,
            0x1000 => Pace::Slow,
            _ => return None,
        };
        let travel = Self { leg, pace };
        (travel.flags() == word & 0x3e00).then_some((usize::from(word & 0x01ff), travel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::{ActiveRoute, Waypoint};

    fn right_angle() -> ActiveRoute {
        ActiveRoute::new(
            [[0, 64, 0], [10, 64, 0], [10, 64, 10]]
                .into_iter()
                .map(|position| Waypoint { position, wait: 0 })
                .collect(),
            [0., 64., 0.],
        )
        .unwrap()
    }

    #[test]
    fn all_directions_and_speeds_round_trip_without_reusing_legacy_invalid_indices() {
        for leg in [Leg::Loop, Leg::Outbound, Leg::Returning] {
            for (pace, speed) in [(Pace::Fast, 1.), (Pace::Normal, 0.6), (Pace::Slow, 0.4)] {
                let mode = Patrol { leg, pace };
                assert_eq!(mode.speed(), speed);
                for index in [0, 1, 255, 511] {
                    assert_eq!(
                        Patrol::decode(mode.flags() | index | 0xc000),
                        Some((usize::from(index), mode))
                    );
                }
            }
        }
        for invalid in [0x0200, 0x0400, 0x1800, 0x2000, 0x2600, 0x3800] {
            assert!(Patrol::decode(invalid).is_none());
        }
    }

    #[test]
    fn default_retraces_both_legs_and_waits_at_each_terminal() {
        let mut route = right_angle();
        route.id = Some(900);
        assert_eq!(route.patrol.speed(), 0.6);
        for next in [1, 2, 2, 1, 0, 0, 1] {
            route.arrive();
            assert_eq!(route.index, next);
            let mut bytes = Vec::new();
            route.encode(&mut bytes);
            let loaded = ActiveRoute::decode(&bytes).unwrap();
            assert_eq!(loaded, route);
            route = loaded;
        }
    }

    #[test]
    fn changing_pace_preserves_the_return_leg_and_never_accepts_half_an_order() {
        let mut route = right_angle();
        route.index = 2;
        route.arrive();
        assert!(route.patrol.configure("return", "slow"));
        assert_eq!(route.patrol.speed(), 0.4);
        assert!(!route.patrol.configure("loop", "invalid"));
        assert!(!route.patrol.configure("invalid", "normal"));
        assert_eq!(route.patrol.speed(), 0.4);
        route.arrive();
        assert_eq!(route.index, 1);
        route.patrol.reset_direction();
        route.arrive();
        assert_eq!(route.index, 2);
        assert!(route.patrol.configure("loop", "fast"));
        route.arrive();
        assert_eq!(route.index, 0);
    }

    #[test]
    fn old_route_image_preserves_fast_loop_and_does_not_grow() {
        let mut bytes = vec![2, 0, 0, 0];
        for point in right_angle().points {
            for coordinate in point.position {
                bytes.extend_from_slice(&coordinate.to_le_bytes());
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        let mut route = ActiveRoute::decode(&bytes).unwrap();
        assert_eq!(route.patrol.speed(), 1.);
        let mut saved = Vec::new();
        route.encode(&mut saved);
        assert_eq!(saved, bytes);
        route.arrive();
        assert_eq!(route.index, 0);
    }
}
