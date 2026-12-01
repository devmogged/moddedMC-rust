//! ServoMotorBlockEntity server-side control from Additions 1.7.2.
//! Contraption assembly and world-side signal sampling are caller responsibilities.

use crate::{electricity::motor_consumption, energy_storage::EnergyStore};

/// Face numbering follows the host: down, up, north, south, west, east.
/// Java Direction.getClockWise(Axis) uses the positive axis, regardless
/// of the sign of the servo's facing.
pub fn top_face(facing: u8, roll: u8) -> u8 {
    let mut top = if facing < 2 { 5 } else { 1 };
    for _ in 0..roll % 4 {
        top = clockwise(top, facing);
    }
    top
}

/// Vanilla clockwise rotation around the axis of the clicked face.
pub(crate) fn clockwise(direction: u8, axis_face: u8) -> u8 {
    const ROTATIONS: [[u8; 6]; 3] = [
        [0, 1, 5, 4, 2, 3], // Y
        [4, 5, 2, 3, 1, 0], // Z
        [3, 2, 0, 1, 4, 5], // X
    ];
    ROTATIONS[usize::from(axis_face / 2)][usize::from(direction)]
}

/// Rotate the facing and top together, as ServoMotorBlock does.
pub fn wrench_orientation(facing: u8, roll: u8, clicked: u8) -> (u8, u8) {
    let next = clockwise(facing, clicked);
    let top = clockwise(top_face(facing, roll), clicked);
    let roll = (0..4).find(|&r| top_face(next, r) == top).unwrap_or(0);
    (next, roll)
}

