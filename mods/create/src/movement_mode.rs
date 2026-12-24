//! Create 6.0.10's released RotationMode / MovementMode value boxes and
//! native settle policy. Only ordinary mechanical bearing, piston and rope
//! pulley are owners here; windmill/clockwork/elevator retain their own controls.

use std::panic::{AssertUnwindSafe, catch_unwind};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError,
    content::World,
    services::{self, create_value_settings as api},
};

use crate::{
    filtering::Compound,
    kinetics::{Be, FACES, Kind, face_axis},
    value_settings,
};

const ROTATION_LABELS: &[&str] = &[
    "Always Place when Stopped",
    "Only Place near Initial Angle",
    "Only Place when Anchor Destroyed",
];
const LINEAR_LABELS: &[&str] = &[
    "Always Place when Stopped",
    "Place only in Starting Position",
    "Place only when Anchor Destroyed",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Always,
    Returned,
    Never,
}

impl Mode {
    pub(crate) const fn read(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Always),
            1 => Some(Self::Returned),
            2 => Some(Self::Never),
            _ => None,
        }
    }

    pub(crate) const fn value(self) -> i32 {
        match self {
            Self::Always => 0,
            Self::Returned => 1,
            Self::Never => 2,
        }
    }

    /// MechanicalBearingBlockEntity.isNearInitialAngle: strict 22.5 degree
    /// window at either end of the signed full-turn range.
    pub(crate) fn rotation(self, angle: f32) -> bool {
        match self {
            Self::Always => true,
            Self::Returned => angle.abs() < 22.5 || angle.abs() > 337.5,
            Self::Never => false,
        }
    }

    /// LinearActuatorBlockEntity.tryDisassemble uses the rounded grid offset,
    /// not the initial world zero or the nearest mechanically valid endpoint.
    pub(crate) fn linear(self, offset: f32, initial: i32) -> bool {
        match self {
            Self::Always => true,
            Self::Returned => (offset + 0.5).floor() as i32 == initial,
            Self::Never => false,
        }
    }
}

pub(crate) fn supports(kind: Kind) -> bool {
    matches!(kind, Kind::Bearing(_) | Kind::Piston(_) | Kind::Pulley(_))
}

pub(crate) fn register() -> Result<(), RegistrationError> {
    for (id, key, labels) in [
        ("create:mechanical_bearing", "RotationMode", ROTATION_LABELS),
        ("create:mechanical_piston", "MovementMode", LINEAR_LABELS),
        (
            "create:sticky_mechanical_piston",
            "MovementMode",
            LINEAR_LABELS,
        ),
        ("create:rope_pulley", "MovementMode", LINEAR_LABELS),
    ] {
        // Released ScrollOptionBehaviour does not require a wrench.
        value_settings::add_provider(id, key, "Movement Mode", false, read, write)?;
        value_settings::option_labels(id, labels)?;
    }
    Ok(())
}

/// Exact CenteredSideValueBoxTransform's 8,8,15.5 / 16 face center;
/// DirectionalExtenderScrollOptionSlot shifts another 2/16 away from
/// its extension vector. The released scale .5 uses strict radius .25.
fn target(kind: Kind, face: u8, hit: [f32; 3]) -> bool {
    if face >= 6 {
        return false;
    }
    let axis = face_axis(face);
    let extension = match kind {
        Kind::Bearing(facing) if face_axis(facing) != axis => Some(facing),
        Kind::Piston(piston)
            if face_axis(piston.extension_face()) != axis && piston.shaft_axis() != axis =>
        {
            Some(piston.extension_face())
        }
        Kind::Pulley(_) if face == 1 => None,
        _ => return false,
    };
    let center = std::array::from_fn::<_, 3, _>(|i| {
        0.5 + FACES[usize::from(face)][i] as f32 * 0.46875
            - extension.map_or(0.0, |side| FACES[usize::from(side)][i] as f32 * 0.125)
    });
    hit.into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < 0.0625
}

fn mode(be: &Be) -> Option<Mode> {
    match be.kind {
        Kind::Bearing(_) => Some(be.bearing.as_ref()?.movement_mode),
        Kind::Piston(_) => Some(be.piston.as_ref()?.movement_mode),
        Kind::Pulley(_) => Some(be.pulley.as_ref()?.movement_mode),
        _ => None,
    }
}

pub(crate) fn saved_value(be: &Be) -> Option<i32> {
    mode(be).map(Mode::value)
}

/// Cold native saved speed is the preimage for a paused linear actuator.
/// No cold tick guesses a fresh change merely because the cache was recreated.
pub(crate) fn restore(be: &mut Be, value: Option<i32>) {
    let mode = Mode::read(value.unwrap_or_default()).unwrap_or_default();
    let rpm = be.get_speed();
    match be.kind {
        Kind::Bearing(_) => be.bearing.get_or_insert_with(Box::default).movement_mode = mode,
        Kind::Piston(_) => be
            .piston
            .get_or_insert_with(Box::default)
            .restore_mode(mode, rpm),
        Kind::Pulley(_) => be
            .pulley
            .get_or_insert_with(Box::default)
            .restore_mode(mode, rpm),
        _ => (),
    }
}

