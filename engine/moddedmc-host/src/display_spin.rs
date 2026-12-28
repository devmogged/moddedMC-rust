//! Server-side detection and offload of constant-angular-velocity display rotations.
//!
//! When a `BlockDisplay` or `ItemDisplay` rotates rigidly at constant angular velocity
//! (such as Create windmills, shafts, cogwheels, and bearings) and every tracking viewer
//! supports `COMPACT_ENTITY_ANIMATION` (`0x1000`), the host sends a compact
//! `moddedmc:display_spin` packet once and elides ongoing per-tick `set_entity_data`
//! transform updates until motion changes or stops.

use std::{
    collections::HashMap,
    sync::{LazyLock, RwLock},
};

use pumpkin_core::{entity::EntityBase, net::java::JavaClient, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;

use crate::companion::COMPACT_ENTITY_ANIMATION;

const CHANNEL: &str = "moddedmc:display_spin";
const VERSION: u8 = 1;
const REFRESH_TICKS: i64 = 600;
const MIN_DT: i64 = 1;
const MAX_DT: i64 = 20;
const MIN_THETA: f32 = 1e-4;
const MAX_AXIS_COS_DIFF: f32 = 0.9995;
const MAX_RATE_DIFF: f32 = 5e-4;
const MAX_TRANS_ERROR: f32 = 2e-3;
const MIN_QUAT_DOT: f32 = 0.9998;

#[derive(Clone, Copy, Debug)]
struct ActiveSpin {
    axis: [f32; 3],
    rad_per_tick: f32,
    start_q: [f32; 4],
    start_trans: [f32; 3],
    start_tick: i64,
}

static ACTIVE_SPINS: LazyLock<RwLock<HashMap<i32, ActiveSpin>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpinOutcome {
    /// Not currently offloaded; caller should apply a normal diff update.
    PassThrough,
    /// Offloaded via `moddedmc:display_spin`; caller should elide `set_entity_data`.
    Offloaded,
    /// Was previously offloaded and just stopped; caller must apply the full requested pose
    /// before/when restoring normal updates so the client never falls back to a stale pose.
    StoppedAndRestore,
}

#[derive(Clone, Copy, Default)]
pub struct SpinTracker {
    prev_tick: i64,
    has_prev: bool,
    prev_pos: [f64; 3],
    prev_trans: [f32; 3],
    prev_q: [f32; 4],
    prev_scale: [f32; 3],
    prev_brightness: i32,
    prev_transform_interp: i32,
    prev_position_interp: i32,
    candidate: Option<([f32; 3], f32)>,
    active: Option<ActiveSpin>,
}

#[derive(Clone, Copy)]
pub struct PoseSample {
    pub position: [f64; 3],
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    pub brightness: i32,
    pub transform_interpolation: i32,
    pub position_interpolation: i32,
}

impl SpinTracker {
    #[must_use]
    pub const fn is_streaming(&self) -> bool {
        self.active.is_some()
    }

    /// Retire a discarded display ID and forget its trajectory. The caller
    /// removes that entity, so no stop packet or pose restoration is needed.
    pub fn retire(&mut self, entity_id: i32) {
        remove_active(entity_id);
        *self = Self::default();
    }

    /// Observe a display pose update.
    pub fn observe(
        &mut self,
        world: &World,
        entity_id: i32,
        now: i64,
        pose: PoseSample,
    ) -> SpinOutcome {
        let matched_spin = self.detect_candidate(now, pose);
        let Some((axis, rad_per_tick)) = matched_spin else {
            return self.stop_or_pass(world, entity_id);
        };
        let Some(tracked) = world.entity_tracker.get_tracked_entity(entity_id) else {
            return self.stop_or_pass(world, entity_id);
        };

        let players = world.players.load();
        let mut any_viewer = false;
        for player in players.iter() {
            if !tracked.is_seen_by(&player.gameprofile.id) {
                continue;
            }
            any_viewer = true;
            let supports = player
                .client
                .java()
                .is_some_and(|c| c.extension_flags & COMPACT_ENTITY_ANIMATION != 0);
            if !supports {
                return self.stop_or_pass(world, entity_id);
            }
        }
        if !any_viewer {
            if self.active.take().is_some() {
                remove_active(entity_id);
                return SpinOutcome::StoppedAndRestore;
            }
            return SpinOutcome::PassThrough;
        }

        // Verify accumulated pose against the transmitted spin trajectory so slow axial drift
        // or rounding error cannot accumulate unboundedly while offloaded.
        let mut needs_send = true;
        if let Some(current) = self.active {
            if trajectory_matches(current, now, pose.rotation, pose.translation) {
                needs_send = now.saturating_sub(current.start_tick) >= REFRESH_TICKS;
            } else {
                self.stop(world, entity_id);
                return SpinOutcome::StoppedAndRestore;
            }
        }

        if needs_send {
            let spin = ActiveSpin {
                axis,
                rad_per_tick,
                start_q: normalize_q(pose.rotation),
                start_trans: pose.translation,
                start_tick: now,
            };
            insert_active(entity_id, spin);
            let bytes = encode_start(entity_id, spin);
            let packet = CCustomPayload::new(CHANNEL, &bytes);
            for player in players.iter() {
                if tracked.is_seen_by(&player.gameprofile.id) {
                    player.try_send_client_packet(&packet);
                }
            }
            self.active = Some(spin);
        }
        SpinOutcome::Offloaded
    }

    fn detect_candidate(&mut self, now: i64, pose: PoseSample) -> Option<([f32; 3], f32)> {
        let mut matched_spin: Option<([f32; 3], f32)> = None;
        if self.has_prev {
            let dt = now - self.prev_tick;
            if (MIN_DT..=MAX_DT).contains(&dt)
                && f64_eq(self.prev_pos, pose.position)
                && f32_eq(self.prev_scale, pose.scale)
                && self.prev_brightness == pose.brightness
                && self.prev_transform_interp == pose.transform_interpolation
                && self.prev_position_interp == pose.position_interpolation
                && let Some((axis, rate)) = detect_rigid_rotation(
                    self.prev_q,
                    pose.rotation,
                    self.prev_trans,
                    pose.translation,
                    dt as f32,
                )
            {
                if let Some((cand_axis, cand_rate)) = self.candidate
                    && dot3(axis, cand_axis) >= MAX_AXIS_COS_DIFF
                    && (rate - cand_rate).abs() <= MAX_RATE_DIFF
                {
                    matched_spin = Some((axis, rate));
                } else {
                    self.candidate = Some((axis, rate));
                }
            } else {
                self.candidate = None;
            }
        }

        self.has_prev = true;
        self.prev_tick = now;
        self.prev_pos = pose.position;
        self.prev_trans = pose.translation;
        self.prev_q = pose.rotation;
        self.prev_scale = pose.scale;
        self.prev_brightness = pose.brightness;
        self.prev_transform_interp = pose.transform_interpolation;
        self.prev_position_interp = pose.position_interpolation;
        matched_spin
    }

    fn stop_or_pass(&mut self, world: &World, entity_id: i32) -> SpinOutcome {
        if self.stop(world, entity_id) {
            SpinOutcome::StoppedAndRestore
        } else {
            SpinOutcome::PassThrough
        }
    }

    /// Stops an active spin and returns `true` if the entity was previously offloaded.
    pub fn stop(&mut self, world: &World, entity_id: i32) -> bool {
        if self.active.take().is_none() {
            return false;
        }
        self.candidate = None;
        remove_active(entity_id);
        let Some(tracked) = world.entity_tracker.get_tracked_entity(entity_id) else {
            return true;
        };
        let bytes = encode_stop(entity_id);
        let packet = CCustomPayload::new(CHANNEL, &bytes);
        for player in world.players.load().iter() {
            if tracked.is_seen_by(&player.gameprofile.id)
                && player
                    .client
                    .java()
                    .is_some_and(|c| c.extension_flags & COMPACT_ENTITY_ANIMATION != 0)
            {
                player.try_send_client_packet(&packet);
            }
        }
        true
    }
}

pub fn remove_entity(entity_id: i32) {
    remove_active(entity_id);
}

pub fn send_on_pairing(client: &JavaClient, entity: &dyn EntityBase) {
    if client.extension_flags & COMPACT_ENTITY_ANIMATION == 0 {
        return;
    }
    let id = entity.get_entity().entity_id;
    let spin = {
        let guard = ACTIVE_SPINS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(&id).copied()
    };
    let Some(mut spin) = spin else {
        return;
    };
    let now = entity.get_entity().world.load().get_world_age();
    let elapsed = now.saturating_sub(spin.start_tick);
    if elapsed > 0 {
        let angle = spin.rad_per_tick * elapsed as f32;
        let dq = quat_from_axis_angle(spin.axis, angle);
        spin.start_q = normalize_q(quat_mul(dq, spin.start_q));
        spin.start_trans = rotate_vec(dq, spin.start_trans);
        spin.start_tick = now;
    }
    let bytes = encode_start(id, spin);
    let payload = CCustomPayload::new(CHANNEL, &bytes);
    if let Ok(packet) = client.serialize_packet(&payload) {
        client.try_enqueue_packet(packet);
    }
}

fn trajectory_matches(spin: ActiveSpin, now: i64, q: [f32; 4], trans: [f32; 3]) -> bool {
    let elapsed = now.saturating_sub(spin.start_tick) as f32;
    let dq = quat_from_axis_angle(spin.axis, spin.rad_per_tick * elapsed);
    let pred_q = normalize_q(quat_mul(dq, spin.start_q));
    let actual_q = normalize_q(q);
    let q_dot = (pred_q[0] * actual_q[0]
        + pred_q[1] * actual_q[1]
        + pred_q[2] * actual_q[2]
        + pred_q[3] * actual_q[3])
        .abs();
    if q_dot < MIN_QUAT_DOT {
        return false;
    }
    let pred_trans = rotate_vec(dq, spin.start_trans);
    (pred_trans[0] - trans[0]).abs() <= MAX_TRANS_ERROR
        && (pred_trans[1] - trans[1]).abs() <= MAX_TRANS_ERROR
        && (pred_trans[2] - trans[2]).abs() <= MAX_TRANS_ERROR
}

fn insert_active(id: i32, spin: ActiveSpin) {
    ACTIVE_SPINS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, spin);
}

