//! Pure flight, dispersion and damage behavior for Musket Mod 1.5.4.
//!
//! The live projectile callback uses these rules with host-provided swept hits.
//! Never apply `hit_damage` without checking target permissions.

use std::f64::consts::TAU;

pub const GRAVITY: f64 = 0.05;
pub const AIR_FRICTION: f64 = 0.99;
pub const WATER_FRICTION: f64 = 0.6;
pub const LIFETIME_TICKS: u16 = 100;
const MAGIC: [u8; 4] = *b"MSKT";
const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub muzzle_speed: f64,
    pub spread_degrees: f64,
    pub base_damage: f64,
    pub pellets: u8,
    pub drop_reduction: f64,
}

pub fn profile(path: &str) -> Option<Profile> {
    let config = crate::config::get();
    match path.trim_start_matches("musketmod:") {
        "musket" | "musket_with_bayonet" => Some(Profile {
            muzzle_speed: config.musket_bullet_speed,
            spread_degrees: config.musket_bullet_std_dev,
            base_damage: config.musket_damage,
            pellets: 1,
            drop_reduction: 0.0,
        }),
        "musket_with_scope" => Some(Profile {
            muzzle_speed: config.musket_bullet_speed,
            spread_degrees: config.scoped_musket_bullet_std_dev,
            base_damage: config.musket_damage,
            pellets: 1,
            drop_reduction: 1.0 - config.bullet_gravity_multiplier,
        }),
        "blunderbuss" => Some(Profile {
            muzzle_speed: config.blunderbuss_bullet_speed,
            spread_degrees: config.blunderbuss_bullet_std_dev,
            base_damage: config.blunderbuss_damage,
            pellets: config.blunderbuss_pellet_count,
            drop_reduction: 0.0,
        }),
        "pistol" => Some(Profile {
            muzzle_speed: config.pistol_bullet_speed,
            spread_degrees: config.pistol_bullet_std_dev,
            base_damage: config.pistol_damage,
            pellets: 1,
            drop_reduction: 0.0,
        }),
        _ => None,
    }
}

