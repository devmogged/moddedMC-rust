use rand::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ammo {
    Ball,
    Chain,
    Grape,
}

impl Ammo {
    pub fn from_item(item: &str) -> Option<Self> {
        match item {
            "smallships:cannon_ball" => Some(Self::Ball),
            "smallships:chained_shot" => Some(Self::Chain),
            "smallships:grape_shot" => Some(Self::Grape),
            _ => None,
        }
    }

    pub fn damage(self) -> f32 {
        25. * match self {
            Self::Ball => 1.5,
            Self::Chain => 1.,
            Self::Grape => 0.6,
        }
    }

    fn speed(self) -> f64 {
        2.6 * match self {
            Self::Ball => 1.,
            Self::Chain => 0.75,
            Self::Grape => 0.6,
        }
    }

    pub fn velocities(self, direction: [f64; 3], rng: &mut impl Rng) -> Vec<[f64; 3]> {
        let count = if self == Self::Grape { 6 } else { 1 };
        (0..count)
            .map(|index| {
                // Vanilla projectile spread uses triangular noise on each axis.
                let spread = 0.0172275 * if index == 0 { 1. } else { 7. };
                direction.map(|v| {
                    (v + (rng.random::<f64>() - rng.random::<f64>()) * spread) * self.speed()
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn release_ammo_damage_and_pellet_spread() {
        let mut rng = StdRng::seed_from_u64(42);
        for (ammo, damage, speed, count) in [
            (Ammo::Ball, 37.5, 2.6, 1),
            (Ammo::Chain, 25., 1.95, 1),
            (Ammo::Grape, 15., 1.56, 6),
        ] {
            assert!((ammo.damage() - damage).abs() < 1e-5);
            let shots = ammo.velocities([0., 0., 1.], &mut rng);
            assert_eq!(shots.len(), count);
            for (i, shot) in shots.iter().enumerate() {
                let max_error = speed * 0.0172275 * if i == 0 { 1. } else { 7. };
                assert!(shot[0].abs() <= max_error);
                assert!(shot[1].abs() <= max_error);
                assert!((shot[2] - speed).abs() <= max_error);
            }
            if count > 1 {
                assert_ne!(shots[0], shots[1]);
            }
        }
        assert_eq!(Ammo::from_item("minecraft:iron_nugget"), None);
    }
}
