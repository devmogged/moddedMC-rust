//! Released New Age scroll behaviours through Create's shared value service.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, Content, EntitySnapshot, World},
    interaction::UseBlock,
    services::{self, create_value_settings as api},
};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

type Tag = HashMap<String, Value>;
static SETTINGS: OnceLock<api::ValueSettingsV2> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
const IDS: [&str; 6] = [
    "basic_motor",
    "advanced_motor",
    "reinforced_motor",
    "basic_motor_extension",
    "advanced_motor_extension",
    "street_light",
];
const NORMALS: [[f32; 3]; 6] = [
    [0., -1., 0.],
    [0., 1., 0.],
    [0., 0., -1.],
    [0., 0., 1.],
    [-1., 0., 0.],
    [1., 0., 0.],
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SETTINGS.set(api::require_v2()?);
    let _ = CONTENT.set(content::require()?);
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let settings = SETTINGS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (tier, id) in IDS.iter().enumerate() {
        let (key, label) = match tier {
            0..=2 => ("Speed", "Rotation speed (RPM)"),
            3..=4 => ("Stress Multiplier", "Stress multiplier (%)"),
            _ => ("Settings", "Light level"),
        };
        settings.register(
            reg,
            &format!("create_new_age:{id}"),
            key,
            label,
            if matches!(tier, 3..=4) {
                0
            } else {
                api::REQUIRE_WRENCH
            },
            read,
            write,
        )?;
    }
    Ok(())
}

pub(crate) fn open_empty(context: &UseBlock<'_>) -> bool {
    SETTINGS
        .get()
        .is_some_and(|settings| settings.open_empty(context))
}

fn hit(tier: usize, facing: usize, face: usize, point: [f32; 3]) -> bool {
    if face >= 6 || facing >= 6 {
        return false;
    }
    let center: [f32; 3] = if tier == 5 {
        if face < 2 {
            return false;
        }
        [
            0.5 + NORMALS[face][0] * 4.5 / 16.,
            9. / 16.,
            0.5 + NORMALS[face][2] * 4.5 / 16.,
        ]
    } else {
        if face / 2 == facing / 2 || (face == 0 && facing >= 2) {
            return false;
        }
        let (distance, offset) = if tier < 3 { (4.5, -1.) } else { (5.5, 1.) };
        std::array::from_fn(|axis| {
            0.5 + (NORMALS[face][axis] * distance + NORMALS[facing][axis] * offset) / 16.
        })
    };
    point
        .into_iter()
        .zip(center)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        < 0.25_f32.powi(2)
}

fn number(tag: &Tag, key: &str, default: i32) -> i32 {
    match tag.get(key) {
        Some(Value::Int(n)) => *n,
        _ => default,
    }
}

fn extension_reading(max: i32, step: i32, value: i32, purpose: u32) -> api::Reading {
    // MotorExtensionScrollValueBehaviour.createBoard divides both the value
    // and the configured maximum by the step using integer division. A
    // partial final interval is not an additional selectable board position.
    let board_max = max / step * step;
    let copy = purpose == api::COPY;
    let max = if copy { max } else { board_max };
    let min = i32::from(copy);
    api::Reading {
        row: 0,
        value: value.clamp(min, max),
        min,
        max,
        step: if copy { 1 } else { step },
        rows: 1,
    }
}

fn extension_selection(max: i32, step: i32, value: i32, purpose: u32) -> i32 {
    let index = if purpose == api::COPY {
        value
    } else {
        value / step
    };
    // The release clamps the selected index to one before multiplying, then
    // ScrollValueBehaviour.setValue clamps against the configured raw maximum.
    index.max(1).saturating_mul(step).clamp(1, max)
}

fn reading(tier: usize, tag: &Tag, purpose: u32) -> api::Reading {
    let cfg = crate::config::get();
    match tier {
        0..=2 => {
            let max = cfg.motor_speed[tier];
            let rpm = number(tag, "ScrollValue", 16).clamp(-max, max);
            api::Reading {
                row: i32::from(rpm >= 0),
                value: rpm.abs(),
                min: 0,
                max,
                step: 1,
                rows: 2,
            }
        }
        3..=4 => {
            let i = tier - 3;
            let max = (cfg.extension_multiplier[i] * 100.) as i32;
            let step = cfg.extension_step[i];
            let old = match tag.get("stressMultiplier") {
                Some(Value::Float(n)) if n.is_finite() => (n * 100.).round() as i32,
                _ => 100,
            };
            // Clipboard stores the raw percentage. The editor exposes the
            // released quantized selection as percent labels (step-sized values).
            extension_reading(max, step, number(tag, "ScrollValue", old), purpose)
        }
        _ => api::Reading {
            row: 0,
            value: number(tag, "ScrollValue", 15).clamp(0, 15),
            min: 0,
            max: 15,
            step: 1,
            rows: 1,
        },
    }
}

fn live(
    world: World<'_>,
    ctx: &api::Context,
) -> Option<(Content, EntitySnapshot, Tag, usize, String)> {
    if ctx.size < std::mem::size_of::<api::Context>()
        || !matches!(ctx.purpose, api::EDIT | api::COPY)
    {
        return None;
    }
    let content = *CONTENT.get()?;
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
        return None;
    }
    let selector = content.describe_state(snapshot.state)?;
    let (id, props) = selector.split_once('[')?;
    let tier = IDS
        .iter()
        .position(|name| id.strip_prefix("create_new_age:") == Some(*name))?;
    if ctx.purpose == api::EDIT {
        let facing = if tier == 5 {
            0
        } else {
            let face = props
                .trim_end_matches(']')
                .split(',')
                .find_map(|p| p.strip_prefix("facing="))?;
            crate::machines::FACES.iter().position(|f| *f == face)?
        };
        if !hit(tier, facing, usize::from(ctx.face), ctx.hit) {
            return None;
        }
    }
    let tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Some((content, snapshot, tag, tier, selector))
}