/// A moved fresh physical controller owns only the saved scalar configuration;
/// never attach a stale serialized moving body/network to a newly placed cell.
pub(crate) fn restore_placed(world: World<'_>, pos: Pos, be: &mut Be) {
    if !supports(be.kind) {
        return;
    }
    let value = world
        .entity(pos)
        .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
        .and_then(|fields| match fields.get("ScrollValue") {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        });
    restore(be, value);
}

fn reading(be: &Be, ctx: &api::Context) -> Option<api::Reading> {
    if !matches!(ctx.purpose, api::EDIT | api::COPY)
        || (ctx.purpose == api::EDIT && !target(be.kind, ctx.face, ctx.hit))
    {
        return None;
    }
    Some(api::Reading {
        row: 0,
        value: mode(be)?.value(),
        min: 0,
        max: 2,
        step: 1,
        rows: 1,
    })
}

unsafe extern "C" fn read(ctx: *const api::Context, out: *mut api::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this registered callback receives live, synchronously borrowed pointers.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the provider's world handle is borrowed for this call only.
        let result = unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                crate::with_world(world, |kinetics| {
                    let snapshot = world.entity_snapshot(ctx.position)?;
                    if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
                        return None;
                    }
                    let be = kinetics.get(ctx.position)?;
                    if crate::states()?.kind(snapshot.state) != Some(be.kind) {
                        return None;
                    }
                    reading(be, ctx)
                })
            })
        }
        .flatten();
        let Some(result) = result else {
            return false;
        };
        *out = result;
        true
    }))
    .unwrap_or(false)
}

fn write_mode(world: World<'_>, ctx: &api::Context, expected: api::Reading, value: Mode) -> bool {
    crate::with_world(world, |kinetics| {
        let Some(be) = kinetics.get_mut(ctx.position) else {
            return false;
        };
        let Some(snapshot) = world.entity_snapshot(ctx.position) else {
            return false;
        };
        if snapshot.state != ctx.state
            || snapshot.incarnation != ctx.incarnation
            || crate::states().and_then(|states| states.kind(snapshot.state)) != Some(be.kind)
            || reading(be, ctx) != Some(expected)
        {
            return false;
        }
        let Some(current) = mode(be) else {
            return false;
        };
        let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
            return false;
        };
        let saved_mode = match fields.get("ScrollValue") {
            None => Some(Mode::Always),
            Some(Value::Int(value)) => Mode::read(*value),
            _ => None,
        };
        if saved_mode != Some(current) {
            return false;
        }
        if current == value {
            return true;
        }
        fields.insert("ScrollValue".into(), Value::Int(value.value()));
        // The released linear callback clears Waiting only on an actual mode
        // change. Preserve every live moving cell/stack and pose in the saved body.
        let body_key = match be.kind {
            Kind::Piston(_) => Some("Piston"),
            Kind::Pulley(_) => Some("Pulley"),
            _ => None,
        };
        if let Some(body) = body_key.and_then(|name| fields.get_mut(name)) {
            let Value::Compound(body) = body else {
                return false;
            };
            body.insert("Waiting".into(), Value::Byte(0));
        }
        if !fastnbt::to_bytes(&fields)
            .is_ok_and(|bytes| world.compare_entity(ctx.position, &snapshot, &bytes))
        {
            return false;
        }
        match be.kind {
            Kind::Bearing(_) => {
                if let Some(bearing) = &mut be.bearing {
                    bearing.movement_mode = value;
                }
            }
            Kind::Piston(_) => {
                if let Some(piston) = &mut be.piston {
                    piston.set_mode(value);
                }
            }
            Kind::Pulley(_) => {
                if let Some(pulley) = &mut be.pulley {
                    pulley.set_mode(value);
                }
            }
            _ => return false,
        }
        be.dirty = true;
        true
    })
}

unsafe extern "C" fn write(
    ctx: *const api::Context,
    expected: *const api::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: these pointers are live for the provider call only.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        let Some(value) = Mode::read(value).filter(|_| row == 0) else {
            return false;
        };
        // SAFETY: this synchronous callback uses the actual borrowed world.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                write_mode(world, ctx, *expected, value)
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_returned_thresholds_and_distinct_linear_initial_grid() {
        assert!(Mode::Returned.rotation(22.49));
        assert!(!Mode::Returned.rotation(22.5));
        assert!(!Mode::Returned.rotation(-337.5));
        assert!(Mode::Returned.rotation(-337.51));
        assert!(!Mode::Never.rotation(0.0));
        assert!(Mode::Returned.linear(2.49, 2));
        assert!(!Mode::Returned.linear(2.5, 2));
        assert!(!Mode::Returned.linear(0.0, 2));
        assert!(!Mode::Never.linear(2.0, 2));
    }
}
