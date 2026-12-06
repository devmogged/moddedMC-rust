use moddedmc_api::native_entity::{SeatPolicy, seat_rider};
use serde::{Deserialize, Serialize};

pub(crate) const fn policy(seat: usize) -> SeatPolicy {
    SeatPolicy {
        allowed: seat_rider::PLAYER | seat_rider::LIVING,
        rotate: seat_rider::LIVING | if seat == 0 { seat_rider::PLAYER } else { 0 },
        floor_search: true,
        yaw_limit: 105.,
    }
}

// ShipSeat.java:78-94; use yaw-zero XYZ (x = -h, z = v).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Driver,
    Passenger,
    Gunner(u8),
    Carriage(u8),
}

#[derive(Clone, Copy)]
pub(crate) struct Seat {
    pub(crate) id: usize,
    local: [f64; 3],
    role: Role,
}

impl Seat {
    const fn new(id: usize, local: [f64; 3], role: Role) -> Self {
        Self { id, local, role }
    }

    fn distance(self, hit: [f64; 3], yaw: f32) -> f64 {
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        let [x, y, z] = self.local;
        let rotated = [x * cos - z * sin, y, x * sin + z * cos];
        rotated.iter().zip(hit).map(|(a, b)| (a - b).powi(2)).sum()
    }

    pub(crate) fn blocked(self, guns: u16) -> bool {
        matches!(self.role, Role::Carriage(slot) if guns & (1 << slot) != 0)
    }

    // Cannonable.java:110-133: per-cannon control belongs to its mapped gunner.
    pub(crate) fn gunner_slot(self, guns: u16) -> Option<u8> {
        match self.role {
            Role::Gunner(slot) if guns & (1 << slot) != 0 => Some(slot),
            _ => None,
        }
    }

    pub(crate) fn attachment(self) -> [f64; 3] {
        // Fabric ModEntityTypesImpl.java:68-109: hull height 1.25.
        [self.local[0], self.local[1] + 0.9, self.local[2]]
    }

    pub(crate) fn dismount(self) -> [f64; 3] {
        [self.local[0], self.local[1] + 1.5, self.local[2]]
    }
}

// CogEntity.java:82-100; order matters for equal distances.
const COG: &[Seat] = &[
    Seat::new(0, [0.0, 1.6, -3.0], Role::Driver),
    Seat::new(1, [-0.7, 1.6, -3.75], Role::Passenger),
    Seat::new(2, [0.7, 1.6, -3.75], Role::Passenger),
    Seat::new(3, [-0.7, 0.4, -1.8], Role::Carriage(0)),
    Seat::new(4, [0.7, 0.4, -1.8], Role::Carriage(1)),
    Seat::new(5, [-0.7, 0.4, -0.8], Role::Gunner(0)),
    Seat::new(6, [0.7, 0.4, -0.8], Role::Gunner(1)),
    Seat::new(7, [-0.7, 0.4, 0.2], Role::Gunner(2)),
    Seat::new(8, [0.7, 0.4, 0.2], Role::Gunner(3)),
    Seat::new(9, [-0.7, 0.4, 1.2], Role::Carriage(2)),
    Seat::new(10, [0.7, 0.4, 1.2], Role::Carriage(3)),
];

// BriggEntity.java:77-103; order matters for equal distances.
const BRIGG: &[Seat] = &[
    Seat::new(0, [-0.75, 0.7, -2.75], Role::Driver),
    Seat::new(1, [0.75, 0.7, -2.75], Role::Passenger),
    Seat::new(2, [-0.8, 0.7, -1.75], Role::Carriage(0)),
    Seat::new(3, [0.8, 0.7, -1.75], Role::Carriage(1)),
    Seat::new(4, [-1.0, 0.7, -0.75], Role::Gunner(0)),
    Seat::new(5, [1.0, 0.7, -0.75], Role::Gunner(1)),
    Seat::new(6, [0.0, 0.7, -0.75], Role::Passenger),
    Seat::new(7, [-1.0, 0.7, 0.25], Role::Carriage(2)),
    Seat::new(8, [0.0, 0.7, 0.25], Role::Passenger),
    Seat::new(9, [1.0, 0.7, 0.25], Role::Carriage(3)),
    Seat::new(13, [-1.0, 0.7, 1.25], Role::Gunner(2)),
    Seat::new(11, [0.0, 0.7, 1.25], Role::Passenger),
    Seat::new(14, [1.0, 0.7, 1.25], Role::Gunner(3)),
    Seat::new(10, [-1.0, 0.7, 2.25], Role::Carriage(4)),
    Seat::new(12, [1.0, 0.7, 2.25], Role::Carriage(5)),
    Seat::new(15, [-0.75, 0.7, 3.0], Role::Gunner(4)),
    Seat::new(16, [0.75, 0.7, 3.0], Role::Gunner(5)),
];