fn read_live(world: World<'_>, ctx: &api::Context) -> Option<api::Reading> {
    let (_, _, tag, tier, _) = live(world, ctx)?;
    Some(reading(tier, &tag, ctx.purpose))
}

fn write_live(
    world: World<'_>,
    ctx: &api::Context,
    expected: api::Reading,
    row: i32,
    value: i32,
) -> Option<bool> {
    let (content, snapshot, mut tag, tier, selector) = live(world, ctx)?;
    if reading(tier, &tag, ctx.purpose) != expected || !(0..expected.rows).contains(&row) {
        return None;
    }
    if ctx.purpose == api::EDIT
        && (!(expected.min..=expected.max).contains(&value)
            || (value != expected.max && (value - expected.min) % expected.step != 0))
    {
        return None;
    }
    let next = match tier {
        0..=2 => value.clamp(1, expected.max) * if row == 0 { -1 } else { 1 },
        3..=4 => {
            let cfg = crate::config::get();
            let i = tier - 3;
            let percent = extension_selection(
                (cfg.extension_multiplier[i] * 100.) as i32,
                cfg.extension_step[i],
                value,
                ctx.purpose,
            );
            tag.insert(
                "stressMultiplier".into(),
                Value::Float(percent as f32 / 100.),
            );
            percent
        }
        _ => value.clamp(0, 15),
    };
    tag.insert("ScrollValue".into(), Value::Int(next));
    let bytes = fastnbt::to_bytes(&tag).ok()?;
    if tier == 5 && matches!(tag.get("energy"),Some(Value::Long(n)) if *n > 0) {
        let mode = if selector.contains("mode=pull") {
            "pull"
        } else {
            "inert"
        };
        let state = content.state(&format!(
            "create_new_age:street_light[light_level={next},mode={mode}]"
        ))?;
        if state != snapshot.state {
            return Some(world.compare_replace_entity(
                ctx.position,
                &snapshot,
                state,
                Some(&bytes),
            ));
        }
    }
    Some(world.compare_entity(ctx.position, &snapshot, &bytes))
}

unsafe extern "C" fn read(ctx: *const api::Context, out: *mut api::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: service lends both pointers for the synchronous callback.
        let Some((ctx, out)) = unsafe { ctx.as_ref() }.zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the service lends the world for the duration of read.
        let Some(value) =
            (unsafe { services::with_borrowed_world(ctx.world, |world| read_live(world, ctx)) })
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
    ctx: *const api::Context,
    expected: *const api::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: service lends both pointers and the world for this callback.
        let Some((ctx, expected)) = unsafe { ctx.as_ref() }.zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        // SAFETY: the service lends the world for the duration of write.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                write_live(world, ctx, *expected, row, value)
            })
        }
        .flatten()
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_value_box_offsets_and_side_rules() {
        assert!(hit(0, 2, 1, [0.5, 12.5 / 16., 9. / 16.]));
        assert!(!hit(0, 2, 0, [0.5, 3.5 / 16., 9. / 16.]));
        assert!(!hit(0, 2, 2, [0.5, 0.5, 0.1]));
        assert!(hit(4, 2, 1, [0.5, 13.5 / 16., 7. / 16.]));
        assert!(hit(5, 0, 3, [0.5, 9. / 16., 12.5 / 16.]));
        assert!(!hit(5, 0, 1, [0.5, 1., 0.5]));
        assert!(!hit(5, 0, 3, [0., 0., 0.]));
    }
    #[test]
    fn clipboard_retains_signed_rpm_and_raw_percent() {
        let tag = Tag::from([("ScrollValue".into(), Value::Int(-27))]);
        let rpm = reading(0, &tag, api::COPY);
        assert_eq!((rpm.row, rpm.value), (0, 27));
        let tag = Tag::from([("ScrollValue".into(), Value::Int(104))]);
        assert_eq!(reading(4, &tag, api::COPY).value, 104);
        assert_eq!(reading(4, &tag, api::EDIT).step, 8);
        assert_eq!(reading(5, &Tag::new(), api::COPY).value, 15);
    }

    #[test]
    fn extension_board_uses_integer_division_but_copy_retains_raw_range() {
        let edit = extension_reading(805, 8, 805, api::EDIT);
        assert_eq!(
            (edit.min, edit.max, edit.value, edit.step),
            (0, 800, 800, 8)
        );
        let copy = extension_reading(805, 8, 805, api::COPY);
        assert_eq!(
            (copy.min, copy.max, copy.value, copy.step),
            (1, 805, 805, 1)
        );
        assert_eq!(extension_selection(805, 8, 800, api::EDIT), 800);
        assert_eq!(extension_selection(805, 8, 0, api::EDIT), 8);
        assert_eq!(extension_selection(805, 8, 101, api::COPY), 805);
        let single = extension_reading(100, 200, 100, api::EDIT);
        assert_eq!(
            (single.min, single.max, single.value, single.step),
            (0, 0, 0, 200)
        );
        assert_eq!(extension_selection(100, 200, 0, api::EDIT), 100);
    }
}
