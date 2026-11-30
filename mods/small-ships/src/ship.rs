use serde::{Deserialize, Serialize};

pub const WOODS: [&str; 11] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "bamboo",
    "warped", "crimson",
];
pub const TYPES: [&str; 7] = [
    "cog", "brigg", "galley", "dhow", "drakkar", "caravel", "galleon",
];

#[derive(Clone, Copy)]
pub struct Profile {
    pub health: f32,
    pub speed: f64,
    pub turn: f64,
    pub acceleration: f64,
    pub rotation_acceleration: f64,
    pub seats: usize,
    pub width: f32,
    pub length: f32,
    pub cannons: u8,
    pub oars: f64,
}

pub fn profile(kind: usize) -> Option<Profile> {
    let (
        health,
        speed,
        turn,
        acceleration,
        rotation_acceleration,
        seats,
        width,
        length,
        cannons,
        oars,
    ) = match kind {
        0 => (400., 27., 4., 0.010, 0.750, 11, 3., 5., 4, 0.),
        1 => (500., 30., 3., 0.010, 0.600, 17, 4., 8., 6, 0.),
        2 => (200., 35., 5., 0.010, 0.900, 12, 3., 7., 2, 0.85),
        3 => (200., 32., 4.5, 0.010, 0.750, 12, 3., 6., 4, 0.),
        4 => (200., 28., 5., 0.010, 0.750, 15, 3., 7., 0, 0.75),
        5 => (250., 32., 4.75, 0.010, 0.750, 10, 3., 6., 4, 0.),
        6 => (700., 25., 1.5, 0.007, 0.500, 34, 5., 10., 10, 0.),
        _ => return None,
    };
    Some(Profile {
        health,
        speed: speed / 69.,
        turn: 1.8 + turn * 0.1,
        acceleration,
        rotation_acceleration: rotation_acceleration / 8.,
        seats,
        width,
        length,
        cannons,
        oars,
    })
}

