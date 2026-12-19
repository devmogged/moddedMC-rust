//! Create 6.0.10 Cart Movement Mode, stored on the paid assembler and copied to
//! the ride when a real cart takes the structure. The slot sits on the casing's
//! two side faces, not at either rail opening.
use std::panic::{AssertUnwindSafe, catch_unwind};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError,
    content::World,
    services::{self, create_value_settings as settings},
};
use serde::{Deserialize, Serialize};

use crate::{cart_assembler_rail, filtering::Compound};

pub(super) const OPTIONS: &[&str] = &[
    "Always face toward motion",
    "Pause actors while rotating",
    "Lock rotation",
];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub(super) enum Mode {
    #[default]
    Rotate,
    PauseActors,
    Locked,
}

impl Mode {
    fn index(self) -> i32 {
        match self {
            Self::Rotate => 0,
            Self::PauseActors => 1,
            Self::Locked => 2,
        }
    }
    fn from_index(index: i32) -> Option<Self> {
        [Self::Rotate, Self::PauseActors, Self::Locked]
            .get(usize::try_from(index).ok()?)
            .copied()
    }
    pub(super) fn from_tag(tag: &Compound) -> Option<Self> {
        match tag.get("ScrollValue") {
            Some(Value::Int(index)) => Self::from_index(*index),
            None => Some(Self::Rotate),
            _ => None,
        }
    }
}

pub(super) fn register() -> Result<(), RegistrationError> {
    crate::value_settings::add_provider(
        cart_assembler_rail::ID,
        "CartMovementMode",
        "Cart Movement Mode",
        false,
        read,
        write,
    )?;
    crate::value_settings::option_labels(cart_assembler_rail::ID, OPTIONS)
}

fn slot_hit(axis: u8, face: u8, hit: [f32; 3]) -> bool {
    let (lateral, normal, boundary) = match (axis, face) {
        (0, 2) => (0, 2, -1.5 / 16.0),
        (0, 3) => (0, 2, 17.5 / 16.0),
        (1, 4) => (2, 0, -1.5 / 16.0),
        (1, 5) => (2, 0, 17.5 / 16.0),
        _ => return false,
    };
    (hit[lateral] - 0.5).powi(2) + (hit[1] - 7.0 / 16.0).powi(2) + (hit[normal] - boundary).powi(2)
        < 0.25_f32.powi(2)
}

fn reading(world: World<'_>, ctx: &settings::Context) -> Option<settings::Reading> {
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
        return None;
    }
    let rail = cart_assembler_rail::passage_rail(ctx.state)?;
    match ctx.purpose {
        settings::EDIT if slot_hit(rail.axis(), ctx.face, ctx.hit) => {}
        settings::COPY => {}
        _ => return None,
    }
    let value = Mode::from_tag(&fastnbt::from_bytes(&snapshot.nbt).ok()?)?.index();
    Some(settings::Reading {
        row: 0,
        value,
        min: 0,
        max: 2,
        step: 1,
        rows: 1,
    })
}

unsafe extern "C" fn read(ctx: *const settings::Context, out: *mut settings::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: pointers and their world are borrowed for this synchronous settings callback.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the service supplied this world for the callback.
        let Some(value) =
            (unsafe { services::with_borrowed_world(ctx.world, |world| reading(world, ctx)) })
                .flatten()
        else {
            return false;
        };
        *out = value;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn write(
    ctx: *const settings::Context,
    expected: *const settings::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: both inputs live through this service call.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if row != 0 || Mode::from_index(value).is_none() {
            return false;
        }
        // SAFETY: the service supplied this borrowed world for the callback.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                let Some(snapshot) = world.entity_snapshot(ctx.position) else {
                    return false;
                };
                if snapshot.state != ctx.state
                    || snapshot.incarnation != ctx.incarnation
                    || reading(world, ctx) != Some(*expected)
                {
                    return false;
                }
                let Ok(mut tag) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
                    return false;
                };
                tag.insert("ScrollValue".into(), Value::Int(value));
                fastnbt::to_bytes(&tag)
                    .is_ok_and(|bytes| world.compare_entity(ctx.position, &snapshot, &bytes))
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

