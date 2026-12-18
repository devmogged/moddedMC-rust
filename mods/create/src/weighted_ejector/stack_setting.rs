//! Pinned EjectorSlot and the existing shared Create ValueSettings surface.
use moddedmc_api::{
    RegistrationError,
    content::{EntitySnapshot, World},
    services::{self, create_value_settings as api},
};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::{Compound, ID, Lid, Saved, encode, load};
use crate::kinetics::{FACES, Kind, face_axis};

pub(crate) fn register() -> Result<(), RegistrationError> {
    crate::value_settings::add_provider(ID, "StackSize", "Stack size", false, read, write)
}

fn hit(facing: u8, side: u8, point: [f32; 3], charged: bool) -> bool {
    if !(2..=5).contains(&facing) || side >= 6 || !point.iter().all(|x| x.is_finite()) {
        return false;
    }
    let center = if side == 1 {
        if !charged {
            return false;
        }
        let [x, _, z] = FACES[usize::from(facing)].map(|v| v as f32);
        [0.5 - x * 5.0 / 16.0, 0.65625, 0.5 - z * 5.0 / 16.0]
    } else if side >= 2 && face_axis(side) == face_axis(facing) {
        let [x, _, z] = FACES[usize::from(side)].map(|v| v as f32);
        [0.5 + x * 7.5 / 16.0, 6.0 / 16.0, 0.5 + z * 7.5 / 16.0]
    } else {
        return false;
    };
    point
        .into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < 0.25_f32.powi(2)
}

fn capture(world: World<'_>, ctx: &api::Context) -> Option<(EntitySnapshot, Compound, Saved)> {
    let before = world.entity_snapshot(ctx.position)?;
    if before.state != ctx.state
        || before.incarnation != ctx.incarnation
        || !matches!(ctx.purpose, api::EDIT | api::COPY)
    {
        return None;
    }
    let Kind::WeightedEjector(facing) = crate::states()?.kind(before.state)? else {
        return None;
    };
    let (fields, data) = load(&before, facing)?;
    if ctx.purpose == api::EDIT && !hit(facing, ctx.face, ctx.hit, data.state == Lid::Charged) {
        return None;
    }
    Some((before, fields, data))
}

fn reading(data: &Saved) -> api::Reading {
    api::Reading {
        row: 0,
        value: i32::from(data.stack_size),
        min: 0,
        max: 64,
        step: 1,
        rows: 1,
    }
}

unsafe extern "C" fn read(ctx: *const api::Context, out: *mut api::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the service passes in live borrowed pointers for this call.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the world is borrowed only for the synchronous read.
        let Some(next) = (unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                capture(world, ctx).map(|(_, _, data)| reading(&data))
            })
        })
        .flatten() else {
            return false;
        };
        *out = next;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn write(
    ctx: *const api::Context,
    expected: *const api::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the service passes in live borrowed pointers for this call.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if row != 0 || !(0..=64).contains(&value) {
            return false;
        }
        // SAFETY: the world is borrowed only for the guarded synchronous update.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                let Some((before, fields, mut data)) = capture(world, ctx) else {
                    return false;
                };
                if *expected != reading(&data) {
                    return false;
                }
                if value == i32::from(data.stack_size) {
                    return true;
                }
                data.stack_size = value as u8;
                encode(fields, &data)
                    .is_some_and(|bytes| world.compare_entity(ctx.position, &before, &bytes))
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
    fn release_value_box_uses_charged_top_and_two_aligned_sides() {
        assert!(hit(5, 1, [0.1875, 0.65625, 0.5], true));
        assert!(!hit(5, 1, [0.1875, 0.65625, 0.5], false));
        assert!(hit(5, 5, [0.96875, 0.375, 0.5], false));
        assert!(!hit(5, 2, [0.5, 0.375, 0.03125], true));
        assert!(!hit(5, 1, [0.5, 0.65625, 0.5], true));
        assert_eq!(reading(&Saved::placed(5).unwrap()).value, 0);
    }
}