pub fn parse_item(item: &str) -> Option<(usize, usize)> {
    let (wood, kind) = item.strip_prefix("smallships:")?.rsplit_once('_')?;
    Some((
        WOODS.iter().position(|w| *w == wood)?,
        TYPES.iter().position(|k| *k == kind)?,
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ship {
    pub wood: usize,
    pub kind: usize,
    pub yaw: f32,
    pub speed: f64,
    pub rudder: f64,
    pub sail: u8,
    pub sail_cooldown: u8,
    pub health: f32,
}

impl Ship {
    pub fn new(wood: usize, kind: usize, yaw: f32) -> Option<Self> {
        WOODS.get(wood)?;
        Some(Self {
            wood,
            kind,
            yaw,
            speed: 0.,
            rudder: 0.,
            sail: 0,
            sail_cooldown: 0,
            health: profile(kind)?.health,
        })
    }

    pub fn valid(&self) -> bool {
        self.wood < WOODS.len()
            && profile(self.kind).is_some_and(|p| {
                self.health > 0.
                    && self.health <= p.health
                    && self.speed.abs() <= p.speed + 0.1
                    && self.rudder.abs() <= p.turn
            })
            && self.yaw.is_finite()
            && self.sail <= 4
    }

    pub fn toggle_sail(&mut self) {
        self.sail = if self.sail == 0 { 1 } else { 0 };
    }

    pub fn advance(&mut self, input: Option<i32>, installed_cannons: u8) -> [f64; 3] {
        let p = profile(self.kind).expect("validated ship");
        use moddedmc_api::abi::{
            PLAYER_INPUT_BACKWARD as BACK, PLAYER_INPUT_FORWARD as FORWARD,
            PLAYER_INPUT_LEFT as LEFT, PLAYER_INPUT_RIGHT as RIGHT,
        };
        self.sail_cooldown = self.sail_cooldown.saturating_sub(1);
        let keys = input.unwrap_or_default();
        if input.is_none() {
            self.sail = 0;
        }
        // Each mounted gun costs 2.5% of maximum speed; galleons are exempt.
        let max_speed = if self.kind == 6 {
            p.speed
        } else {
            p.speed * (1. - f64::from(installed_cannons.min(p.cannons)) * 0.025)
        };
        let target = if self.sail > 0 {
            (max_speed * f64::from(self.sail) / 4.).max(if keys & FORWARD != 0 {
                max_speed * p.oars
            } else {
                0.
            })
        } else if keys & BACK != 0 {
            -0.03
        } else if keys & FORWARD != 0 {
            (max_speed * p.oars).max(0.03)
        } else {
            0.
        };
        let accel = if self.speed > target && target >= 0. {
            0.007 * 0.8
        } else {
            p.acceleration
        };
        self.speed += (target - self.speed).clamp(-accel, accel);
        // The release applies the turning penalty to the previous rudder,
        // then changes the rudder, then changes the sail for the next tick.
        if keys & (LEFT | RIGHT) != 0 {
            self.speed *= 1. - self.rudder.abs() * 0.02;
        }
        self.rudder -= self.rudder.clamp(-0.0175, 0.0175);
        if keys & RIGHT != 0 {
            self.rudder = (self.rudder + p.rotation_acceleration).min(p.turn);
        }
        if keys & LEFT != 0 {
            self.rudder = (self.rudder - p.rotation_acceleration).max(-p.turn);
        }
        self.yaw = (self.yaw + self.rudder as f32).rem_euclid(360.);
        if self.sail > 0 && self.sail_cooldown == 0 {
            // A saturated forward request does not consume the cooldown;
            // backward can still reef the fully deployed sail that tick.
            let next = if keys & FORWARD != 0 && self.sail < 4 {
                self.sail + 1
            } else if keys & BACK != 0 && self.sail > 1 {
                self.sail - 1
            } else {
                self.sail
            };
            if next != self.sail {
                self.sail = next;
                self.sail_cooldown = 30;
            }
        }
        let yaw = f64::from(self.yaw).to_radians();
        [-yaw.sin() * self.speed, 0., yaw.cos() * self.speed]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::abi::{PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD};

    #[test]
    fn item_ids_cover_the_release_and_reject_unknown_woods() {
        for (w, wood) in WOODS.iter().enumerate() {
            for (k, kind) in TYPES.iter().enumerate() {
                assert_eq!(
                    parse_item(&format!("smallships:{wood}_{kind}")),
                    Some((w, k))
                );
            }
        }
        assert_eq!(parse_item("smallships:pale_oak_cog"), None);
        assert_eq!(parse_item("other:oak_cog"), None);
    }

    #[test]
    fn sails_reef_and_furl_without_a_driver() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.toggle_sail();
        for _ in 0..120 {
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        }
        assert_eq!(ship.sail, 4);
        assert!((ship.speed - profile(0).unwrap().speed).abs() < 1e-8);
        ship.advance(None, 0);
        assert_eq!(ship.sail, 0);
        for _ in 0..100 {
            ship.advance(None, 0);
        }
        assert_eq!(ship.speed, 0.);
    }

    #[test]
    fn sail_controls_preserve_stage_cooldown_and_reverse_priority_on_every_hull() {
        let both = PLAYER_INPUT_FORWARD | PLAYER_INPUT_BACKWARD;
        for kind in 0..TYPES.len() {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            for _ in 0..20 {
                ship.advance(Some(both), 0);
            }
            assert!((ship.speed + 0.03).abs() < 1e-8);
            ship.toggle_sail();
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            assert_eq!(ship.sail, 2);
            for _ in 0..29 {
                ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
                assert_eq!(ship.sail, 2);
            }
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            assert_eq!(ship.sail, 3);
            for _ in 0..30 {
                ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            }
            assert_eq!(ship.sail, 4);
            for _ in 0..30 {
                ship.advance(Some(both), 0);
            }
            assert_eq!(ship.sail, 3);
            for _ in 0..60 {
                ship.advance(Some(PLAYER_INPUT_BACKWARD), 0);
            }
            assert_eq!(ship.sail, 1);
            assert!(ship.speed > 0.);
            ship.advance(None, 0);
            assert_eq!(ship.sail, 0);
        }
    }

    #[test]
    fn mounted_guns_reduce_speed_except_on_galleons() {
        for kind in 0..TYPES.len() {
            let p = profile(kind).unwrap();
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            ship.sail = 4;
            for _ in 0..200 {
                ship.advance(Some(0), p.cannons);
            }
            let factor = if kind == 6 {
                1.
            } else {
                1. - f64::from(p.cannons) * 0.025
            };
            assert!((ship.speed - p.speed * factor).abs() < 1e-8);
        }
    }

    #[test]
    fn saved_ship_roundtrips_and_rejects_corrupt_state() {
        let mut ship = Ship::new(3, 6, 42.).unwrap();
        ship.toggle_sail();
        let restored: Ship = serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.sail, 1);
        ship.kind = 99;
        assert!(!ship.valid());
    }
}