fn remove_active(id: i32) {
    let mut guard = ACTIVE_SPINS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.remove(&id);
}

fn encode_start(entity_id: i32, spin: ActiveSpin) -> [u8; 49] {
    let mut out = [0u8; 49];
    out[0] = VERSION;
    out[1..5].copy_from_slice(&entity_id.to_be_bytes());
    out[5..9].copy_from_slice(&spin.axis[0].to_be_bytes());
    out[9..13].copy_from_slice(&spin.axis[1].to_be_bytes());
    out[13..17].copy_from_slice(&spin.axis[2].to_be_bytes());
    out[17..21].copy_from_slice(&spin.rad_per_tick.to_be_bytes());
    out[21..25].copy_from_slice(&spin.start_q[0].to_be_bytes());
    out[25..29].copy_from_slice(&spin.start_q[1].to_be_bytes());
    out[29..33].copy_from_slice(&spin.start_q[2].to_be_bytes());
    out[33..37].copy_from_slice(&spin.start_q[3].to_be_bytes());
    out[37..41].copy_from_slice(&spin.start_trans[0].to_be_bytes());
    out[41..45].copy_from_slice(&spin.start_trans[1].to_be_bytes());
    out[45..49].copy_from_slice(&spin.start_trans[2].to_be_bytes());
    out
}

