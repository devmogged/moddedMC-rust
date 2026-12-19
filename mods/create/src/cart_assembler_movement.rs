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