/// Source cartridge dispenser behavior uses a distinct projectile profile,
/// rather than inheriting player pistol or musket damage and spread.
pub fn dispenser_profile() -> Profile {
    let config = crate::config::get();
    Profile {
        muzzle_speed: config.dispenser_bullet_speed,
        spread_degrees: config.dispenser_bullet_std_dev,
        base_damage: config.dispenser_damage,
        pellets: 1,
        drop_reduction: 0.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec3(pub [f64; 3]);

impl Vec3 {
    pub fn dot(self, other: Self) -> f64 {
        self.0.iter().zip(other.0).map(|(a, b)| *a * b).sum()
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn normalized(self) -> Option<Self> {
        let norm = self.length();
        if !norm.is_finite() || norm <= 1e-12 {
            return None;
        }
        Some(self.scale(1.0 / norm))
    }

    pub fn plus(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + other.0[i]))
    }

    pub fn scale(self, factor: f64) -> Self {
        Self(self.0.map(|v| v * factor))
    }

    pub fn cross(self, other: Self) -> Self {
        let [ax, ay, az] = self.0;
        let [bx, by, bz] = other.0;
        Self([ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx])
    }
}

pub(crate) fn random_unit(seed: &mut u64) -> f64 {
    // SplitMix64 is deterministic, fast, and has no shared RNG state between
    // players or shots. No RNG draws occur on a refused attempt to spawn.
    *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    let bits = (z ^ (z >> 31)) >> 11;
    bits as f64 / ((1u64 << 53) as f64)
}

/// GunItem.java:436-445: ten forward-moving muzzle puffs, biased toward
/// the near end of the plume, with a small independent positional jitter.
pub(crate) fn muzzle_puffs(origin: Vec3, direction: Vec3, seed: &mut u64) -> [(Vec3, Vec3); 10] {
    std::array::from_fn(|_| {
        let t = random_unit(seed).powf(1.5);
        let jitter = Vec3(std::array::from_fn(|_| (random_unit(seed) - 0.5) * 0.1));
        (
            origin.plus(direction.scale(1.25 + t)).plus(jitter),
            direction.scale(0.1 * (1.0 - t)),
        )
    })
}

/// A seeded normal angular error with the source's four-sigma cap. This is a
/// unit direction and never changes the projectile's muzzle speed.
pub fn spread(aim: Vec3, stddev_degrees: f64, seed: &mut u64) -> Option<Vec3> {
    let aim = aim.normalized()?;
    if !stddev_degrees.is_finite() || !(0.0..=180.0).contains(&stddev_degrees) {
        return None;
    }
    if stddev_degrees == 0.0 {
        return Some(aim);
    }
    let gauss = (-2.0 * random_unit(seed).max(f64::MIN_POSITIVE).ln()).sqrt()
        * (TAU * random_unit(seed)).cos();
    angular_error(aim, gauss.abs().min(4.0) * stddev_degrees, seed)
}

pub(crate) fn uniform_spread(aim: Vec3, max_degrees: f64, seed: &mut u64) -> Option<Vec3> {
    angular_error(aim.normalized()?, max_degrees * random_unit(seed), seed)
}

fn angular_error(aim: Vec3, degrees: f64, seed: &mut u64) -> Option<Vec3> {
    rotate_spread(aim, degrees.to_radians(), TAU * random_unit(seed))
}

/// CartridgeItem.java:33 draws its Gaussian and azimuth from the world's RNG.
/// A dispenser supplies one of the six unit axis vectors.
pub(crate) fn dispenser_spread(
    facing: Vec3,
    stddev_degrees: f64,
    gaussian: f64,
    uniform: f32,
) -> Option<Vec3> {
    let error = (stddev_degrees as f32).to_radians() * (gaussian as f32).abs().min(4.0);
    let azimuth = f64::from(std::f32::consts::TAU * uniform);
    // The source uses +Z for either vertical facing. The cross product for Up
    // gives -Z, so reflect the azimuth to preserve its sine and reverse cosine.
    let azimuth = if facing.0[1] > 0.0 {
        std::f64::consts::PI - azimuth
    } else {
        azimuth
    };
    rotate_spread(facing, f64::from(error), azimuth)
}

fn rotate_spread(aim: Vec3, error: f64, azimuth: f64) -> Option<Vec3> {
    let xz = Vec3([-aim.0[2], 0.0, aim.0[0]]);
    let normal = if let Some(n) = xz.normalized() {
        n
    } else {
        Vec3([1.0, 0.0, 0.0])
    };
    let tangent = aim.cross(normal);
    aim.scale(error.cos())
        .plus(normal.scale(error.sin() * azimuth.sin()))
        .plus(tangent.scale(error.sin() * azimuth.cos()))
        .normalized()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub from: Vec3,
    pub to: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    pub position: Vec3,
    pub velocity: Vec3,
    pub initial_speed: f64,
    pub travelled: f64,
    pub ticks: u16,
    pub touched_water: bool,
    pub damage: f64,
    pub pellets: u8,
    pub drop_reduction: f64,
}

impl Flight {
    pub fn new(position: Vec3, direction: Vec3, profile: Profile) -> Option<Self> {
        let aim = direction.normalized()?;
        if !position.0.iter().all(|v| v.is_finite())
            || !profile.muzzle_speed.is_finite()
            || profile.muzzle_speed <= 0.0
            || profile.muzzle_speed > 1_000_000.0
            || !profile.base_damage.is_finite()
            || profile.base_damage < 0.0
            || profile.pellets == 0
            || !(0.0..=1.0).contains(&profile.drop_reduction)
        {
            return None;
        }
        let initial_speed = profile.muzzle_speed / 20.0;
        Some(Self {
            position,
            velocity: aim.scale(initial_speed),
            initial_speed,
            travelled: 0.0,
            ticks: 0,
            touched_water: false,
            damage: profile.base_damage,
            pellets: profile.pellets,
            drop_reduction: profile.drop_reduction,
        })
    }

    /// Advance one tick to the candidate end position. The host must clip the
    /// returned segment against block/entity/water boundaries before accepting
    /// the new position, or use its own segment solver to detect impacts.
    pub fn advance(&mut self, in_water: bool) -> Option<Segment> {
        if self.ticks >= LIFETIME_TICKS
            || self.travelled > crate::config::get().bullet_max_distance
            || !self
                .velocity
                .0
                .iter()
                .chain(self.position.0.iter())
                .all(|v| v.is_finite())
        {
            return None;
        }
        self.ticks += 1;
        let from = self.position;
        let movement = if in_water {
            self.touched_water = true;
            self.velocity.scale(WATER_FRICTION)
        } else {
            self.velocity
        };
        let to = from.plus(movement);
        if !to.0.iter().all(|v| v.is_finite()) || !movement.length().is_finite() {
            return None;
        }
        self.position = to;
        self.travelled += movement.length();
        let friction = if in_water { 1.0 } else { AIR_FRICTION };
        let mut velocity = movement.scale(friction);
        velocity.0[1] -= GRAVITY * (1.0 - self.drop_reduction);
        self.velocity = velocity;
        Some(Segment { from, to })
    }

    pub fn energy_fraction(&self) -> f64 {
        if !self.initial_speed.is_finite() || self.initial_speed <= 0.0 {
            return 0.0;
        }
        let fraction = self.velocity.dot(self.velocity) / self.initial_speed.powi(2);
        if !fraction.is_finite() {
            return 0.0;
        }
        fraction.clamp(0.0, 1.0)
    }

    /// Damage after the host has authorized the hit, including PvP/team rules.
    /// Water attenuates damage by remaining kinetic energy. Each blunderbuss
    /// pellet contributes one ninth of the total and cannot score headshots.
    pub fn hit_damage(&self, headshot: bool, shooter_is_mob: bool) -> Option<f64> {
        let energy = self.energy_fraction();
        if energy < 0.05 {
            return None;
        }
        let mut damage = self.damage;
        if self.touched_water {
            damage *= energy;
        }
        let config = crate::config::get();
        if shooter_is_mob {
            damage *= config.mob_damage_multiplier;
        }
        if self.pellets > 1 {
            damage /= f64::from(self.pellets);
        } else if headshot {
            damage *= config.headshot_damage_multiplier;
        }
        Some(damage)
    }

    /// Persisted mod-owned bullet state, independent of entity ABI and packet IDs.
    /// Owner UUID, dimension and projectile identity belong in the host's record.
    pub fn encode(self) -> Vec<u8> {
        let mut result = Vec::with_capacity(5 + 10 * 8 + 4);
        result.extend_from_slice(&MAGIC);
        result.push(VERSION);
        for number in self.position.0.into_iter().chain(self.velocity.0).chain([
            self.initial_speed,
            self.travelled,
            self.damage,
            self.drop_reduction,
        ]) {
            result.extend_from_slice(&number.to_le_bytes());
        }
        result.extend_from_slice(&self.ticks.to_le_bytes());
        result.push(u8::from(self.touched_water));
        result.push(self.pellets);
        result
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        const LEN: usize = 5 + 10 * 8 + 2 + 2;
        if data.len() != LEN || data[..4] != MAGIC || data[4] != VERSION {
            return None;
        }
        let mut pos = 5;
        let mut next = || {
            let number = f64::from_le_bytes(data[pos..pos + 8].try_into().ok()?);
            pos += 8;
            Some::<f64>(number)
        };
        let position = Vec3([next()?, next()?, next()?]);
        let velocity = Vec3([next()?, next()?, next()?]);
        let initial_speed = next()?;
        let travelled = next()?;
        let damage = next()?;
        let drop_reduction = next()?;
        let ticks = u16::from_le_bytes(data[pos..pos + 2].try_into().ok()?);
        let touched_water = match data[pos + 2] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let pellets = data[pos + 3];
        let flight = Self {
            position,
            velocity,
            initial_speed,
            travelled,
            ticks,
            touched_water,
            damage,
            pellets,
            drop_reduction,
        };
        (flight
            .position
            .0
            .iter()
            .chain(flight.velocity.0.iter())
            .chain([
                &flight.initial_speed,
                &flight.travelled,
                &flight.damage,
                &flight.drop_reduction,
            ])
            .all(|v| v.is_finite())
            && flight.initial_speed > 0.0
            && flight.initial_speed <= 50_000.0
            && flight.damage >= 0.0
            && flight.velocity.dot(flight.velocity).is_finite()
            && flight.travelled >= 0.0
            && flight.ticks <= LIFETIME_TICKS
            && flight.pellets > 0
            && (0.0..=1.0).contains(&flight.drop_reduction))
        .then_some(flight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muzzle_puffs_travel_forward_and_slow_with_distance() {
        let origin = Vec3([10.0, 64.0, -5.0]);
        let direction = Vec3([0.0, 0.0, -1.0]);
        let puffs = muzzle_puffs(origin, direction, &mut 42);
        assert_eq!(puffs.len(), 10);
        for (position, velocity) in puffs {
            assert!((position.0[0] - origin.0[0]).abs() <= 0.05);
            assert!((position.0[1] - origin.0[1]).abs() <= 0.05);
            assert_eq!(velocity.0[0], 0.0);
            assert_eq!(velocity.0[1], 0.0);
            let speed = -velocity.0[2];
            assert!((0.0..=0.1).contains(&speed));
            let distance = origin.0[2] - position.0[2];
            assert!((distance - (2.25 - 10.0 * speed)).abs() <= 0.05);
        }
    }

    #[test]
    fn dispenser_spread_uses_the_supplied_azimuth_and_caps_the_gaussian() {
        let up = Vec3([0.0, 1.0, 0.0]);
        let down = Vec3([0.0, -1.0, 0.0]);
        let south = Vec3([0.0, 0.0, 1.0]);
        let expected = 10_f64.to_radians();
        let upward = dispenser_spread(up, 2.5, -10.0, 0.0).unwrap();
        let downward = dispenser_spread(down, 2.5, 4.0, 0.0).unwrap();
        assert!((upward.0[1] - expected.cos()).abs() < 1.0e-7);
        assert!((downward.0[1] + expected.cos()).abs() < 1.0e-7);
        assert!((upward.0[2] - expected.sin()).abs() < 1.0e-7);
        assert!((downward.0[2] - expected.sin()).abs() < 1.0e-7);
        let sideways = dispenser_spread(south, 2.5, 4.0, 0.25).unwrap();
        assert!((sideways.0[0] + expected.sin()).abs() < 1.0e-7);
        assert!((sideways.0[2] - expected.cos()).abs() < 1.0e-7);
        assert_eq!(dispenser_spread(south, 0.0, 3.0, 0.41), Some(south));
    }

    #[test]
    fn source_profiles_preserve_ballistic_strength_and_spread() {
        let musket = profile("musketmod:musket").unwrap();
        let scoped = profile("musket_with_scope").unwrap();
        let blunderbuss = profile("blunderbuss").unwrap();
        assert_eq!(musket.muzzle_speed, 180.0);
        assert!(scoped.spread_degrees < musket.spread_degrees);
        assert_eq!(scoped.drop_reduction, 0.5);
        assert_eq!((blunderbuss.pellets, blunderbuss.base_damage), (9, 21.0));
        assert_eq!(dispenser_profile().muzzle_speed, 120.0);
        assert_eq!(dispenser_profile().base_damage, 10.0);
    }

    #[test]
    fn seeded_spread_is_stable_including_vertical_aim() {
        let mut a = 42u64;
        let mut b = 42u64;
        for aim in [Vec3([0.0, 1.0, 0.0]), Vec3([0.0, 0.0, -1.0])] {
            let first = spread(aim, 2.5, &mut a).unwrap();
            let second = spread(aim, 2.5, &mut b).unwrap();
            assert_eq!(first, second);
            assert!((first.length() - 1.0).abs() < 1e-10);
        }
        assert!(spread(Vec3([0.0; 3]), 1.0, &mut a).is_none());
    }

    #[test]
    fn scoped_drop_and_water_slowing_follow_source_rules() {
        let standard = profile("musket").unwrap();
        let mut dry = Flight::new(Vec3([0.0; 3]), Vec3([1.0, 0.0, 0.0]), standard).unwrap();
        let mut scoped = Flight::new(
            Vec3([0.0; 3]),
            Vec3([1.0, 0.0, 0.0]),
            profile("musket_with_scope").unwrap(),
        )
        .unwrap();
        dry.advance(false).unwrap();
        scoped.advance(false).unwrap();
        assert_eq!(dry.velocity.0[1], -0.05);
        assert_eq!(scoped.velocity.0[1], -0.025);
        let mut wet = Flight::new(Vec3([0.0; 3]), Vec3([1.0, 0.0, 0.0]), standard).unwrap();
        wet.advance(true).unwrap();
        assert_eq!(wet.position.0[0], 9.0 * 0.6);
        assert!(wet.touched_water);
        assert!(wet.hit_damage(false, false).unwrap() < 16.0);
    }

    #[test]
    fn headshot_and_pellet_damage_obey_distinct_rules() {
        let musket = Flight::new(
            Vec3([0.0; 3]),
            Vec3([1.0, 0.0, 0.0]),
            profile("musket").unwrap(),
        )
        .unwrap();
        assert!((musket.hit_damage(true, false).unwrap() - 20.8).abs() < 1e-8);
        assert_eq!(musket.hit_damage(false, true), Some(8.0));
        let pellet = Flight::new(
            Vec3([0.0; 3]),
            Vec3([1.0, 0.0, 0.0]),
            profile("blunderbuss").unwrap(),
        )
        .unwrap();
        assert_eq!(pellet.hit_damage(true, false), Some(21.0 / 9.0));
    }

    #[test]
    fn persisted_flight_roundtrip_and_fail_closed_invalid_payload() {
        let mut flight = Flight::new(
            Vec3([12.0, 64.0, -11.0]),
            Vec3([0.0, 1.0, 1.0]),
            profile("pistol").unwrap(),
        )
        .unwrap();
        for _ in 0..11 {
            flight.advance(false).unwrap();
        }
        let mut serialized = flight.encode();
        assert_eq!(Flight::decode(&serialized), Some(flight));
        serialized[4] = 99;
        assert_eq!(Flight::decode(&serialized), None);
        assert_eq!(Flight::decode(&[]), None);
    }

    #[test]
    fn lifetime_and_distance_limit_do_not_overrun() {
        let mut flight = Flight::new(
            Vec3([0.0; 3]),
            Vec3([1.0, 0.0, 0.0]),
            profile("musket").unwrap(),
        )
        .unwrap();
        for _ in 0..100 {
            let _ = flight.advance(false);
        }
        assert!(flight.advance(false).is_none());
        flight.travelled = 257.0;
        assert!(flight.advance(false).is_none());
    }
}