// GalleyEntity.java:80-96; order matters for equal distances.
const GALLEY: &[Seat] = &[
    Seat::new(0, [0.0, 0.4, -2.8], Role::Driver),
    Seat::new(1, [-0.75, 0.4, -2.2], Role::Passenger),
    Seat::new(2, [0.75, 0.4, -2.2], Role::Passenger),
    Seat::new(3, [-0.75, 0.4, -1.2], Role::Passenger),
    Seat::new(4, [0.75, 0.4, -1.2], Role::Passenger),
    Seat::new(5, [-0.75, 0.4, -0.2], Role::Passenger),
    Seat::new(6, [0.75, 0.4, -0.2], Role::Passenger),
    Seat::new(7, [-0.75, 0.4, 0.8], Role::Gunner(0)),
    Seat::new(8, [0.75, 0.4, 0.8], Role::Gunner(1)),
    Seat::new(9, [-0.75, 0.4, 1.8], Role::Carriage(0)),
    Seat::new(10, [0.75, 0.4, 1.8], Role::Carriage(1)),
    Seat::new(11, [0.0, 0.4, 2.6], Role::Passenger),
];

// DhowEntity.java:77-96; order matters for equal distances.
const DHOW: &[Seat] = &[
    Seat::new(0, [-0.7, 0.55, -3.0], Role::Driver),
    Seat::new(1, [0.7, 0.55, -3.0], Role::Passenger),
    Seat::new(2, [-0.8, 0.35, -2.0], Role::Carriage(0)),
    Seat::new(3, [0.8, 0.35, -2.0], Role::Carriage(1)),
    Seat::new(4, [-0.8, 0.35, -1.0], Role::Gunner(0)),
    Seat::new(5, [0.8, 0.35, -1.0], Role::Gunner(1)),
    Seat::new(6, [-0.8, 0.35, 0.0], Role::Gunner(2)),
    Seat::new(7, [0.8, 0.35, 0.0], Role::Gunner(3)),
    Seat::new(8, [-0.8, 0.35, 1.0], Role::Carriage(2)),
    Seat::new(9, [0.8, 0.35, 1.0], Role::Carriage(3)),
    Seat::new(10, [-0.8, 0.35, 2.0], Role::Passenger),
    Seat::new(11, [0.8, 0.35, 2.0], Role::Passenger),
];

// DrakkarEntity.java:93-109; order matters for equal distances.
const DRAKKAR: &[Seat] = &[
    Seat::new(0, [0.0, 0.4, -2.8], Role::Driver),
    Seat::new(1, [-0.75, 0.4, -2.2], Role::Passenger),
    Seat::new(2, [0.75, 0.4, -2.2], Role::Passenger),
    Seat::new(3, [-0.75, 0.4, -1.2], Role::Passenger),
    Seat::new(4, [0.75, 0.4, -1.2], Role::Passenger),
    Seat::new(5, [-0.75, 0.4, -0.2], Role::Passenger),
    Seat::new(6, [0.75, 0.4, -0.2], Role::Passenger),
    Seat::new(7, [-0.75, 0.4, 0.8], Role::Passenger),
    Seat::new(8, [0.75, 0.4, 0.8], Role::Passenger),
    Seat::new(9, [-0.75, 0.4, 1.8], Role::Passenger),
    Seat::new(10, [0.75, 0.4, 1.8], Role::Passenger),
    Seat::new(11, [-0.75, 0.4, 2.6], Role::Passenger),
    Seat::new(12, [0.75, 0.4, 2.6], Role::Passenger),
    Seat::new(13, [-0.75, 0.4, 3.4], Role::Passenger),
    Seat::new(14, [0.75, 0.4, 3.4], Role::Passenger),
];

