//! Draw saved Bezier curves with either a carrier or registered track partials.
use super::{curve::CurveRecord, math::Vec3, runtime, track::TrackShape};
use moddedmc_api::{
    Pos,
    block_displays::BlockDisplay,
    content::{Content, World},
};

mod standard;

pub(super) enum CurveDisplay {
    Block(i32),
    Item(i32),
}

pub(super) fn show(
    world: World<'_>,
    content: Content,
    anchor: Pos,
    curves: &[CurveRecord],
    ids: &mut Vec<CurveDisplay>,
) {
    let Some(&displays) = crate::BLOCK_DISPLAYS.get() else {
        return;
    };
    let origin = Vec3 {
        x: f64::from(anchor.x) + 0.5,
        y: f64::from(anchor.y),
        z: f64::from(anchor.z) + 0.5,
    };

    for curve in curves.iter().filter(|curve| curve.primary) {
        let material = runtime::material_track(content, &curve.material).unwrap_or(runtime::BASE);
        if let Some(parts) = runtime::curve_parts(content, material) {
            show_parts(world, origin, curve, parts, ids);
            continue;
        }
        let Some(track) = runtime::rail_state(content, material, TrackShape::ZOrtho, false, false)
        else {
            continue;
        };
        let Some(geometry) = curve.geometry() else {
            continue;
        };
        let segments = geometry.segment_count();
        let partials = (material == runtime::BASE)
            .then(|| partial_transforms(origin, curve))
            .filter(|parts| parts.len() == 3 * segments);
        for i in (0..segments).step_by(2) {
            let (Some(a), Some(b)) = (
                geometry.segment_t(i),
                geometry.segment_t((i + 2).min(segments)),
            ) else {
                continue;
            };
            let (a, b) = (geometry.position(a), geometry.position(b));
            let Some(display) = chord_display(origin, a, b) else {
                continue;
            };
            if let Some(parts) = &partials
                && let Some(id) =
                    standard::span(world, display, &parts[3 * i..3 * (i + 2).min(segments)])
            {
                ids.push(CurveDisplay::Item(id));
            } else if let Some(id) = displays.spawn(world, track, &display) {
                ids.push(CurveDisplay::Block(id));
            }
        }
    }
}

/// The native fallback uses the release's Z-oriented block. Its six rail faces
/// run the length of one block (local Z=0..1). The 43.9 model-pixel dimension
/// is the transverse sleeper width, not the forward length.
fn chord_display(origin: Vec3, a: Vec3, b: Vec3) -> Option<BlockDisplay> {
    let delta = b.minus(a);
    let length = delta.dot(delta).sqrt();
    if length < 1.0e-6 {
        return None;
    }
    let forward = delta.scale(length.recip());
    let yaw = forward.x.atan2(forward.z);
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sp, cp) = (-forward.y.clamp(-1.0, 1.0).asin() * 0.5).sin_cos();
    let right = Vec3 {
        x: yaw.cos(),
        y: 0.0,
        z: -yaw.sin(),
    };
    let start = a.minus(origin).minus(right.scale(0.5));
    Some(BlockDisplay {
        // Anchor all spans in the owning endpoint's chunk, even on a grade.
        position: [origin.x, origin.y, origin.z],
        translation: [start.x as f32, start.y as f32, start.z as f32],
        rotation: [
            (cy * sp) as f32,
            (sy * cp) as f32,
            (-sy * sp) as f32,
            (cy * cp) as f32,
        ],
        scale: [1.0, 1.0, length as f32],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    })
}

/// Create's BezierConnection.SegmentAngles: one tie and two individually oriented
/// rails per equal-distance interval. Models use the original OBJ local origin.
fn show_parts(
    world: World<'_>,
    origin: Vec3,
    curve: &CurveRecord,
    parts: &[String; 3],
    ids: &mut Vec<CurveDisplay>,
) {
    let Ok(displays) = moddedmc_api::stacks::require_item_transforms() else {
        return;
    };
    for (part, transform, light_offset) in partial_transforms(origin, curve) {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {
                "minecraft:item_model": parts[part].as_str(),
                "minecraft:custom_data": {"moddedmc:display_light_offset": fastnbt::IntArray::new(light_offset.to_vec())}
            }
        }));
        if let Ok(stack) = stack
            && let Some(id) = displays.spawn(world, &stack, &transform, 0)
        {
            ids.push(CurveDisplay::Item(id));
        }
    }
}

