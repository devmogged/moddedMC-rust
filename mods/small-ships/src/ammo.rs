use moddedmc_api::entities::Entity;
use rand::Rng;
use serde::{Deserialize, Serialize};

const PREFERENCE: &str = "smallships:preferred_round";

#[derive(Deserialize, Serialize)]
struct Preference {
    kind: u8,
}

pub(crate) fn preference(player: Entity<'_>) -> Option<Ammo> {
    let bytes = player.data(PREFERENCE)?;
    Ammo::from_code(fastnbt::from_bytes::<Preference>(&bytes).ok()?.kind)
}

pub(crate) fn cycle_ammo(
    player: Entity<'_>,
    available: impl Iterator<Item = Ammo>,
    wheel: i8,
) -> Option<Ammo> {
    let owned = available.fold(0u8, |mask, ammo| mask | (1 << ammo.code()));
    let current = preference(player)
        .filter(|ammo| owned & (1 << ammo.code()) != 0)
        .or_else(|| {
            (0..3)
                .find(|&kind| owned & (1 << kind) != 0)
                .and_then(Ammo::from_code)
        })?;
    let kind = (1..=3)
        .map(|step| {
            (i8::try_from(current.code()).unwrap() + step * wheel.signum()).rem_euclid(3) as u8
        })
        .find(|&kind| owned & (1 << kind) != 0)?;
    let bytes = fastnbt::to_bytes(&Preference { kind }).ok()?;
    player
        .set_data(PREFERENCE, &bytes)
        .then(|| Ammo::from_code(kind))
        .flatten()
}