/// Servo angles are relative to the front; native bearings use positive axes.
/// This transformation is its own inverse.
pub fn native_angle(facing: u8, angle: f32) -> f32 {
    if facing.is_multiple_of(2) {
        -angle
    } else {
        angle
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Servo {
    pub active: bool,
    pub running: bool,
    pub rpm: i32,
    pub angle: f32,
    pub target: f32,
    pub min_angle: u8,
    pub max_angle: u8,
    pub last_signal: Option<i32>,
    pub rotation_mode: RotationMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RotationMode {
    #[default]
    Place,
    PlaceReturned,
    NeverPlace,
}

impl Default for Servo {
    fn default() -> Self {
        Self {
            active: false,
            running: false,
            rpm: 32,
            angle: 0.0,
            target: 0.0,
            min_angle: 90,
            max_angle: 90,
            last_signal: None,
            rotation_mode: RotationMode::Place,
        }
    }
}

impl Servo {
    /// Merge the release's fields into the existing block entity compound.
    pub fn save(&self, nbt: &mut std::collections::HashMap<String, fastnbt::Value>) {
        use fastnbt::Value;
        nbt.insert("servo_active".into(), Value::Byte(i8::from(self.active)));
        nbt.insert("Running".into(), Value::Byte(i8::from(self.running)));
        nbt.insert("Angle".into(), Value::Float(self.angle));
        nbt.insert("TargetAngle".into(), Value::Float(self.target));
        nbt.insert("ScrollValue".into(), Value::Int(self.rpm));
        nbt.insert("MinAngle".into(), Value::Int(i32::from(self.min_angle)));
        nbt.insert("MaxAngle".into(), Value::Int(i32::from(self.max_angle)));
        nbt.insert(
            "RotationMode".into(),
            Value::Int(match self.rotation_mode {
                RotationMode::Place => 0,
                RotationMode::PlaceReturned => 1,
                RotationMode::NeverPlace => 2,
            }),
        );
    }

    pub fn load(nbt: &std::collections::HashMap<String, fastnbt::Value>) -> Self {
        use fastnbt::Value;
        let integer = |key, default| match nbt.get(key) {
            Some(Value::Int(n)) => *n,
            _ => default,
        };
        let boolean = |key| matches!(nbt.get(key), Some(Value::Byte(n)) if *n != 0);
        let float = |key| match nbt.get(key) {
            Some(Value::Float(n)) if n.is_finite() => *n,
            _ => 0.0,
        };
        Self {
            active: boolean("servo_active"),
            running: boolean("Running"),
            rpm: integer("ScrollValue", 32).clamp(
                -crate::config::get().motor_rpm_range,
                crate::config::get().motor_rpm_range,
            ),
            angle: float("Angle"),
            target: float("TargetAngle"),
            min_angle: integer("MinAngle", 90).clamp(0, 180) as u8,
            max_angle: integer("MaxAngle", 90).clamp(0, 180) as u8,
            last_signal: None,
            rotation_mode: match integer("RotationMode", 0) {
                1 => RotationMode::PlaceReturned,
                2 => RotationMode::NeverPlace,
                _ => RotationMode::Place,
            },
        }
    }

    /// Run before the inherited bearing tick. Starting does not debit FE.
    pub fn energy_tick(&mut self, energy: &mut EnergyStore, fe_at_max: i32, minimum: i32) -> bool {
        let old = self.active;
        let rate = motor_consumption(self.rpm as f32, fe_at_max, minimum);
        if !self.running || !self.active {
            self.active = energy.energy >= rate;
        } else {
            let moving = (self.target - self.angle).abs() > 0.001 && self.rpm != 0;
            let consumption = if moving { rate } else { rate / 10 };
            self.active = energy.consume_internal(consumption) >= consumption;
        }
        old != self.active
    }

    /// Returns true for a new nonzero signal requesting assembly.
    pub fn signal_tick(&mut self, max_signal: u8, min_signal: u8) -> bool {
        if !self.active {
            return false;
        }
        let net = i32::from(max_signal.min(15)) - i32::from(min_signal.min(15));
        if self.last_signal == Some(net) {
            return false;
        }
        self.last_signal = Some(net);
        let limit = if net >= 0 {
            self.max_angle
        } else {
            self.min_angle
        };
        self.target = net as f32 / 15.0 * f32::from(limit);
        net != 0 && !self.running
    }

    pub fn step(&mut self) {
        if !self.active || !self.running {
            return;
        }
        let diff = self.target - self.angle;
        let speed = (self.rpm as f32).abs() * 360.0 / 1200.0;
        if diff.abs() > 0.001 && speed > 0.0 {
            self.angle += diff.signum() * diff.abs().min(speed);
        }
    }

    /// Called only after successful world assembly.
    pub fn assembled(&mut self) {
        self.running = true;
        self.angle = 0.0;
        self.last_signal = None;
    }

    /// Returns the angle to apply before attempting world disassembly.
    /// Java rounds ties toward positive infinity, including negative angles.
    pub fn placement_angle(&self) -> Option<f32> {
        if !self.active || !self.running {
            return None;
        }
        match self.rotation_mode {
            RotationMode::Place
                if (self.angle - f32::from(self.max_angle)).abs() < 0.1
                    || (self.angle + f32::from(self.min_angle)).abs() < 0.1 =>
            {
                Some((self.angle / 90.0 + 0.5).floor() * 90.0)
            }
            RotationMode::PlaceReturned if self.angle.abs() < 0.1 => Some(self.angle),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_front_angles_round_trip() {
        for facing in 0..6 {
            let native = native_angle(facing, 45.0);
            assert_eq!(native, if facing % 2 == 0 { -45.0 } else { 45.0 });
            assert_eq!(native_angle(facing, native), 45.0);
        }
    }
    #[test]
    fn release_clockwise_axes_and_rigid_orientation() {
        assert_eq!(
            (0..4).map(|r| top_face(2, r)).collect::<Vec<_>>(),
            [1, 5, 0, 4]
        );
        assert_eq!(
            (0..4).map(|r| top_face(4, r)).collect::<Vec<_>>(),
            [1, 2, 0, 3]
        );
        assert_eq!(
            (0..4).map(|r| top_face(1, r)).collect::<Vec<_>>(),
            [5, 3, 4, 2]
        );
        for facing in 0..6 {
            for roll in 0..4 {
                for clicked in 0..6 {
                    let mut orientation = (facing, roll);
                    for _ in 0..4 {
                        orientation = wrench_orientation(orientation.0, orientation.1, clicked);
                    }
                    assert_eq!(orientation, (facing, roll));
                }
            }
        }
    }

    #[test]
    fn all_rolls_select_four_perpendicular_faces() {
        for facing in 0..6 {
            let tops: std::collections::HashSet<_> =
                (0..4).map(|roll| top_face(facing, roll)).collect();
            assert_eq!(tops.len(), 4);
            assert!(!tops.contains(&facing));
            assert!(!tops.contains(&(facing ^ 1)));
            for roll in 0..4 {
                assert_eq!(top_face(facing, roll + 2), top_face(facing, roll) ^ 1);
            }
        }
    }

    #[test]
    fn saved_control_fields_survive_restart_without_overwriting_other_tags() {
        let servo = Servo {
            active: true,
            running: true,
            rpm: -64,
            angle: -45.0,
            target: -120.0,
            min_angle: 120,
            max_angle: 60,
            rotation_mode: RotationMode::NeverPlace,
            ..Servo::default()
        };
        let mut nbt =
            std::collections::HashMap::from([("energy".to_owned(), fastnbt::Value::Int(500))]);
        servo.save(&mut nbt);
        let bytes = fastnbt::to_bytes(&nbt).unwrap();
        let restored = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(Servo::load(&restored), servo);
        assert_eq!(nbt["energy"], fastnbt::Value::Int(500));
        assert_eq!(Servo::load(&Default::default()), Servo::default());
    }

    #[test]
    fn idle_and_running_energy_match_release() {
        let mut servo = Servo::default();
        let mut store = EnergyStore::new(5000, 5000, 0);
        store.energy = 60;
        assert!(servo.energy_tick(&mut store, 480, 8));
        assert_eq!(store.energy, 60);
        servo.assembled();
        servo.energy_tick(&mut store, 480, 8);
        assert_eq!(store.energy, 54);
        servo.signal_tick(15, 0);
        assert!(servo.energy_tick(&mut store, 480, 8));
        assert_eq!(store.energy, 0);
        assert!(!servo.active);
    }

    #[test]
    fn differential_signal_and_signed_rpm_step() {
        let mut servo = Servo {
            active: true,
            rpm: -32,
            ..Servo::default()
        };
        assert!(servo.signal_tick(0, 15));
        assert_eq!(servo.target, -90.0);
        servo.assembled();
        assert!(!servo.signal_tick(0, 15));
        servo.step();
        assert_eq!(servo.angle, -9.6);
        for _ in 0..20 {
            servo.step();
        }
        assert_eq!(servo.angle, -90.0);
        servo.signal_tick(7, 7);
        assert_eq!(servo.target, 0.0);
    }

    #[test]
    fn placement_modes_match_source_thresholds() {
        let mut servo = Servo {
            active: true,
            running: true,
            angle: -45.0,
            min_angle: 45,
            ..Servo::default()
        };
        assert_eq!(servo.placement_angle(), Some(0.0));
        servo.angle = 89.95;
        assert_eq!(servo.placement_angle(), Some(90.0));
        servo.rotation_mode = RotationMode::PlaceReturned;
        assert_eq!(servo.placement_angle(), None);
        servo.angle = 0.05;
        assert_eq!(servo.placement_angle(), Some(0.05));
        servo.rotation_mode = RotationMode::NeverPlace;
        assert_eq!(servo.placement_angle(), None);
    }
}