// CaravelEntity.java:76-91; order matters for equal distances.
const CARAVEL: &[Seat] = &[
    Seat::new(0, [-0.7, 0.95, -2.6], Role::Driver),
    Seat::new(1, [0.7, 0.95, -2.6], Role::Passenger),
    Seat::new(2, [-0.7, 0.12, -1.5], Role::Gunner(0)),
    Seat::new(3, [0.7, 0.12, -1.5], Role::Gunner(1)),
    Seat::new(4, [-0.7, 0.12, 0.25], Role::Passenger),
    Seat::new(5, [0.7, 0.12, 0.25], Role::Passenger),
    Seat::new(6, [-0.7, 0.12, 1.5], Role::Gunner(2)),
    Seat::new(7, [0.7, 0.12, 1.5], Role::Gunner(3)),
    Seat::new(8, [-0.7, 0.12, 3.0], Role::Passenger),
    Seat::new(9, [0.7, 0.12, 3.0], Role::Passenger),
];

// GalleonEntity.java:53-98; order matters for equal distances.
const GALLEON: &[Seat] = &[
    Seat::new(0, [-1.0, 1.75, -4.75], Role::Driver),
    Seat::new(1, [0.0, 1.75, -4.0], Role::Passenger),
    Seat::new(2, [1.0, 1.75, -4.75], Role::Passenger),
    Seat::new(3, [-1.5, 1.35, -3.0], Role::Passenger),
    Seat::new(4, [-0.5, 1.35, -3.0], Role::Passenger),
    Seat::new(5, [0.5, 1.35, -3.0], Role::Passenger),
    Seat::new(6, [1.5, 1.35, -3.0], Role::Passenger),
    Seat::new(7, [-1.5, 1.35, -2.0], Role::Passenger),
    Seat::new(8, [-0.5, 1.35, -2.0], Role::Passenger),
    Seat::new(9, [0.5, 1.35, -2.0], Role::Passenger),
    Seat::new(10, [1.5, 1.35, -2.0], Role::Passenger),
    Seat::new(11, [-1.5, 1.35, -1.0], Role::Carriage(0)),
    Seat::new(12, [-0.5, 1.35, -1.0], Role::Gunner(0)),
    Seat::new(13, [0.5, 1.35, -1.0], Role::Gunner(1)),
    Seat::new(14, [1.5, 1.35, -1.0], Role::Carriage(1)),
    Seat::new(15, [-1.5, 1.35, 0.0], Role::Passenger),
    Seat::new(16, [-0.5, 1.35, 0.0], Role::Passenger),
    Seat::new(17, [0.5, 1.35, 0.0], Role::Passenger),
    Seat::new(18, [1.5, 1.35, 0.0], Role::Passenger),
    Seat::new(19, [-1.5, 1.35, 1.0], Role::Carriage(2)),
    Seat::new(20, [-0.5, 1.35, 1.0], Role::Gunner(2)),
    Seat::new(21, [0.5, 1.35, 1.0], Role::Gunner(3)),
    Seat::new(22, [1.5, 1.35, 1.0], Role::Carriage(3)),
    Seat::new(23, [-1.5, 1.35, 2.0], Role::Passenger),
    Seat::new(24, [-0.5, 1.35, 2.0], Role::Passenger),
    Seat::new(25, [0.5, 1.35, 2.0], Role::Passenger),
    Seat::new(26, [1.5, 1.35, 2.0], Role::Passenger),
    Seat::new(27, [-1.5, 1.35, 3.0], Role::Passenger),
    Seat::new(28, [-0.5, 1.35, 3.0], Role::Passenger),
    Seat::new(29, [0.5, 1.35, 3.0], Role::Passenger),
    Seat::new(30, [1.5, 1.35, 3.0], Role::Passenger),
    Seat::new(31, [-1.0, 1.75, 4.0], Role::Passenger),
    Seat::new(32, [0.0, 1.75, 4.75], Role::Passenger),
    Seat::new(33, [1.0, 1.75, 4.0], Role::Passenger),
];

pub(crate) fn layout(kind: usize) -> &'static [Seat] {
    [COG, BRIGG, GALLEY, DHOW, DRAKKAR, CARAVEL, GALLEON][kind]
}

pub(crate) fn usable(kind: usize, guns: u16) -> usize {
    layout(kind).iter().filter(|s| !s.blocked(guns)).count()
}

