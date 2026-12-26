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

#[test]
fn cross_region_checkpoint_retries_boundary_and_reopens_exact_suffix() {
    use crate::{
        completed_prefix,
        patterns::{RegionCache, RegionStep},
        write_checkpoint_file,
    };
    use moddedmc_api::abi::{
        REGION_STATUS_EMPTY, REGION_STATUS_FULL, REGION_STATUS_PARTIAL, REGION_STATUS_UNKNOWN,
    };
    use std::{
        collections::BTreeMap,
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    // Four clipped regions, centered on the origin. The Chunky region order
    // enters the north region before the northwest and west regions. Pin the
    // coordinates rather than deriving the expectations from the iterator.
    let selection = Selection {
        radius: 16.0,
        pattern: Pattern::Region,
        ..Selection::default()
    };
    let order = [
        ChunkPos(0, 0),
        ChunkPos(0, 1),
        ChunkPos(1, 0),
        ChunkPos(1, 1),
        ChunkPos(0, -1),
        ChunkPos(1, -1),
        ChunkPos(-1, -1),
        ChunkPos(-1, 0),
        ChunkPos(-1, 1),
    ];
    let total = selection.total();
    assert_eq!(total, 9);
    let mut cursor = selection.chunks_from(0, total).peekable();
    let mut scanned = Vec::new();
    let mut processed = Vec::new();
    let mut generated = Vec::new();
    let mut cache = RegionCache::default();
    let poll = |cache: &mut RegionCache, pos, active, scanned: &mut Vec<ChunkPos>| {
        cache.poll(
            pos,
            false,
            || active,
            |region| {
                scanned.push(region);
                true
            },
        )
    };

    assert_eq!(poll(&mut cache, order[0], true, &mut scanned), None);
    let mut center = Box::new([REGION_STATUS_FULL; 1024]);
    center[33] = REGION_STATUS_PARTIAL; // (1, 1)
    cache.complete(Some(center));
    for (index, expected) in [
        RegionStep::SkipFull,
        RegionStep::SkipFull,
        RegionStep::SkipFull,
        RegionStep::Generate,
    ]
    .into_iter()
    .enumerate()
    {
        let pos = cursor.next().unwrap();
        assert_eq!(pos, order[index]);
        assert_eq!(poll(&mut cache, pos, true, &mut scanned), Some(expected));
        processed.push(pos);
    }
    generated.push(order[3]); // Submitted; the worker has not received completion.
    let mut inflight = BTreeMap::from([(3, 0)]);
    let stopped = *cursor.peek().unwrap();
    assert_eq!(stopped, ChunkPos(0, -1));
    assert_eq!(poll(&mut cache, stopped, true, &mut scanned), None);

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("chunky-seam-{}-{nonce}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("task.txt");
    let sent = processed.len() as u64;
    let save_and_read = |pending: &BTreeMap<u64, u64>| {
        write_checkpoint_file(
            path.clone(),
            SavedTask {
                selection,
                done: completed_prefix(pending, sent, u64::MAX),
                owner: Some([9; 16]),
            },
        )
        .unwrap();
        parse_task(&fs::read_to_string(&path).unwrap()).unwrap()
    };
    assert_eq!(save_and_read(&inflight).done, 3); // Earlier generation still pending.

    let mut north = Box::new([REGION_STATUS_FULL; 1024]);
    north[992] = REGION_STATUS_UNKNOWN; // (0, -1), local z=31
    north[993] = REGION_STATUS_EMPTY; // (1, -1)
    assert_eq!(poll(&mut cache, stopped, true, &mut scanned), None); // Still awaiting reply.
    cache.complete(Some(north.clone()));
    // Paused; no retry yet, even though the first read has finished.
    assert_eq!(poll(&mut cache, stopped, false, &mut scanned), None);
    cache.set_full(order[3]);
    inflight.remove(&3);
    assert_eq!(save_and_read(&inflight).done, 4);

    assert_eq!(poll(&mut cache, stopped, true, &mut scanned), None);
    cache.complete(Some(north.clone()));
    assert!(matches!(
        poll(&mut cache, stopped, true, &mut scanned),
        Some(RegionStep::Stop(_))
    ));
    assert_eq!(cursor.peek(), Some(&stopped));
    assert_eq!(scanned, [ChunkPos(0, 0), ChunkPos(0, -1), ChunkPos(0, -1)]);
    let restored = save_and_read(&inflight);
    assert_eq!(restored.done, 4);
    assert_eq!(restored.owner, Some([9; 16]));

    // Fresh cache after a restart. Corrected status for the blocked slot is
    // partial, not Full, so it still needs one generation before advancing.
    north[992] = REGION_STATUS_PARTIAL;
    let mut scans_after = Vec::new();
    let mut resumed_cache = RegionCache::default();
    for pos in restored
        .selection
        .chunks_from(restored.done, restored.selection.total())
    {
        let step = poll(&mut resumed_cache, pos, true, &mut scans_after).unwrap_or_else(|| {
            let states = match scans_after.last().unwrap() {
                ChunkPos(0, -1) => north.clone(),
                ChunkPos(-1, -1) => Box::new([REGION_STATUS_FULL; 1024]),
                ChunkPos(-1, 0) => {
                    let mut west = Box::new([REGION_STATUS_FULL; 1024]);
                    west[63] = REGION_STATUS_PARTIAL; // (-1, 1)
                    west
                }
                region => panic!("unexpected region after resume: {region:?}"),
            };
            resumed_cache.complete(Some(states));
            poll(&mut resumed_cache, pos, true, &mut scans_after).unwrap()
        });
        match step {
            RegionStep::Generate => {
                generated.push(pos);
                resumed_cache.set_full(pos);
            }
            RegionStep::SkipFull => (),
            RegionStep::Stop(reason) => panic!("unexpected resumed stop: {reason}"),
        }
        processed.push(pos);
    }
    assert_eq!(
        scans_after,
        [ChunkPos(0, -1), ChunkPos(-1, -1), ChunkPos(-1, 0)]
    );
    assert_eq!(processed, order);
    assert_eq!(
        generated,
        [
            ChunkPos(1, 1),
            ChunkPos(0, -1),
            ChunkPos(1, -1),
            ChunkPos(-1, 1)
        ]
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn persisted_loop_keeps_its_original_depth_across_resume() {
    fn restore(shape: &str, radius_z_field: &str, done: u64) -> SavedTask {
        parse_task(&format!(
            "center-x=0\ncenter-z=0\nradius=32\n{radius_z_field}shape={shape}\norder=loop\nrate-limit=0\nchunks={done}\n"
        ))
        .expect("modern asymmetric saved loop selection")
    }

    for (case, shape, input_z, z_radius, count) in [
        ("historical square", "square", "radius-z=16\n", 1, 15),
        ("already normalized new square", "square", "", 2, 25),
        ("rectangle", "rectangle", "radius-z=16\n", 1, 15),
    ] {
        // Independently enumerate X columns with ascending Z inside each.
        let expected: Vec<_> = (-2..=2)
            .flat_map(|x| (-z_radius..=z_radius).map(move |z| ChunkPos(x, z)))
            .collect();
        assert_eq!(expected.len(), count);
        let saved = restore(shape, input_z, 0);
        assert_eq!(saved.selection.pattern, Pattern::Loop);
        assert_eq!(saved.selection.total(), count as u64, "{case}");
        assert!(
            saved
                .selection
                .chunks_from(0, count as u64)
                .eq(expected.iter().copied()),
            "{case}"
        );

        for done in [0, 1, 3, 5, count - 1, count] {
            let serialized = task_text(restore(shape, input_z, done as u64));
            assert_eq!(
                serialized
                    .lines()
                    .find(|line| line.starts_with("radius-z=")),
                (!input_z.is_empty()).then_some(input_z.trim_end())
            );
            let resumed = parse_task(&serialized).expect("saved loop round trip");
            assert_eq!(resumed.done, done as u64);
            assert_eq!(
                resumed.selection.total(),
                count as u64,
                "{case} after checkpoint"
            );
            assert!(
                resumed
                    .selection
                    .chunks_from(resumed.done, resumed.selection.total())
                    .eq(expected[done..].iter().copied()),
                "{case} at {done}"
            );
        }
    }
}

#[test]
fn rate_limit_changes_ignore_callbacks_from_older_generations() {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut rate = super::CompletionRate::new(start);
    rate.update(start, 20);

    assert_eq!(rate.wake_at(at(49), 0), at(59));
    assert_eq!(rate.wake_at(at(50), 0), at(50));
    assert_eq!(rate.wake_at(at(50), 1), at(60));
    let old = rate.submitted(at(50));

    rate.update(at(100), 40);
    let current = rate.submitted(at(150));
    assert_ne!(old, current);
    rate.record(at(150), old);
    assert_eq!(rate.completed, 0);
    rate.record(at(150), current);
    assert_eq!(rate.completed, 1);
    rate.update(at(150), 40);
    assert_eq!(rate.generation, current);
    assert_eq!(rate.completed, 1);

    rate.update(at(200), 0);
    assert_eq!(rate.wake_at(at(200), 1), at(200));
    rate.record(at(200), current);
    assert_eq!(rate.completed, 0);
    rate.update(at(250), 20);
    rate.record(at(300), old);
    rate.record(at(300), current);
    assert_eq!(rate.completed, 0);

    let reenabled = rate.submitted(at(300));
    assert_ne!(reenabled, old);
    assert_ne!(reenabled, current);
    rate.record(at(300), reenabled);
    assert_eq!(rate.completed, 1);
}

#[test]
fn failed_callback_watermark_survives_later_completions_and_checkpoint() {
    use std::collections::BTreeMap;

    let selection = Selection {
        center_x: 0.0,
        center_z: 0.0,
        radius: 16.0,
        pattern: Pattern::Loop,
        ..Selection::default()
    };
    let sent = 9;
    let failed_at = 4;
    let mut pending = BTreeMap::from([(2, 0), (7, 0)]);
    assert_eq!(super::completed_prefix(&pending, sent, failed_at), 2);
    pending.remove(&2);
    assert_eq!(super::completed_prefix(&pending, sent, failed_at), 4);
    pending.remove(&7);
    let done = super::completed_prefix(&pending, sent, failed_at);
    assert_eq!(done, 4);
    assert_eq!(super::completed_prefix(&pending, sent, u64::MAX), sent);

    let saved = SavedTask {
        selection,
        done,
        owner: None,
    };
    let restored = parse_task(&task_text(saved)).unwrap();
    assert_eq!(restored.done, 4);
    assert_eq!(restored.selection.total(), sent);
    let expected = [
        ChunkPos(0, 0),
        ChunkPos(0, 1),
        ChunkPos(1, -1),
        ChunkPos(1, 0),
        ChunkPos(1, 1),
    ];
    let suffix = restored
        .selection
        .chunks_from(restored.done, restored.selection.total());
    assert!(suffix.eq(expected));
}