pub(crate) fn preference_message(ammo: Ammo) -> &'static str {
    match ammo {
        Ammo::Ball => "Cannon ball",
        Ammo::Chain => "Chained shot",
        Ammo::Grape => "Grape shot",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ammo {
    Ball,
    Chain,
    Grape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AmmoStock {
    ammo: Ammo,
    count: u32,
}

impl AmmoStock {
    /// Saved stack IDs are authoritative custom item IDs, not the client carrier.
    /// The host writes an integer count for each nonempty saved stack.
    pub(crate) fn from_stack(
        stack: &std::collections::HashMap<String, fastnbt::Value>,
    ) -> Option<Option<Self>> {
        use fastnbt::Value;
        if stack.is_empty() {
            return Some(None);
        }
        let Value::String(id) = stack.get("id")? else {
            return None;
        };
        let Some(ammo) = Ammo::from_item(id) else {
            return Some(None);
        };
        let Value::Int(count) = stack.get("count")? else {
            return None;
        };
        let count = u32::try_from(*count)
            .ok()
            .filter(|n| (1..=99).contains(n))?;
        Some(Some(Self { ammo, count }))
    }
}

pub(crate) fn stock_totals(stocks: impl Iterator<Item = AmmoStock>) -> [u32; 3] {
    let mut counts = [0u32; 3];
    for stock in stocks {
        let count = &mut counts[usize::from(stock.ammo.code())];
        *count = count.saturating_add(stock.count);
    }
    counts
}

pub(crate) fn publish_choices(player: Entity<'_>, mount: i32, selected: Ammo, counts: [u32; 3]) {
    let (Some(presentation), Some(viewer)) = (
        crate::cannon_controls::PRESENTATION.get(),
        player.as_player(),
    ) else {
        return;
    };
    presentation.set_mount_choices(&viewer, mount, 8, &choice_rows(counts, selected));
}

pub(crate) fn clear_choices(player: Entity<'_>, mount: i32) {
    if let (Some(presentation), Some(viewer)) = (
        crate::cannon_controls::PRESENTATION.get(),
        player.as_player(),
    ) {
        presentation.set_mount_choices(&viewer, mount, 0, &[]);
    }
}

fn choice_rows(
    counts: [u32; 3],
    selected: Ammo,
) -> Vec<moddedmc_api::client_presentation::MountChoice<'static>> {
    let mut rows = Vec::with_capacity(3);
    let selected = if counts[usize::from(selected.code())] != 0 {
        selected
    } else {
        (0..3)
            .find(|&index| counts[usize::from(index)] != 0)
            .and_then(Ammo::from_code)
            .unwrap_or(Ammo::Ball)
    };
    for ammo in [Ammo::Ball, Ammo::Chain, Ammo::Grape] {
        let count = counts[usize::from(ammo.code())];
        if count != 0 || (ammo == Ammo::Ball && counts == [0; 3]) {
            rows.push(moddedmc_api::client_presentation::MountChoice {
                model: ammo.item_id(),
                count: count.min(99999),
                selected: ammo == selected,
            });
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AmmoSource {
    Hold(usize),
    Shooter(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlannedRound {
    pub source: AmmoSource,
    pub ammo: Ammo,
}

/// Plan against copies of the two inventories, in their original slot order.
/// A plan is not a reservation: neither inventory is modified here.
pub(crate) fn plan_rounds(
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
    fn item_id(self) -> &'static str {
        match self {
            Self::Ball => "smallships:cannon_ball",
            Self::Chain => "smallships:chained_shot",
            Self::Grape => "smallships:grape_shot",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ball => "ball",
            Self::Chain => "chain",
            Self::Grape => "grape",
        }
    }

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
        crate::config::get().ship_general_cannon_damage
            * match self {
                Self::Ball => 1.5,
                Self::Chain => 1.,
                Self::Grape => 0.6,
            }
    }

    /// A dry block impact uses the block damage factor, not crew damage.
    pub fn block_blast_power(self, destruction: f32, in_water: bool) -> Option<f32> {
        let power = destruction
            * match self {
                Self::Ball => 1.5,
                Self::Chain => 1.,
                Self::Grape => 0.5,
            };
        (!in_water && power > 0. && power <= 64.).then_some(power)
    }

    pub(crate) fn speed(self) -> f64 {
        2.6 * match self {
            Self::Ball => 1.,
            Self::Chain => 0.75,
            Self::Grape => 0.6,
        }
    }

    pub fn velocities(
        self,
        direction: [f64; 3],
        fine_grain: bool,
        rng: &mut impl Rng,
    ) -> Vec<[f64; 3]> {
        let count = if self == Self::Grape { 6 } else { 1 };
        let speed = self.speed() * if fine_grain { 1.5 } else { 1. };
        (0..count)
            .map(|index| {
                // Vanilla projectile spread uses triangular noise on each axis.
                let spread = 0.0172275 * if index == 0 { 1. } else { 7. };
                direction
                    .map(|v| (v + (rng.random::<f64>() - rng.random::<f64>()) * spread) * speed)
            })
            .collect()
    }

    /// AbstractCannonBall.java:185-195: grape expires anywhere once its
    /// counter exceeds 40; the over-200 limit applies only while in water.
    /// Count completed moves, not the initial counter.
    pub fn expired(self, completed_moves: u16, in_water: bool) -> bool {
        (self == Self::Grape && completed_moves >= 42) || (in_water && completed_moves >= 202)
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
    #[serde(default)]
    pub fine_grain: bool,
    #[serde(default)]
    pub use_mount_aim: bool,
}

impl Charge {
    /// A released cannon cannot be both reloading and newly fuzing. Keep
    /// invalid saved charges intact, but never spawn from them.
    pub fn valid(&self, next_fire: i64) -> bool {
        Ammo::from_code(self.ammo).is_some()
            && self.owner != [0; 4]
            && next_fire >= 0
            && self.due >= next_fire
            && (-10. ..=10.).contains(&self.yaw_offset)
            && (-60. ..=20.).contains(&self.pitch)
    }

    pub fn owner_uuid(&self) -> [u8; 16] {
        let mut bytes = [0; 16];
        for (index, word) in self.owner.iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        bytes
    }

    // ShipCannon.java:68-79; Cannon.java:133-148: orientation is refreshed
    // before the fuse fires. Keep the committed side and saved fallback.
    pub(crate) fn discharge_aim(
        &self,
        hull_yaw: f64,
        mount: u8,
        look: Option<(f64, f64)>,
    ) -> (f64, f64) {
        match look {
            Some((yaw, pitch)) if yaw.is_finite() && pitch.is_finite() => {
                station_aim(hull_yaw, yaw, pitch, mount.is_multiple_of(2))
            }
            _ => (self.yaw_offset, self.pitch),
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Gun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    pub next_fire: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<Charge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<Aim>,
}

impl Gun {
    fn ready(&self, right: bool, now: i64) -> bool {
        self.slot.is_some_and(|slot| (slot % 2 == 0) == right)
            && self.charge.is_none()
            && self.next_fire >= 0
            && now >= self.next_fire
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Aim {
    rotation: f64,
    angle: f64,
}

impl Aim {
    pub fn new(angle: f64, rotation: f64) -> Option<Self> {
        (angle.is_finite() && rotation.is_finite()).then(|| Self {
            angle: angle.clamp(-10., 30.),
            rotation: rotation.clamp(-10., 10.),
        })
    }

    pub fn from_look(yaw: f64, look: f64, pitch: f64, right: bool) -> Option<Self> {
        let (offset, pitch) = station_aim(yaw, look, pitch, right);
        Self::new(-pitch, if right { offset } else { -offset })
    }

    pub(crate) fn pointer(self, right: bool, [dx, dy]: [f32; 2]) -> Option<Self> {
        let traverse = f64::from(dx) * if right { 0.15 } else { -0.15 };
        Self::new(self.angle - f64::from(dy) * 0.15, self.rotation + traverse)
    }

    pub fn angles(self, right: bool) -> (f64, f64) {
        (
            if right { self.rotation } else { -self.rotation },
            -self.angle,
        )
    }

    fn valid(self) -> bool {
        (-10. ..=30.).contains(&self.angle) && (-10. ..=10.).contains(&self.rotation)
    }
}

/// Legacy count/deadline and contiguous guns migrate to explicit mount slots.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct CannonData {
    pub installed: u8,
    #[serde(default)]
    next_fire: i64,
    #[serde(default)]
    pub guns: Vec<Gun>,
    #[serde(default)]
    broadside_aim: [Aim; 2],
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
                    aim: None,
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
            if occupied & bit != 0 || gun.aim.is_some_and(|aim| !aim.valid()) {
                return false;
            }
            occupied |= bit;
        }
        self.guns.sort_unstable_by_key(|gun| gun.slot);
        self.broadside_aim.iter().all(|aim| aim.valid())
    }

    pub fn set_aim(&mut self, right: bool, station: Option<u8>, aim: Aim) -> Option<bool> {
        if let Some(slot) = station {
            let gun = self.guns.iter_mut().find(|gun| gun.slot == Some(slot))?;
            return Some(gun.aim.replace(aim) != Some(aim));
        }
        let old = std::mem::replace(&mut self.broadside_aim[usize::from(right)], aim);
        Some(old != aim)
    }

    pub(crate) fn stored_aim(&self, right: bool, station: Option<u8>) -> Aim {
        if let Some(slot) = station {
            self.guns
                .iter()
                .find(|gun| gun.slot == Some(slot))
                .and_then(|gun| gun.aim)
                .unwrap_or_default()
        } else {
            self.broadside_aim[usize::from(right)]
        }
    }

    pub fn aim(&self, slot: u8, manned: bool) -> (f64, f64) {
        let right = slot.is_multiple_of(2);
        self.stored_aim(right, manned.then_some(slot)).angles(right)
    }

    pub fn ready_mounts(&self, slots: u16, now: i64) -> impl Iterator<Item = u8> + '_ {
        self.guns.iter().filter_map(move |gun| {
            let slot = gun.slot?;
            (slots & (1 << slot) != 0 && gun.ready(slot.is_multiple_of(2), now)).then_some(slot)
        })
    }

    #[cfg(test)]
    fn install(&mut self, capacity: u8) -> bool {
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

    /// The dockyard selects a specific carriage, rather than a count.
    /// Only changes local state; caller must arrange the item debit separately.
    pub(crate) fn install_at(&mut self, capacity: u8, slot: u8) -> bool {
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

    pub(crate) fn remove_at(&mut self, capacity: u8, slot: u8) -> bool {
        if !self.normalize(capacity) {
            return false;
        }
        let Some(index) = self
            .guns
            .iter()
            .position(|gun| gun.slot == Some(slot) && gun.charge.is_none())
        else {
            return false;
        };
        self.guns.remove(index);
        self.installed -= 1;
        true
    }

    /// Stock item-use can debit only its borrowed stack. Keep planning
    /// separate from admission so no hold or other inventory slot is charged.
    pub fn ignite(
        &mut self,
        capacity: u8,
        slots: u16,
        now: i64,
        preferred: Ammo,
        available: u32,
        mut charge: impl FnMut(Ammo) -> Charge,
    ) -> u32 {
        if !self.normalize(capacity) {
            return 0;
        }
        let ready = |gun: &Gun| {
            gun.slot
                .is_some_and(|slot| slots & (1 << slot) != 0 && gun.ready(slot % 2 == 0, now))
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
            let pending = charge(round.ammo);
            if !pending.valid(gun.next_fire)
                || pending
                    .due
                    .checked_sub(now)
                    .is_none_or(|delay| !(10..=19).contains(&delay))
            {
                break;
            }
            gun.charge = Some(pending);
            used += 1;
        }
        used
    }

    /// Hypothetical independent broadsides; no source or gun is reserved.
    pub(crate) fn preview(
        &self,
        now: i64,
        hold: &[Option<AmmoStock>],
        shooter: &[Option<AmmoStock>],
    ) -> String {
        let stock = |slots: &[Option<AmmoStock>]| {
            [Ammo::Ball, Ammo::Chain, Ammo::Grape].map(|ammo| {
                slots
                    .iter()
                    .flatten()
                    .filter(|s| s.ammo == ammo)
                    .map(|s| s.count)
                    .sum::<u32>()
            })
        };
        let [hb, hc, hg] = stock(hold);
        let [pb, pc, pg] = stock(shooter);
        let mut text = format!(
            "Ammo preview (read-only; viewer as shooter). Hold ball/chain/grape: {hb}/{hc}/{hg}. Your main inventory: {pb}/{pc}/{pg}."
        );
        for right in [false, true] {
            let ready = self.guns.iter().filter(|gun| gun.ready(right, now)).count();
            let side = if right { "Starboard" } else { "Port" };
            text.push_str(&format!("\n{side}: {ready} ready."));
            for preferred in [Ammo::Ball, Ammo::Chain, Ammo::Grape] {
                let plan = plan_rounds(preferred, hold, shooter, ready);
                let hold_count = plan
                    .iter()
                    .filter(|round| matches!(round.source, AmmoSource::Hold(_)))
                    .count();
                let rounds = plan
                    .iter()
                    .map(|round| round.ammo.name())
                    .collect::<Vec<_>>()
                    .join(", ");
                let rounds = if rounds.is_empty() { "none" } else { &rounds };
                text.push_str(&format!(
                    " {} preference: {rounds} ({hold_count} hold, {} player).",
                    preferred.name(),
                    plan.len() - hold_count
                ));
            }
        }
        text
    }
}

/// Minecraft's positive yaw points to the ship's right from its forward
/// heading. Straight ahead/behind select the left side, as in the release.
pub fn broadside(ship_yaw: f64, look_yaw: f64, pitch: f64) -> (bool, f64, f64) {
    let relative = (look_yaw - ship_yaw + 180.).rem_euclid(360.) - 180.;
    let right = relative > 0. && relative < 180.;
    let (offset, pitch) = station_aim(ship_yaw, look_yaw, pitch, right);
    (right, offset, pitch)
}

pub(crate) fn station_aim(ship_yaw: f64, look_yaw: f64, pitch: f64, right: bool) -> (f64, f64) {
    let relative = (look_yaw - ship_yaw + 180.).rem_euclid(360.) - 180.;
    let side = if right { 90. } else { -90. };
    let offset = (relative - side + 180.).rem_euclid(360.) - 180.;
    (offset.clamp(-10., 10.), pitch.clamp(-30., 10.))
}

// Cannonable.java:66-93: a driver volley skips occupied gunner stations;
// a gunner fires only their own mount, independently of the helm's aim.
pub(crate) fn firing_slots(right: bool, manned: u16, station: Option<u8>, driver: bool) -> u16 {
    if let Some(slot) = station {
        return 1 << slot;
    }
    if driver {
        (if right { 0x5555 } else { 0xaaaa }) & !manned
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ammo_picker_counts_and_selection_follow_available_stock() {
        let counts = stock_totals(
            [
                AmmoStock {
                    ammo: Ammo::Chain,
                    count: 16,
                },
                AmmoStock {
                    ammo: Ammo::Grape,
                    count: 7,
                },
                AmmoStock {
                    ammo: Ammo::Chain,
                    count: 3,
                },
            ]
            .into_iter(),
        );
        assert_eq!(counts, [0, 19, 7]);
        let rows = choice_rows(counts, Ammo::Grape);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model, "smallships:chained_shot");
        assert_eq!(rows[0].count, 19);
        assert!(!rows[0].selected && rows[1].selected);
        assert!(choice_rows(counts, Ammo::Ball)[0].selected);
        let empty = choice_rows([0; 3], Ammo::Grape);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].model, "smallships:cannon_ball");
        assert_eq!(empty[0].count, 0);
    }

    #[test]
    fn pointer_traverse_tracks_both_sides_and_clamps_elevation() {
        let aim = Aim::default();
        assert_eq!(
            aim.pointer(true, [100., -500.]).unwrap().angles(true),
            (10., -30.)
        );
        assert_eq!(
            aim.pointer(false, [100., 500.]).unwrap().angles(false),
            (10., 10.)
        );
    }

    #[test]
    fn carriage_removal_preserves_other_slots() {
        let mut guns = CannonData::default();
        assert!(guns.install_at(6, 5));
        assert!(guns.install_at(6, 2));
        assert!(guns.remove_at(6, 5));
        assert!(!guns.remove_at(6, 5));
        assert_eq!(guns.installed, 1);
        assert_eq!(guns.guns[0].slot, Some(2));
    }
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn fuse_uses_current_aim_without_switching_the_committed_mount() {
        let charge = Charge {
            ammo: Ammo::Ball.code(),
            owner: [1, 2, 3, 4],
            due: 110,
            yaw_offset: 2.,
            pitch: -3.,
            fine_grain: false,
            use_mount_aim: false,
        };
        let (yaw, pitch) = charge.discharge_aim(0., 0, Some((98., -20.)));
        assert!((yaw - 8.).abs() < 1e-9);
        assert!((pitch + 20.).abs() < 1e-9);
        let (yaw, pitch) = charge.discharge_aim(0., 0, Some((-85., -45.)));
        assert!((yaw + 10.).abs() < 1e-9);
        assert!((pitch + 30.).abs() < 1e-9);
        for look in [None, Some((f64::NAN, 0.))] {
            let (yaw, pitch) = charge.discharge_aim(0., 0, look);
            assert!((yaw - 2.).abs() < 1e-9);
            assert!((pitch + 3.).abs() < 1e-9);
        }
    }

    #[test]
    fn gunner_fires_own_mount_and_driver_skips_manned_guns() {
        // Cannonable.java:66-93; ShipCannon.java:123-153.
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
            fine_grain: false,
            use_mount_aim: false,
        };
        let manned = 1 << 2;
        assert_eq!(
            data.ignite(
                4,
                firing_slots(true, manned, None, true),
                100,
                Ammo::Ball,
                4,
                charge
            ),
            1
        );
        assert!(data.guns[0].charge.is_some());
        assert!(data.guns[2].charge.is_none());
        assert_eq!(
            data.ignite(
                4,
                firing_slots(false, manned, Some(2), false),
                100,
                Ammo::Chain,
                4,
                charge
            ),
            1
        );
        assert_eq!(
            data.guns[2].charge.as_ref().unwrap().ammo,
            Ammo::Chain.code()
        );
        assert!(data.guns[1].charge.is_none());
        assert!(data.guns[3].charge.is_none());
        assert_eq!(
            data.ignite(
                4,
                firing_slots(true, manned, Some(2), false),
                100,
                Ammo::Ball,
                4,
                charge
            ),
            0
        );
        assert_eq!(firing_slots(true, manned, None, false), 0);
        assert_eq!(station_aim(0., 95., 0., true), (5., 0.));
        assert_eq!(station_aim(0., -85., 0., false), (5., 0.));
    }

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
    fn saved_ammo_identity_and_count_drive_read_only_preview() {
        use fastnbt::Value;
        let stack = |id: &str, count| {
            std::collections::HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let ball = AmmoStock::from_stack(&stack("smallships:cannon_ball", 1)).unwrap();
        let chain = AmmoStock::from_stack(&stack("smallships:chained_shot", 2)).unwrap();
        assert_eq!(
            AmmoStock::from_stack(&stack("minecraft:iron_nugget", 16)),
            Some(None)
        );
        assert!(AmmoStock::from_stack(&stack("smallships:cannon_ball", 0)).is_none());
        assert!(AmmoStock::from_stack(&stack("smallships:cannon_ball", -1)).is_none());
        let mut data = CannonData::default();
        for _ in 0..4 {
            assert!(data.install(4));
        }
        data.guns[1].next_fire = 101;
        let before = fastnbt::to_bytes(&data).unwrap();
        let preview = data.preview(100, &[None, ball], &[chain]);
        assert!(preview.contains("Hold ball/chain/grape: 1/0/0. Your main inventory: 0/2/0."));
        assert!(preview.contains("Port: 1 ready."));
        assert!(preview.contains("Starboard: 2 ready."));
        assert!(preview.contains("chain preference: chain, chain (0 hold, 2 player)."));
        assert!(preview.contains("ball preference: ball, chain (1 hold, 1 player)."));
        assert_eq!(fastnbt::to_bytes(&data).unwrap(), before);
    }

    #[test]
    fn invalid_pending_charge_never_admits_or_becomes_ready() {
        let charge = Charge {
            ammo: Ammo::Ball.code(),
            owner: [1, 2, 3, 4],
            due: 110,
            yaw_offset: 0.,
            pitch: 0.,
            fine_grain: false,
            use_mount_aim: false,
        };
        assert!(charge.valid(100));
        assert!(!charge.valid(111));
        assert!(
            !Charge {
                owner: [0; 4],
                ..charge.clone()
            }
            .valid(0)
        );
        assert!(
            !Charge {
                ammo: 9,
                ..charge.clone()
            }
            .valid(0)
        );
        assert!(
            !Charge {
                pitch: f64::NAN,
                ..charge.clone()
            }
            .valid(0)
        );
        assert!(
            !Charge {
                yaw_offset: 11.,
                ..charge.clone()
            }
            .valid(0)
        );
        let mut data = CannonData::default();
        assert!(data.install(2));
        assert_eq!(
            data.ignite(2, 0x5555, 100, Ammo::Ball, 1, |_| Charge {
                due: 99,
                ..charge.clone()
            }),
            0
        );
        assert!(data.guns[0].charge.is_none());
        data.guns[0].next_fire = -1;
        assert_eq!(
            data.ignite(2, 0x5555, 100, Ammo::Ball, 1, |_| charge.clone()),
            0
        );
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
            let shots = ammo.velocities([0., 0., 1.], false, &mut rng);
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
    fn block_impacts_use_ammunition_destruction_factors_only_when_dry() {
        for (ammo, factor) in [(Ammo::Ball, 1.5), (Ammo::Chain, 1.), (Ammo::Grape, 0.5)] {
            assert_eq!(ammo.block_blast_power(1., false), Some(factor));
            assert_eq!(ammo.block_blast_power(2., false), Some(2. * factor));
            assert_eq!(ammo.block_blast_power(1., true), None);
            assert_eq!(ammo.block_blast_power(0., false), None);
        }
        assert_eq!(Ammo::Chain.block_blast_power(64., false), Some(64.));
        assert_eq!(Ammo::Ball.block_blast_power(100., false), None);
    }

    #[test]
    fn grape_pellets_expire_earlier_and_water_changes_gravity() {
        for in_water in [false, true] {
            assert!(!Ammo::Grape.expired(41, in_water));
            assert!(Ammo::Grape.expired(42, in_water));
            for ammo in [Ammo::Ball, Ammo::Chain] {
                assert!(!ammo.expired(42, in_water));
                assert!(!ammo.expired(201, in_water));
                assert_eq!(ammo.expired(202, in_water), in_water);
                assert_eq!(ammo.expired(u16::MAX, in_water), in_water);
            }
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
            fine_grain: false,
            use_mount_aim: false,
        };
        assert_eq!(data.ignite(4, 0x5555, 100, Ammo::Ball, 2, charge), 2);
        assert_eq!(data.ignite(4, 0x5555, 100, Ammo::Chain, 2, charge), 0);
        assert_eq!(data.ignite(4, 0xaaaa, 100, Ammo::Grape, 1, charge), 1);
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
        assert_eq!(restored.ignite(4, 0x5555, 184, Ammo::Chain, 1, charge), 0);
        assert_eq!(
            restored.ignite(4, 0x5555, 185, Ammo::Chain, 1, |ammo| Charge {
                due: 195,
                ..charge(ammo)
            }),
            1
        );
        assert_eq!(
            restored.guns[0].charge.as_ref().unwrap().ammo,
            Ammo::Chain.code()
        );
        assert_eq!(restored.ignite(1, 0xaaaa, 185, Ammo::Ball, 1, charge), 0);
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
            fine_grain: false,
            use_mount_aim: false,
        };
        assert_eq!(data.ignite(4, 0x5555, 100, Ammo::Chain, 0, charge), 0);
        assert_eq!(data.ignite(4, 0x5555, 100, Ammo::Chain, 1, charge), 1);
        assert!(data.guns[0].charge.is_some());
        assert!(data.guns[2].charge.is_none());
        assert_eq!(data.ignite(4, 0x5555, 100, Ammo::Grape, 1, charge), 1);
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
            ..CannonData::default()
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
            fine_grain: false,
            use_mount_aim: false,
        };
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let mut restored: CannonData = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.ignite(6, 0xaaaa, 100, Ammo::Ball, 3, charge), 1);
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
        assert_eq!(legacy.ignite(6, 0x5555, 200, Ammo::Ball, 1, charge), 0);
    }
}
#[test]
fn saved_aim_is_separate_for_each_broadside_and_gunner_station() {
    let mut data = CannonData::default();
    assert!(data.install(4));
    assert!(data.install(4));
    let right = Aim::new(80., 12.).unwrap();
    let left = Aim::new(-30., 5.).unwrap();
    let station = Aim::new(9., -2.).unwrap();
    assert_eq!(data.set_aim(true, None, right), Some(true));
    assert_eq!(data.set_aim(false, None, left), Some(true));
    assert_eq!(data.set_aim(false, Some(1), station), Some(true));
    assert!(Aim::new(f64::NAN, 0.).is_none());
    assert_eq!(data.set_aim(true, Some(3), right), None);
    let bytes = fastnbt::to_bytes(&data).unwrap();
    let mut loaded: CannonData = fastnbt::from_bytes(&bytes).unwrap();
    assert!(loaded.normalize(4));
    assert_eq!(loaded.aim(0, false), (10., -30.));
    assert_eq!(loaded.aim(0, true), (0., 0.));
    assert_eq!(loaded.aim(1, false), (-5., 10.));
    assert_eq!(loaded.aim(1, true), (2., -9.));
}