fn encode_stop(entity_id: i32) -> [u8; 9] {
    let mut out = [0u8; 9];
    out[0] = VERSION;
    out[1..5].copy_from_slice(&entity_id.to_be_bytes());
    out[5..9].copy_from_slice(&0.0f32.to_be_bytes());
    out
}

fn detect_rigid_rotation(
    prev_q: [f32; 4],
    next_q: [f32; 4],
    prev_trans: [f32; 3],
    next_trans: [f32; 3],
    dt: f32,
) -> Option<([f32; 3], f32)> {
    let pq = normalize_q(prev_q);
    let nq = normalize_q(next_q);
    let mut dq = normalize_q(quat_mul(nq, [-pq[0], -pq[1], -pq[2], pq[3]]));
    if dq[3] < 0.0 {
        dq = [-dq[0], -dq[1], -dq[2], -dq[3]];
    }
    let w = dq[3].clamp(-1.0, 1.0);
    let theta = 2.0 * w.acos();
    let sin_half = (1.0 - w * w).max(0.0).sqrt();
    if theta < MIN_THETA || sin_half < 1e-6 {
        return None;
    }
    let expected_trans = rotate_vec(dq, prev_trans);
    if (expected_trans[0] - next_trans[0]).abs() > MAX_TRANS_ERROR
        || (expected_trans[1] - next_trans[1]).abs() > MAX_TRANS_ERROR
        || (expected_trans[2] - next_trans[2]).abs() > MAX_TRANS_ERROR
    {
        return None;
    }
    let axis = [dq[0] / sin_half, dq[1] / sin_half, dq[2] / sin_half];
    Some((axis, theta / dt))
}