pub(crate) fn gun_mask(data: &crate::ammo::CannonData) -> u16 {
    data.guns
        .iter()
        .filter_map(|gun| gun.slot)
        .fold(0, |mask, slot| mask | (1 << slot))
}

/// Iterate release order for tie breaks, but return the stable seat ID.
/// Seatable.java:200-233,256-299; Ship.java:1464-1483.
pub(crate) fn choose(
    kind: usize,
    occupied: u64,
    guns: u16,
    hit: [f64; 3],
    yaw: f32,
    can_drive: bool,
    boarding_click: bool,
) -> Option<usize> {
    let seats = layout(kind);
    let free = |index: usize| occupied & (1 << index) == 0;
    let nearest = |filter: &dyn Fn(usize, Seat) -> bool| {
        seats
            .iter()
            .copied()
            .filter(|s| filter(s.id, *s))
            .map(|s| (s, s.distance(hit, yaw)))
            .filter(|(_, d)| d.is_finite())
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| s)
    };
    let gunner = |slot| {
        seats
            .iter()
            .find(|s| s.role == Role::Gunner(slot) && free(s.id))
            .map(|s| s.id)
    };
    if boarding_click {
        let clicked = nearest(&|_, s| {
            matches!(s.role, Role::Carriage(slot) | Role::Gunner(slot) if guns & (1 << slot) != 0)
                && s.distance(hit, yaw) < 2.25
        });
        if let Some(s) = clicked
            && let Role::Carriage(slot) | Role::Gunner(slot) = s.role
            && let Some(post) = gunner(slot)
        {
            return Some(post);
        }
    }
    if can_drive && free(0) {
        return Some(0);
    }
    let target =
        nearest(&|i, s| (s.role != Role::Driver || can_drive) && (free(i) || s.blocked(guns)))?;
    if let Role::Carriage(slot) = target.role
        && target.blocked(guns)
    {
        return gunner(slot).or_else(|| {
            nearest(&|i, s| free(i) && !s.blocked(guns) && (can_drive || s.role != Role::Driver))
                .map(|s| s.id)
        });
    }
    Some(target.id)
}

pub(crate) fn by_id(kind: usize, id: usize) -> Option<Seat> {
    layout(kind).iter().find(|seat| seat.id == id).copied()
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn native_dismount_policy_preserves_seat_floor_search_and_helm_rotation() {
        let helm = policy(0);
        let passenger = policy(1);
        assert!(helm.floor_search && passenger.floor_search);
        assert_eq!(helm.rotate, seat_rider::PLAYER | seat_rider::LIVING);
        assert_eq!(passenger.rotate, seat_rider::LIVING);
        assert_eq!(helm.yaw_limit, 105.);
    }

    #[test]
    fn released_layout_counts_and_ids() {
        for (kind, count) in [11, 17, 12, 12, 15, 10, 34].into_iter().enumerate() {
            assert_eq!(layout(kind).len(), count);
            assert_eq!(layout(kind)[0].role, Role::Driver);
            for id in 0..count {
                assert!(by_id(kind, id).is_some());
            }
        }
        assert_eq!(layout(1)[10].id, 13);
        assert_eq!(usable(5, 15), 10);
        assert_eq!(usable(6, 1023), 30);
        assert_eq!(usable(0, 5), 9);
    }

    #[test]
    fn gun_click_precedes_helm_and_busy_gun_falls_back() {
        let hit = COG[3].local;
        assert_eq!(choose(0, 0, 1, hit, 0., true, true), Some(5));
        assert_eq!(choose(0, 1 << 5, 1, hit, 0., true, true), Some(0));
        assert_eq!(choose(0, 1 | (1 << 5), 1, hit, 0., true, true), Some(4));
        assert_eq!(choose(0, 0, 0, hit, 0., true, true), Some(0));
    }

    #[test]
    fn only_installed_gunner_stations_grant_firing_control() {
        // Seatable.java:309-315.
        assert_eq!(by_id(0, 5).unwrap().gunner_slot(1), Some(0));
        assert_eq!(by_id(0, 5).unwrap().gunner_slot(0), None);
        assert_eq!(by_id(0, 6).unwrap().gunner_slot(1), None);
        assert_eq!(by_id(0, 3).unwrap().gunner_slot(1), None);
        assert_eq!(by_id(0, 0).unwrap().gunner_slot(1), None);
    }

    #[test]
    fn stable_seat_geometry_rotates_and_non_driver_cannot_take_helm() {
        let s = COG[3];
        assert!(s.distance([1.8, 0.4, -0.7], 90.) < 1e-12);
        assert_eq!(choose(0, 1, 0, [1.8, 0.4, -0.7], 90., true, false), Some(3));
        assert_eq!(choose(4, (1 << 15) - 2, 0, [0.; 3], 0., false, false), None);
    }
}

