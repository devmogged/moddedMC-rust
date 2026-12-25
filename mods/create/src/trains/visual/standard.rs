//! Put the release tie and its independently curved rails on each existing
//! span carrier. Its ordinary item model remains a full, continuous rail if
//! the companion or locally supplied release geometry is unavailable.
use super::{BlockDisplay, Vec3, World, rotate};
use fastnbt::{IntArray, nbt};

fn vec([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3 {
        x: f64::from(x),
        y: f64::from(y),
        z: f64::from(z),
    }
}

fn floats(p: Vec3) -> [f32; 3] {
    [p.x as f32, p.y as f32, p.z as f32]
}

fn product([x, y, z, w]: [f64; 4], [a, b, c, d]: [f64; 4]) -> [f32; 4] {
    [
        w * a + x * d + y * c - z * b,
        w * b - x * c + y * d + z * a,
        w * c + x * b - y * a + z * d,
        w * d - x * a - y * b - z * c,
    ]
    .map(|v| v as f32)
}

fn local_frame(inv: [f64; 4], center: Vec3, child: &BlockDisplay) -> ([f32; 3], [f32; 4]) {
    (
        floats(rotate(inv, vec(child.translation).minus(center))),
        product(inv, child.rotation.map(f64::from)),
    )
}

pub(super) fn span(
    world: World<'_>,
    mut base: BlockDisplay,
    parts: &[(usize, BlockDisplay, [i32; 3])],
) -> Option<i32> {
    let displays = moddedmc_api::stacks::require_item_transforms().ok()?;
    let q = base.rotation.map(f64::from);
    let inv = [-q[0], -q[1], -q[2], q[3]];
    // Item model coordinates are centered; the block fallback begins at a corner.
    let center = vec(base.translation).plus(rotate(q, vec(base.scale).scale(0.5)));
    base.translation = floats(center);
    let parts: Vec<_> = parts
        .iter()
        .map(|(part, child, light)| {
            // First undo the outer nonuniform Z scale in the renderer, then use
            // these rigid local frames. Inner and outer rails keep distinct lengths.
            let (t, rotation) = local_frame(inv, center, child);
            let name = ["tie", "left", "right"][*part];
            nbt!({
                "part": name,
                "t": t, "q": rotation, "sz": child.scale[2],
                "light": IntArray::new(light.to_vec()),
            })
        })
        .collect();
    let stack = fastnbt::to_bytes(&nbt!({
        "id":"minecraft:rail", "count":1i32, "components":{
            "minecraft:item_model":"create:moddedmc/parts/standard_curve/span",
            "minecraft:custom_data":{"moddedmc:span_parts":{"length":base.scale[2], "instances":parts}}
        }
    })).ok()?;
    displays.spawn(world, &stack, &base, 0)
}

#[cfg(test)]
mod tests {
    use super::super::{CurveRecord, chord_display, partial_transforms};
    use super::*;

    #[test]
    fn the_inner_and_outer_release_rails_keep_their_own_endpoints_in_one_span() {
        let p = |x, y, z| Vec3 { x, y, z };
        for rise in [0., 2., -2.] {
            let origin = p(0.5, 150., 0.5);
            let curve = CurveRecord {
                block_positions: [[0, 150, 0], [8, 150, 8]],
                starts: [origin, p(8.5, 150. + rise, 8.5)],
                axes: [p(1., 0., 0.), p(0., 0., -1.)],
                normals: [p(0., 1., 0.); 2],
                material: "create:andesite".to_owned(),
                primary: true,
                girder: false,
                smoothing: None,
            };
            let g = curve.geometry().unwrap();
            let parts = partial_transforms(origin, &curve);
            assert_eq!(parts.len(), 3 * g.segment_count());
            assert!((parts[1].1.scale[2] - parts[2].1.scale[2]).abs() > 0.01);
            for (i, group) in parts.chunks(6).enumerate() {
                let a = g.position(g.segment_t(i * 2).unwrap());
                let b = g.position(g.segment_t((i * 2 + 2).min(g.segment_count())).unwrap());
                let base = chord_display(origin, a, b).unwrap();
                let q = base.rotation.map(f64::from);
                let inv = [-q[0], -q[1], -q[2], q[3]];
                let center = vec(base.translation).plus(rotate(q, vec(base.scale).scale(0.5)));
                for (_, child, _) in group {
                    let (local, rotation) = local_frame(inv, center, child);
                    // Local OBJ forward end remains on its original rail edge,
                    // regardless of carrier yaw, pitch or native fallback length.
                    let tip = p(0., 0., f64::from(child.scale[2]) * 0.5);
                    let grouped = center.plus(rotate(
                        q,
                        vec(local).plus(rotate(rotation.map(f64::from), tip)),
                    ));
                    let individual =
                        vec(child.translation).plus(rotate(child.rotation.map(f64::from), tip));
                    assert!(grouped.distance(individual) < 1e-5);
                }
            }
        }
    }
}