fn partial_transforms(origin: Vec3, curve: &CurveRecord) -> Vec<(usize, BlockDisplay, [i32; 3])> {
    let Some(geometry) = curve.geometry() else {
        return Vec::new();
    };
    let mut result = Vec::with_capacity(geometry.segment_count() * 3);
    let mut previous: Option<[Vec3; 2]> = None;
    for i in 0..=geometry.segment_count() {
        let Some(t) = geometry.segment_t(i) else {
            continue;
        };
        let middle = geometry.position(t).plus(Vec3 {
            x: 0.0,
            y: 3.0 / 16.0,
            z: 0.0,
        });
        let normal = slerp(curve.normals, t)
            .cross(geometry.tangent(t))
            .normalized();
        let offsets = [
            middle.plus(normal.scale(0.965)),
            middle.minus(normal.scale(0.965)),
        ];
        if let Some(old) = previous {
            let light_offset = [
                (middle.x.floor() - origin.x.floor()) as i32,
                (middle.y.floor() - origin.y.floor()) as i32,
                (middle.z.floor() - origin.z.floor()) as i32,
            ];
            let prev_middle = old[0].plus(old[1]).scale(0.5);
            if let Some(transform) = part_transform(
                origin,
                prev_middle,
                middle.minus(prev_middle),
                normal,
                Vec3 {
                    x: -0.5,
                    y: -2.0 / 16.0 - 1.0 / 256.0,
                    z: 0.0,
                },
                1.0,
            ) {
                result.push((0, transform, light_offset));
            }
            for j in 0..2 {
                let diff = offsets[j].minus(old[j]);
                let scale = diff.dot(diff).sqrt()
                    * if i == geometry.segment_count() {
                        2.2
                    } else {
                        2.1
                    };
                if let Some(transform) = part_transform(
                    origin,
                    old[j],
                    diff,
                    normal,
                    Vec3 {
                        x: 0.0,
                        y: -2.0 / 16.0 - 1.0 / 256.0,
                        z: -1.0 / 32.0,
                    },
                    scale,
                ) {
                    result.push((j + 1, transform, light_offset));
                }
            }
        }
        previous = Some(offsets);
    }
    result
}

fn slerp([a, b]: [Vec3; 2], t: f64) -> Vec3 {
    let a = a.normalized();
    let b = b.normalized();
    let angle = a.dot(b).clamp(-1.0, 1.0).acos();
    let sine = angle.sin();
    if sine.abs() < 1.0e-6 {
        return a.plus(b.minus(a).scale(t)).normalized();
    }
    a.scale(((1.0 - t) * angle).sin() / sine)
        .plus(b.scale((t * angle).sin() / sine))
}

fn rotate([x, y, z, w]: [f64; 4], vector: Vec3) -> Vec3 {
    let q = Vec3 { x, y, z };
    let twice = q.cross(vector).scale(2.0);
    vector.plus(twice.scale(w)).plus(q.cross(twice))
}

fn part_transform(
    origin: Vec3,
    base: Vec3,
    diff: Vec3,
    normal: Vec3,
    offset: Vec3,
    scale: f64,
) -> Option<BlockDisplay> {
    if diff.dot(diff) < 1.0e-12 || normal.dot(normal) < 0.5 {
        return None;
    }
    // TrackRenderer.getModelAngles: yaw, pitch and signed banking around the forward axis.
    let yaw = diff.x.atan2(diff.z);
    let pitch = diff.x.hypot(diff.z).atan2(diff.y) - std::f64::consts::FRAC_PI_2;
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    let [x, y, z, w] = [cy * sp, sy * cp, -sy * sp, cy * cp];
    let up = rotate(
        [x, y, z, w],
        Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
    );
    let side = up.dot(normal);
    let sign = if side.abs() < 1.0e-12 {
        if up.minus(normal).dot(up.minus(normal)) < 0.5 {
            -1.0
        } else {
            1.0
        }
    } else {
        side.signum()
    };
    let roll = diff
        .cross(normal)
        .normalized()
        .dot(up)
        .clamp(-1.0, 1.0)
        .acos()
        * sign;
    let (sr, cr) = (roll * 0.5).sin_cos();
    let rotation = [
        x * cr + y * sr,
        y * cr - x * sr,
        z * cr + w * sr,
        w * cr - z * sr,
    ];
    let translation = base.minus(origin).plus(rotate(rotation, offset));
    Some(BlockDisplay {
        position: [origin.x, origin.y, origin.z],
        translation: [
            translation.x as f32,
            translation.y as f32,
            translation.z as f32,
        ],
        rotation: rotation.map(|v| v as f32),
        scale: [1.0, 1.0, scale as f32],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    })
}

pub(super) fn clear(world: World<'_>, ids: Vec<CurveDisplay>) {
    for id in ids {
        match id {
            CurveDisplay::Block(id) => {
                if let Some(displays) = crate::BLOCK_DISPLAYS.get() {
                    displays.remove(world, id);
                }
            }
            CurveDisplay::Item(id) => {
                if let Some(displays) = crate::DISPLAYS.get() {
                    displays.remove(world, id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_model_fills_the_curve_chord_up_and_around_a_bend() {
        let origin = Vec3 {
            x: 64.5,
            y: 101.0,
            z: 1.5,
        };
        let start = Vec3 {
            x: 57.0,
            y: 103.5,
            z: -2.0,
        };
        for delta in [
            Vec3 {
                x: -0.87,
                y: 0.38,
                z: 0.23,
            },
            Vec3 {
                x: 0.11,
                y: -0.39,
                z: -0.88,
            },
            Vec3 {
                x: 0.72,
                y: 0.0,
                z: -0.64,
            },
        ] {
            let end = start.plus(delta);
            let display = chord_display(origin, start, end).unwrap();
            let [x, y, z] = display.translation.map(f64::from);
            let base = origin.plus(Vec3 { x, y, z });
            for (model_z, expected) in [(0.0, start), (1.0, end)] {
                let actual = base.plus(rotate(
                    display.rotation.map(f64::from),
                    Vec3 {
                        x: 0.5,
                        y: 0.0,
                        z: f64::from(display.scale[2]) * model_z,
                    },
                ));
                let error = actual.minus(expected);
                assert!(error.dot(error) < 1.0e-11);
            }
        }
        assert!(chord_display(origin, start, start).is_none());
    }
}