/// Rotation as stored on the oriented cart entity in Create 6.0.10. The body
/// is authored in the assembler heading; it never instantly snaps to a curve.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct Orientation {
    yaw: f32,
    target: f32,
}

impl Orientation {
    pub(super) fn valid(self) -> bool {
        self.yaw.is_finite() && self.target.is_finite()
    }
    pub(super) fn new(heading: u8) -> Self {
        let yaw = ((2.0 - f32::from(heading)) * 90.0).rem_euclid(360.0);
        Self { yaw, target: yaw }
    }
    pub(super) fn unfinished_turn(self) -> bool {
        wrap(self.target - self.yaw).abs() >= 1.0
    }
    pub(super) fn display_angle(self, heading: u8) -> f32 {
        Self::new(heading).yaw - self.yaw
    }
    pub(super) fn update(
        &mut self,
        mode: Mode,
        motion: [f64; 3],
        delta: [f64; 3],
        tangent: Option<[f64; 2]>,
        width: f64,
    ) -> bool {
        if mode == Mode::Locked {
            return false;
        }
        let speed = motion[0].hypot(motion[1]).hypot(motion[2]);
        if !speed.is_finite() || speed < 1.0e-4 {
            // Zero rail speed means zero angular step, not that a partial turn is finished.
            return self.unfinished_turn();
        }
        let mut direction = motion.map(|value| value / speed);
        if let Some([x, z]) = tangent {
            let projection = direction[0] * x + direction[2] * z;
            direction = [x * projection, 0.0, z * projection];
        }
        let length = direction[0].hypot(direction[1]).hypot(direction[2]);
        if length > 0.0 {
            self.target = yaw_from_vector(direction).rem_euclid(360.0);
        }
        let cap = (length * 12.0 / (width / 6.0).max(1.0)) as f32;
        let mut difference = wrap(self.target - self.yaw);
        if (difference.abs() - 180.).abs() < 1.0e-5 {
            let actual = wrap(yaw_from_vector(delta) - self.yaw);
            if actual != 0.0 && actual.is_sign_positive() != difference.is_sign_positive() {
                difference += 360.0_f32.copysign(actual);
            }
        }
        self.yaw = (self.yaw + difference.clamp(-cap, cap)).rem_euclid(360.0);
        if wrap(self.target - self.yaw).abs() < 1.0 {
            self.yaw = self.target;
            return false;
        }
        true
    }
}

fn wrap(angle: f32) -> f32 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}
fn yaw_from_vector([x, _, z]: [f64; 3]) -> f32 {
    (270.0 + z.atan2(x).to_degrees()) as f32
}

pub(super) fn rail_tangent(selector: &str) -> Option<[f64; 2]> {
    let (name, properties) = selector.strip_suffix(']')?.split_once('[')?;
    if !matches!(
        name,
        "minecraft:rail"
            | "minecraft:powered_rail"
            | "minecraft:detector_rail"
            | "minecraft:activator_rail"
            | "create:cart_assembler"
            | "create:controller_rail"
    ) {
        return None;
    }
    let shape = properties
        .split(',')
        .find_map(|part| part.strip_prefix("shape="))?;
    use std::f64::consts::FRAC_1_SQRT_2 as D;
    match shape {
        "east_west" | "ascending_east" | "ascending_west" => Some([1.0, 0.0]),
        "north_south" | "ascending_north" | "ascending_south" => Some([0.0, 1.0]),
        "north_east" | "south_west" => Some([D, D]),
        "north_west" | "south_east" => Some([D, -D]),
        _ => None,
    }
}

/// The released entity expands its bounds around Y after collecting the body.
/// Its X width is 2 * ceil(radius) + 3; horizontal reach, not cargo height,
/// slows the turn of a wide train.
pub(super) fn turning_width(blocks: &crate::contraption::Blocks) -> f64 {
    let radius = blocks
        .block_list
        .iter()
        .map(|b| {
            let [x, _, z] = b.local_pos();
            f64::from(x).hypot(f64::from(z))
        })
        .fold(0.0, f64::max);
    2.0 * radius.ceil() + 3.0
}