/// Saved helm identity, independently checked against the native stable seat.
#[derive(Default, Serialize, Deserialize)]
pub struct Seats {
    driver: [i32; 4],
}

fn uuid_words(uuid: [u8; 16]) -> [i32; 4] {
    std::array::from_fn(|i| i32::from_be_bytes(uuid[i * 4..i * 4 + 4].try_into().unwrap()))
}

impl Seats {
    /// Missing state is an unused helm; malformed saved state is not.
    pub fn decode(data: Option<&[u8]>) -> Option<Self> {
        match data {
            Some(bytes) => fastnbt::from_bytes(bytes).ok(),
            None => Some(Self::default()),
        }
    }

    pub fn is_driver(&self, uuid: [u8; 16]) -> bool {
        self.driver != [0; 4] && self.driver == uuid_words(uuid)
    }

    pub fn vacant(&self) -> bool {
        self.driver == [0; 4]
    }

    pub fn assign_driver(&mut self, uuid: [u8; 16]) -> bool {
        if !self.vacant() || uuid == [0; 16] {
            return false;
        }
        self.driver = uuid_words(uuid);
        true
    }

    pub(crate) fn reconcile_helm(
        &mut self,
        pilot: Option<(i32, [u8; 16], bool)>,
    ) -> (Option<i32>, bool) {
        let driver = pilot.filter(|&(_, uuid, _)| self.is_driver(uuid));
        let changed = self.clear_absent_driver(driver.is_some());
        if let Some((id, uuid, false)) = pilot
            && self.assign_driver(uuid)
        {
            return (Some(id), true);
        }
        (driver.map(|(id, _, _)| id), changed)
    }

    pub fn clear_absent_driver(&mut self, driver_present: bool) -> bool {
        if self.vacant() || driver_present {
            return false;
        }
        self.driver = [0; 4];
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_helm_state_is_not_a_vacant_helm() {
        assert!(Seats::decode(None).unwrap().vacant());
        assert!(Seats::decode(Some(&[0])).is_none());
        let bytes = fastnbt::to_bytes(&Seats::default()).unwrap();
        assert!(Seats::decode(Some(&bytes)).unwrap().vacant());
        assert!(!Seats::default().assign_driver([0; 16]));
    }

    #[test]
    fn only_the_eligible_helm_occupant_keeps_or_claims_control() {
        let captain = [1; 16];
        let guest = [2; 16];
        let mate = [3; 16];
        let mut seats = Seats::default();
        assert!(seats.assign_driver(captain));
        assert_eq!(
            seats.reconcile_helm(Some((12, captain, true))),
            (Some(12), false)
        );
        assert_eq!(seats.reconcile_helm(Some((9, guest, true))), (None, true));
        assert_eq!(
            seats.reconcile_helm(Some((23, mate, false))),
            (Some(23), true)
        );
        assert_eq!(seats.reconcile_helm(None), (None, true));
    }

    #[test]
    fn helm_is_persistent_and_never_passes_to_a_guest_implicitly() {
        let captain = [0xf0; 16];
        let guest = [0x42; 16];
        let mut seats = Seats::default();
        assert!(seats.assign_driver(captain));
        assert!(!seats.assign_driver(guest));
        let bytes = fastnbt::to_bytes(&seats).unwrap();
        let mut seats: Seats = fastnbt::from_bytes(&bytes).unwrap();
        assert!(seats.is_driver(captain));
        assert!(!seats.is_driver(guest));
        assert!(!seats.clear_absent_driver(true));
        assert!(seats.clear_absent_driver(false));
        assert!(!seats.is_driver(guest));
        assert!(seats.assign_driver(guest));
        assert!(seats.is_driver(guest));
        assert!(!seats.is_driver(captain));
    }
}
