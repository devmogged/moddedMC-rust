use std::collections::HashSet;

use super::{ChunkPos, Pattern, SavedTask, Selection, Shape, parse_task, task_text};

#[test]
fn resume_preserves_coverage_and_order_across_region_strip_and_ring_boundaries() {
    // 67 × 67 crosses the 63-wide center of a ring, a 64-wide strip
    // and both complete and clipped 32 × 32 regions at negative coordinates.
    // These anchors follow the 1.5.120 default traversal settings, not the
    // checkpoint reader. Loop and strip start at the same corner but diverge
    // on the second chunk. A full region ends on the Hilbert path's east tip.
    let spiral = [(-32, -1), (-49, -17), (-1, 30)];
    for (pattern, anchors) in [
        (Pattern::Loop, [(-66, -33), (-51, -15), (-7, -18)]),
        (Pattern::Strip, [(-65, -34), (-66, -18), (-65, 28)]),
        (Pattern::Ring, [(-63, -32), (-48, -16), (-66, -33)]),
        (Pattern::Spiral, spiral),
        (Pattern::Concentric, spiral),
        (Pattern::Region, [(-64, -31), (-32, -32), (-10, 25)]),
    ] {
        let selection = Selection {
            center_x: -516.0,
            center_z: -2.0,
            radius: 33.0 * 16.0,
            pattern,
            ..Selection::default()
        };
        let total = 67 * 67;
        let ordered: Vec<_> = selection.chunks_from(0, total).collect();
        assert_eq!(selection.total(), total);
        assert_eq!(ordered.len() as u64, total, "{pattern:?}");
        for (index, (x, z)) in [1, 1024, 3969].into_iter().zip(anchors) {
            assert_eq!(ordered[index], ChunkPos(x, z), "{pattern:?} at {index}");
        }
        let unique: HashSet<_> = ordered.iter().copied().collect();
        assert_eq!(unique.len(), ordered.len(), "{pattern:?}");
        assert!(unique.iter().all(|&p| selection.contains(p)), "{pattern:?}");
        for prefix in [0, 1, 1023, 1024, 3968, 3969, 4288, total - 1, total] {
            let SavedTask {
                selection: saved,
                done: start,
                owner,
            } = parse_task(&task_text(SavedTask {
                selection,
                done: prefix,
                owner: None,
            }))
            .unwrap();
            assert_eq!(owner, None);
            assert_eq!(start, prefix);
            assert_eq!(saved.pattern, pattern);
            assert!(
                saved
                    .chunks_from(start, saved.total())
                    .eq(ordered[start as usize..].iter().copied()),
                "{pattern:?} from {prefix}"
            );
        }
    }
}

#[test]
fn selection_footprints_use_chunk_centers_and_the_requested_axes() {
    // 1.5.120 tests chunk centers. At radius 32, X is five chunks wide
    // even for the polygons; only rectangle and ellipse use the shorter Z axis.
    // Rows run north to south so a mirrored polygon cannot pass by count alone.
    for (shape, rows) in [
        (Shape::Square, "##### ##### ##### ##### #####"),
        (Shape::Circle, ".###. ##### ##### ##### .###."),
        (Shape::Diamond, "..#.. .###. ##### .###. ..#.."),
        (Shape::Triangle, "..#.. ..#.. .###. .###. #####"),
        (Shape::Hexagon, ".###. .###. ##### .###. .###."),
        (Shape::Pentagon, "..#.. ##### ##### .###. .###."),
        (Shape::Star, "..#.. ..#.. .###. .#.#. ....."),
        (Shape::Rectangle, "..... ##### ##### ##### ....."),
        (Shape::Ellipse, "..... .###. ##### .###. ....."),
    ] {
        let selection = Selection {
            shape,
            center_x: -16.0,
            center_z: 32.0,
            radius: 32.0,
            radius_z: Some(16.0),
            ..Selection::default()
        };
        for (z, row) in rows.split(' ').enumerate() {
            for (x, expected) in row.bytes().enumerate() {
                let pos = ChunkPos(x as i32 - 3, z as i32);
                assert_eq!(
                    selection.contains(pos),
                    expected == b'#',
                    "{shape:?} {pos:?}"
                );
            }
        }
    }
}

#[test]
fn owner_metadata_survives_resume_without_invalidating_legacy_work() {
    let owner = 0x0123456789abcdef1020304050607080_u128.to_be_bytes();
    let saved = task_text(SavedTask {
        selection: Selection::default(),
        done: 44,
        owner: Some(owner),
    });
    assert!(saved.contains("owner-uuid=0123456789abcdef1020304050607080\n"));
    let restored = parse_task(&saved).unwrap();
    assert_eq!(restored.owner, Some(owner));
    assert_eq!(restored.done, 44);
    let (old, _) = saved.split_once("owner-uuid=").unwrap();
    for suffix in [
        "",
        "owner-uuid=a",
        "owner-uuid=+123456789abcdef1020304050607080",
    ] {
        let restored = parse_task(&format!("{old}{suffix}")).unwrap();
        assert_eq!(restored.owner, None);
        assert_eq!(restored.done, 44);
    }
}