#[cfg(test)]
mod rotation_tests {
    use super::*;
    #[test]
    fn actual_motion_turns_the_rendered_body_but_lock_never_swings() {
        let mut rotating = Orientation::new(3);
        let mut locked = rotating;
        assert!(rotating.update(
            Mode::Rotate,
            [0., 0., 0.3],
            [0., 0., 0.3],
            Some([0., 1.]),
            3.
        ));
        assert_eq!(rotating.display_angle(3), -12.0);
        assert!(!locked.update(
            Mode::Locked,
            [0., 0., 0.3],
            [0., 0., 0.3],
            Some([0., 1.]),
            3.
        ));
        assert_eq!(locked.display_angle(3), 0.0);
        for _ in 0..7 {
            rotating.update(
                Mode::PauseActors,
                [0., 0., 0.3],
                [0., 0., 0.3],
                Some([0., 1.]),
                3.,
            );
        }
        assert_eq!(wrap(rotating.display_angle(3)), -90.);
    }

    #[test]
    fn a_stopped_half_turn_keeps_actors_paused_without_drifting() {
        let mut turn = Orientation::new(3);
        assert!(turn.update(
            Mode::PauseActors,
            [0., 0., 0.3],
            [0., 0., 0.3],
            Some([0., 1.]),
            3.
        ));
        let before = turn;
        assert!(turn.update(Mode::PauseActors, [0.; 3], [0.; 3], None, 3.));
        assert_eq!(turn, before);
        assert!(!Orientation::new(3).unfinished_turn());
    }

    #[test]
    fn real_displacement_breaks_a_straight_reversal_tie() {
        let mut right = Orientation::new(3);
        let mut left = right;
        let reverse = [-0.3, 0.0, 0.0];
        assert!(right.update(Mode::Rotate, reverse, [0.0, 0.0, 0.2], Some([1., 0.]), 3.));
        assert!(left.update(Mode::Rotate, reverse, [0.0, 0.0, -0.2], Some([1., 0.]), 3.));
        assert_eq!(right.display_angle(3), -12.0);
        assert_eq!(left.display_angle(3), 12.0);
    }

    #[test]
    fn wider_cargo_turns_more_slowly_and_the_curve_projects_real_motion() {
        let mut ride = Orientation::new(3);
        let dir = rail_tangent("minecraft:rail[shape=north_east,waterlogged=false]").unwrap();
        assert!(ride.update(Mode::Rotate, [0.3, 0., 0.], [0.3, 0., 0.], Some(dir), 12.));
        // 12 * cos(45 degrees) / (12/6).
        assert!((wrap(ride.display_angle(3)) + 4.24264).abs() < 0.001);
        assert!(rail_tangent("minecraft:furnace[facing=east]").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_paid_shell_defaults_to_rotate_but_an_unknown_selector_is_not_silently_changed() {
        let mut tag = Compound::new();
        assert_eq!(Mode::from_tag(&tag), Some(Mode::Rotate));
        for (n, mode) in [Mode::Rotate, Mode::PauseActors, Mode::Locked]
            .into_iter()
            .enumerate()
        {
            tag.insert("ScrollValue".into(), Value::Int(n as i32));
            assert_eq!(Mode::from_tag(&tag), Some(mode));
        }
        tag.insert("ScrollValue".into(), Value::Int(3));
        assert_eq!(Mode::from_tag(&tag), None);
    }
    #[test]
    fn release_slot_lies_on_each_side_not_the_track_openings_or_top() {
        assert!(slot_hit(0, 2, [0.5, 7. / 16., -0.125]));
        assert!(slot_hit(1, 5, [1.125, 7. / 16., 0.5]));
        assert!(!slot_hit(0, 5, [1., 7. / 16., 0.5]));
        assert!(!slot_hit(0, 1, [0.5, 1., 0.5]));
        assert!(!slot_hit(0, 2, [0.91, 7. / 16., -0.125]));
    }
}