fn normalize_q(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len <= 1e-7 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    }
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn quat_from_axis_angle(axis: [f32; 3], angle: f32) -> [f32; 4] {
    let (s, c) = (angle * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

fn rotate_vec(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let tx = 2.0 * (q[1] * v[2] - q[2] * v[1]);
    let ty = 2.0 * (q[2] * v[0] - q[0] * v[2]);
    let tz = 2.0 * (q[0] * v[1] - q[1] * v[0]);
    [
        v[0] + q[3] * tx + (q[1] * tz - q[2] * ty),
        v[1] + q[3] * ty + (q[2] * tx - q[0] * tz),
        v[2] + q[3] * tz + (q[0] * ty - q[1] * tx),
    ]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn f32_eq(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

fn f64_eq(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

#[cfg(test)]
mod tests {
    use super::{
        ACTIVE_SPINS, ActiveSpin, SpinTracker, detect_rigid_rotation, insert_active,
        quat_from_axis_angle, remove_active, rotate_vec, trajectory_matches,
    };

    #[test]
    fn retiring_replaced_display_forgets_only_its_trajectory() {
        // These synthetic IDs never belong to an actual display.
        let old_id = i32::MIN;
        let primary_id = i32::MIN + 1;
        let spin = ActiveSpin {
            axis: [0.0, 1.0, 0.0],
            rad_per_tick: 0.05,
            start_q: [0.0, 0.0, 0.0, 1.0],
            start_trans: [1.0, 0.0, 0.0],
            start_tick: 10,
        };
        let mut old = SpinTracker {
            has_prev: true,
            candidate: Some((spin.axis, spin.rad_per_tick)),
            active: Some(spin),
            ..SpinTracker::default()
        };
        let primary = SpinTracker {
            active: Some(spin),
            ..SpinTracker::default()
        };
        insert_active(old_id, spin);
        insert_active(primary_id, spin);
        old.retire(old_id);
        let (old_removed, primary_preserved) = {
            let active = ACTIVE_SPINS
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                !active.contains_key(&old_id),
                active.contains_key(&primary_id),
            )
        };
        remove_active(primary_id);
        assert!(old_removed);
        assert!(primary_preserved);
        assert!(primary.is_streaming());
        assert!(!old.is_streaming());
        assert!(!old.has_prev);
        assert!(old.candidate.is_none());
    }

    #[test]
    fn detects_constant_windmill_rotation_around_y() -> Result<(), &'static str> {
        let rate = 0.05f32;
        let q0 = quat_from_axis_angle([0.0, 1.0, 0.0], 0.3);
        let q1 = quat_from_axis_angle([0.0, 1.0, 0.0], 0.3 + rate * 4.0);
        let base_offset = [3.0f32, 0.0, -5.0];
        let t0 = rotate_vec(q0, base_offset);
        let t1 = rotate_vec(q1, base_offset);
        let (axis, detected_rate) =
            detect_rigid_rotation(q0, q1, t0, t1, 4.0).ok_or("expected rigid rotation")?;
        assert!((axis[1] - 1.0).abs() < 1e-4);
        assert!((detected_rate - rate).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn rejects_non_rigid_translation_drift() {
        let q0 = quat_from_axis_angle([0.0, 1.0, 0.0], 0.0);
        let q1 = quat_from_axis_angle([0.0, 1.0, 0.0], 0.2);
        assert!(detect_rigid_rotation(q0, q1, [1.0, 0.0, 0.0], [1.0, 0.5, 0.0], 4.0).is_none());
    }

    #[test]
    fn trajectory_check_rejects_slow_axial_drift() {
        let rate = 0.05f32;
        let start_q = quat_from_axis_angle([0.0, 1.0, 0.0], 0.0);
        let spin = ActiveSpin {
            axis: [0.0, 1.0, 0.0],
            rad_per_tick: rate,
            start_q,
            start_trans: [1.0, 0.0, 0.0],
            start_tick: 0,
        };
        let q100 = quat_from_axis_angle([0.0, 1.0, 0.0], rate * 100.0);
        let exact_t100 = rotate_vec(q100, [1.0, 0.0, 0.0]);
        assert!(trajectory_matches(spin, 100, q100, exact_t100));
        let drifted_t100 = [exact_t100[0], exact_t100[1] + 0.01, exact_t100[2]];
        assert!(!trajectory_matches(spin, 100, q100, drifted_t100));
    }
}
