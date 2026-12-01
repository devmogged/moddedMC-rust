use rand::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ammo {
    Ball,
    Chain,
    Grape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AmmoStock {
    ammo: Ammo,
    count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AmmoSource {
    Hold(usize),
    Shooter(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlannedRound {
    source: AmmoSource,
    ammo: Ammo,
}

/// Plan against copies of the two inventories, in their original slot order.
/// A plan is not a reservation: neither inventory is modified here.
fn plan_rounds(
    preferred: Ammo,
    hold: &[Option<AmmoStock>],
    shooter: &[Option<AmmoStock>],
    limit: usize,
) -> Vec<PlannedRound> {
    fn find(stocks: &[Option<AmmoStock>], preferred: Option<Ammo>) -> Option<usize> {
        stocks.iter().position(|stock| {
            stock.is_some_and(|s| s.count > 0 && preferred.is_none_or(|ammo| s.ammo == ammo))
        })
    }
    let mut hold = hold.to_vec();
    let mut shooter = shooter.to_vec();
    let mut plan = Vec::with_capacity(limit);
    for _ in 0..limit {
        // Exhaust the preferred type in BOTH sources before falling back.
        let source = find(&hold, Some(preferred))
            .map(AmmoSource::Hold)
            .or_else(|| find(&shooter, Some(preferred)).map(AmmoSource::Shooter))
            .or_else(|| find(&hold, None).map(AmmoSource::Hold))
            .or_else(|| find(&shooter, None).map(AmmoSource::Shooter));
        let Some(source) = source else { break };
        let stock = match source {
            AmmoSource::Hold(slot) => &mut hold[slot],
            AmmoSource::Shooter(slot) => &mut shooter[slot],
        };
        let Some(stock) = stock.as_mut() else { break };
        stock.count -= 1;
        plan.push(PlannedRound {
            source,
            ammo: stock.ammo,
        });
    }
    plan
}

impl Ammo {
    pub fn code(self) -> u8 {
        match self {
            Self::Ball => 0,
            Self::Chain => 1,
            Self::Grape => 2,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Ball),
            1 => Some(Self::Chain),
            2 => Some(Self::Grape),
            _ => None,
        }
    }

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

/// A round is committed at ignition and remains in the gun until discharge.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Charge {
    pub ammo: u8,
    pub owner: [i32; 4],
    pub due: i64,
    pub yaw_offset: f64,
    pub pitch: f64,
}

impl Charge {
    pub fn owner_uuid(&self) -> [u8; 16] {
        let mut bytes = [0; 16];
        for (index, word) in self.owner.iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        bytes
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Gun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    pub next_fire: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<Charge>,
}

/// Legacy count/deadline and contiguous guns migrate to explicit mount slots.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct CannonData {
    pub installed: u8,
    #[serde(default)]
    next_fire: i64,
    #[serde(default)]
    pub guns: Vec<Gun>,
}

impl CannonData {
    pub fn normalize(&mut self, capacity: u8) -> bool {
        if self.installed > capacity {
            return false;
        }
        if self.guns.is_empty() {
            self.guns = (0..self.installed)
                .map(|slot| Gun {
                    slot: Some(slot),
                    next_fire: self.next_fire,
                    charge: None,
                })
                .collect();
            self.next_fire = 0;
        }
        if self.guns.len() != usize::from(self.installed) {
            return false;
        }
        if self.guns.iter().all(|gun| gun.slot.is_none()) {
            for (slot, gun) in self.guns.iter_mut().enumerate() {
                gun.slot = Some(slot as u8);
            }
        }
        let mut occupied = 0u16;
        for gun in &self.guns {
            let Some(slot) = gun.slot.filter(|&slot| slot < capacity && slot < 16) else {
                return false;
            };
            let bit = 1u16 << slot;
            if occupied & bit != 0 {
                return false;
            }
            occupied |= bit;
        }
        self.guns.sort_unstable_by_key(|gun| gun.slot);
        true
    }

    pub fn install(&mut self, capacity: u8) -> bool {
        if !self.normalize(capacity) {
            return false;
        }
        let Some(slot) =
            (0..capacity).find(|&slot| !self.guns.iter().any(|gun| gun.slot == Some(slot)))
        else {
            return false;
        };
        self.install_at(capacity, slot)
    }

    /// The dockyard will select a specific carriage, rather than a count.
    /// Only changes local state; caller must arrange the item debit separately.
    fn install_at(&mut self, capacity: u8, slot: u8) -> bool {
        if slot >= capacity
            || slot >= 16
            || !self.normalize(capacity)
            || self.guns.iter().any(|gun| gun.slot == Some(slot))
        {
            return false;
        }
        self.installed += 1;
        self.guns.push(Gun {
            slot: Some(slot),
            ..Gun::default()
        });
        self.guns.sort_unstable_by_key(|gun| gun.slot);
        true
    }

    /// Stock item-use can debit only its borrowed stack. Keep planning
    /// separate from admission so no hold or other inventory slot is charged.
    pub fn ignite(
        &mut self,
        capacity: u8,
        right: bool,
        now: i64,
        preferred: Ammo,
        available: u32,
        mut charge: impl FnMut(Ammo) -> Charge,
    ) -> u32 {
        if !self.normalize(capacity) {
            return 0;
        }
        let ready = |gun: &Gun| {
            gun.slot.is_some_and(|slot| (slot % 2 == 0) == right)
                && gun.charge.is_none()
                && now >= gun.next_fire
        };
        let plan = plan_rounds(
            preferred,
            &[],
            &[Some(AmmoStock {
                ammo: preferred,
                count: available,
            })],
            self.guns.iter().filter(|gun| ready(gun)).count(),
        );
        let mut used = 0;
        for (gun, round) in self.guns.iter_mut().filter(|gun| ready(gun)).zip(plan) {
            if round.source != AmmoSource::Shooter(0) {
                break;
            }
            gun.charge = Some(charge(round.ammo));
            used += 1;
        }
        used
    }
}

/// Minecraft's positive yaw points to the ship's right from its forward
/// heading. Straight ahead/behind select the left side, as in the release.
pub fn broadside(ship_yaw: f64, look_yaw: f64, pitch: f64) -> (bool, f64, f64) {
    let relative = (look_yaw - ship_yaw + 180.).rem_euclid(360.) - 180.;
    let right = relative > 0. && relative < 180.;
    let side = if right { 90. } else { -90. };
    let offset = (relative - side + 180.).rem_euclid(360.) - 180.;
    (right, offset.clamp(-10., 10.), pitch.clamp(-30., 10.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn ammo_plan_exhausts_preference_across_both_sources_before_fallback() {
        let stack = |ammo, count| Some(AmmoStock { ammo, count });
        let hold = [stack(Ammo::Ball, 2), None, stack(Ammo::Chain, 1)];
        let shooter = [
            stack(Ammo::Chain, 0),
            stack(Ammo::Grape, 1),
            stack(Ammo::Chain, 2),
        ];
        let plan = plan_rounds(Ammo::Chain, &hold, &shooter, 8);
        let picks: Vec<_> = plan
            .iter()
            .map(|round| (round.source, round.ammo))
            .collect();
        assert_eq!(
            picks,
            [
                (AmmoSource::Hold(2), Ammo::Chain),
                (AmmoSource::Shooter(2), Ammo::Chain),
                (AmmoSource::Shooter(2), Ammo::Chain),
                (AmmoSource::Hold(0), Ammo::Ball),
                (AmmoSource::Hold(0), Ammo::Ball),
                (AmmoSource::Shooter(1), Ammo::Grape),
            ]
        );
        assert_eq!(plan_rounds(Ammo::Chain, &hold, &shooter, 2), plan[..2]);
        assert_eq!(hold[2], stack(Ammo::Chain, 1));
        assert_eq!(shooter[2], stack(Ammo::Chain, 2));
        assert!(plan_rounds(Ammo::Ball, &[], &[stack(Ammo::Ball, 0)], 1).is_empty());
    }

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
    fn cannon_capacity_and_independent_fuses_survive_save() {
        let mut data = CannonData::default();
        assert!(!data.install(0));
        for _ in 0..4 {
            assert!(data.install(4));
        }
        assert!(!data.install(4));
        let charge = |ammo: Ammo| Charge {
            ammo: ammo.code(),
            owner: [1, 2, 3, 4],
            due: 110,
            yaw_offset: 0.,
            pitch: 0.,
        };
        assert_eq!(data.ignite(4, true, 100, Ammo::Ball, 2, charge), 2);
        assert_eq!(data.ignite(4, true, 100, Ammo::Chain, 2, charge), 0);
        assert_eq!(data.ignite(4, false, 100, Ammo::Grape, 1, charge), 1);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let mut restored: CannonData = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.installed, 4);
        assert_eq!(restored.guns[0].charge.as_ref().unwrap().due, 110);
        assert!(restored.guns[3].charge.is_none());
        restored.guns[0].charge = None;
        restored.guns[0].next_fire = 185;
        assert_eq!(
            restored.guns[1].charge.as_ref().unwrap().ammo,
            Ammo::Grape.code()
        );
        assert_eq!(restored.ignite(4, true, 184, Ammo::Chain, 1, charge), 0);
        assert_eq!(restored.ignite(4, true, 185, Ammo::Chain, 1, charge), 1);
        assert_eq!(
            restored.guns[0].charge.as_ref().unwrap().ammo,
            Ammo::Chain.code()
        );
        assert_eq!(restored.ignite(1, false, 185, Ammo::Ball, 1, charge), 0);
    }

    #[test]
    fn held_round_limit_applies_only_to_ready_mounts() {
        let mut data = CannonData::default();
        for _ in 0..4 {
            assert!(data.install(4));
        }
        let charge = |ammo: Ammo| Charge {
            ammo: ammo.code(),
            owner: [1, 2, 3, 4],
            due: 110,
            yaw_offset: 0.,
            pitch: 0.,
        };
        assert_eq!(data.ignite(4, true, 100, Ammo::Chain, 0, charge), 0);
        assert_eq!(data.ignite(4, true, 100, Ammo::Chain, 1, charge), 1);
        assert!(data.guns[0].charge.is_some());
        assert!(data.guns[2].charge.is_none());
        assert_eq!(data.ignite(4, true, 100, Ammo::Grape, 1, charge), 1);
        assert_eq!(
            data.guns[2].charge.as_ref().unwrap().ammo,
            Ammo::Grape.code()
        );
        assert!(data.guns[1].charge.is_none());
        assert!(data.guns[3].charge.is_none());
    }

    #[test]
    fn old_shared_deadline_migrates_and_aim_is_bounded() {
        let mut data = CannonData {
            installed: 2,
            next_fire: 175,
            guns: vec![],
        };
        assert!(data.normalize(4));
        assert!(data.guns.iter().all(|gun| gun.next_fire == 175));
        assert!(data.install(4));
        assert_eq!(data.guns[2].next_fire, 0);
        assert_eq!(broadside(0., 0., 0.), (false, 10., 0.));
        assert_eq!(broadside(350., 80., -45.), (true, 0., -30.));
        assert_eq!(broadside(0., -90., 45.), (false, 0., 10.));
    }

    #[test]
    fn sparse_mounts_preserve_side_and_legacy_slots() {
        let mut data = CannonData::default();
        assert!(data.install_at(6, 5));
        assert!(data.install_at(6, 2));
        assert!(!data.install_at(6, 5));
        assert!(!data.install_at(6, 6));
        let charge = |ammo: Ammo| Charge {
            ammo: ammo.code(),
            owner: [1, 2, 3, 4],
            due: 110,
            yaw_offset: 0.,
            pitch: 0.,
        };
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let mut restored: CannonData = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.ignite(6, false, 100, Ammo::Ball, 3, charge), 1);
        assert_eq!(restored.guns[0].slot, Some(2));
        assert!(restored.guns[0].charge.is_none());
        assert_eq!(restored.guns[1].slot, Some(5));
        assert!(restored.guns[1].charge.is_some());
        assert!(restored.install(6));
        assert_eq!(restored.guns[0].slot, Some(0));
        // Old per-gun records did not have an explicit slot.
        let mut legacy = CannonData {
            installed: 2,
            guns: vec![
                Gun::default(),
                Gun {
                    next_fire: 185,
                    ..Gun::default()
                },
            ],
            ..CannonData::default()
        };
        assert!(legacy.normalize(6));
        assert_eq!(legacy.guns[1].slot, Some(1));
        assert_eq!(legacy.guns[1].next_fire, 185);
        legacy.guns[1].slot = Some(0);
        assert!(!legacy.normalize(6));
        assert_eq!(legacy.ignite(6, true, 200, Ammo::Ball, 1, charge), 0);
    }
}
