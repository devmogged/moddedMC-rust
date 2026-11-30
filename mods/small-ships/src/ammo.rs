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

    /// The release discards grape pellets after counter > 40; solid and chain
    /// shot survive much longer. Count completed moves, not the initial counter.
    pub fn expired(self, completed_moves: u16) -> bool {
        completed_moves >= if self == Self::Grape { 42 } else { 202 }
    }
}

pub fn next_velocity(velocity: [f64; 3], in_water: bool) -> [f64; 3] {
    let mut next = velocity.map(|v| v * 0.99);
    next[1] -= 0.06;
    if in_water {
        next[1] += 0.05;
    }
    next
}

/// Saved world-age deadline, independent of day/night and server restarts.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct CannonData {
    pub installed: u8,
    #[serde(default)]
    pub next_fire: i64,
}

impl CannonData {
    pub fn install(&mut self, capacity: u8) -> bool {
        if self.installed >= capacity {
            return false;
        }
        self.installed += 1;
        true
    }

    pub fn ready(&self, capacity: u8, now: i64) -> bool {
        self.installed > 0 && self.installed <= capacity && now >= self.next_fire
    }

    pub fn mark_fired(&mut self, now: i64) {
        self.next_fire = now.saturating_add(75);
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

    #[test]
    fn grape_pellets_expire_earlier_and_water_changes_gravity() {
        assert!(!Ammo::Grape.expired(41));
        assert!(Ammo::Grape.expired(42));
        for ammo in [Ammo::Ball, Ammo::Chain] {
            assert!(!ammo.expired(42));
            assert!(!ammo.expired(201));
            assert!(ammo.expired(202));
        }
        let dry = next_velocity([2., 0., 1.], false);
        let wet = next_velocity([2., 0., 1.], true);
        assert_eq!(dry, [1.98, -0.06, 0.99]);
        assert!((wet[1] + 0.01).abs() < 1e-12);
        assert_eq!(wet[0], dry[0]);
        assert_eq!(wet[2], dry[2]);
    }

    #[test]
    fn cannon_capacity_and_shared_reload_survive_save() {
        let mut data = CannonData::default();
        assert!(!data.install(0));
        assert!(!data.ready(4, 100));
        assert!(data.install(2));
        assert!(data.install(2));
        assert!(!data.install(2));
        assert!(data.ready(2, 100));
        data.mark_fired(100);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let restored: CannonData = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.installed, 2);
        assert!(!restored.ready(2, 174));
        assert!(restored.ready(2, 175));
        assert!(!restored.ready(1, 175));
        assert!(!restored.ready(0, 175));
    }
}
