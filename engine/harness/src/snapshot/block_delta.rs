//! Classify observed block transitions from four stopped, independently verified saves.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::scenario::{Area, Position, parse_area};

use super::block_states;

type Blocks = BTreeMap<Position, String>;
const MAX_DELTA_CELLS: i64 = 524_288; // the historical portal box; four maps rather than two

fn diagnostic_area(text: &str) -> Result<Area, String> {
    let area = parse_area(text)?;
    let cells = (0..3)
        .map(|i| i64::from(area.max[i]) - i64::from(area.min[i]) + 1)
        .product::<i64>();
    if cells > MAX_DELTA_CELLS {
        return Err("four-save diagnostic area exceeds 524288 blocks".into());
    }
    Ok(area)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    UnchangedEqual,
    UnchangedMismatch,
    ReferenceOnly,
    SubjectOnly,
    SameTransition,
    DifferentTransitions,
}

impl Kind {
    const ALL: [Self; 6] = [
        Self::UnchangedEqual,
        Self::UnchangedMismatch,
        Self::ReferenceOnly,
        Self::SubjectOnly,
        Self::SameTransition,
        Self::DifferentTransitions,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::UnchangedEqual => "unchanged/equal",
            Self::UnchangedMismatch => "unchanged/mismatch",
            Self::ReferenceOnly => "reference-only change",
            Self::SubjectOnly => "subject-only change",
            Self::SameTransition => "same before/after transition",
            Self::DifferentTransitions => "different before/after transitions",
        }
    }
}

struct Category {
    count: usize,
    first_position: Position,
    first_states: [String; 4],
}

#[derive(Default)]
struct Report {
    cells: usize,
    baseline_mismatches: usize,
    override_mismatches: usize,
    reference_changes: usize,
    subject_changes: usize,
    categories: BTreeMap<Kind, Category>,
}

impl Report {
    fn count(&self, kind: Kind) -> usize {
        self.categories
            .get(&kind)
            .map_or(0, |category| category.count)
    }

    fn status(&self) -> u8 {
        if self.reference_changes == 0 && self.subject_changes == 0 {
            return 2; // an unobserved effect is not a positive matched control
        }
        if self.override_mismatches != 0
            || self.count(Kind::ReferenceOnly) != 0
            || self.count(Kind::SubjectOnly) != 0
            || self.count(Kind::DifferentTransitions) != 0
        {
            return 1;
        }
        0
    }
}

fn summarize(area: Area, maps: [&Blocks; 4]) -> Report {
    let mut report = Report::default();
    // Match the existing compare-blocks traversal, including its omitted-air convention.
    for x in area.min[0]..=area.max[0] {
        for z in area.min[2]..=area.max[2] {
            for y in area.min[1]..=area.max[1] {
                let position = [x, y, z];
                let states = maps.map(|blocks| {
                    blocks
                        .get(&position)
                        .map_or("minecraft:air", String::as_str)
                });
                let [
                    reference_before,
                    subject_before,
                    reference_after,
                    subject_after,
                ] = states;
                let reference_changed = reference_before != reference_after;
                let subject_changed = subject_before != subject_after;
                let baseline_mismatch = reference_before != subject_before;
                let override_mismatch = reference_after != subject_after;
                report.cells += 1;
                report.reference_changes += usize::from(reference_changed);
                report.subject_changes += usize::from(subject_changed);
                report.baseline_mismatches += usize::from(baseline_mismatch);
                report.override_mismatches += usize::from(override_mismatch);
                let kind = match (reference_changed, subject_changed) {
                    (false, false) if baseline_mismatch => Kind::UnchangedMismatch,
                    (false, false) => Kind::UnchangedEqual,
                    (true, false) => Kind::ReferenceOnly,
                    (false, true) => Kind::SubjectOnly,
                    (true, true) if !baseline_mismatch && !override_mismatch => {
                        Kind::SameTransition
                    }
                    (true, true) => Kind::DifferentTransitions,
                };
                report
                    .categories
                    .entry(kind)
                    .or_insert_with(|| Category {
                        count: 0,
                        first_position: position,
                        first_states: states.map(str::to_owned),
                    })
                    .count += 1;
            }
        }
    }
    report
}

#[expect(clippy::print_stdout, reason = "CLI observed block-transition report")]
pub fn cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let dirs = [
        args.next()
            .ok_or("missing baseline reference region directory")?,
        args.next()
            .ok_or("missing baseline subject region directory")?,
        args.next()
            .ok_or("missing override reference region directory")?,
        args.next()
            .ok_or("missing override subject region directory")?,
    ];
    let area = diagnostic_area(&args.collect::<Vec<_>>().join(" "))?;
    let [a, b, c, d] = dirs.map(|dir| {
        Path::new(dir)
            .canonicalize()
            .map_err(|error| format!("{dir}: {error}"))
    });
    let paths = [a?, b?, c?, d?];
    if paths.iter().any(|path| !path.is_dir()) || paths.iter().collect::<BTreeSet<_>>().len() != 4 {
        return Err("expected four distinct existing region directories".into());
    }
    // The caller must establish the matched seeds, captures and configuration receipts;
    // distinct paths alone do not establish provenance or isolate a processor change.
    let reference_before = block_states(&paths[0], area)?;
    let subject_before = block_states(&paths[1], area)?;
    let reference_after = block_states(&paths[2], area)?;
    let subject_after = block_states(&paths[3], area)?;
    let report = summarize(
        area,
        [
            &reference_before,
            &subject_before,
            &reference_after,
            &subject_after,
        ],
    );
    println!(
        "{} sampled cells; baseline mismatches: {}; override mismatches: {}",
        report.cells, report.baseline_mismatches, report.override_mismatches
    );
    println!(
        "observed changes: reference={}, subject={}",
        report.reference_changes, report.subject_changes
    );
    for kind in Kind::ALL {
        print!("{}: {}", kind.label(), report.count(kind));
        if let Some(category) = report.categories.get(&kind) {
            let [x, y, z] = category.first_position;
            let [
                reference_before,
                subject_before,
                reference_after,
                subject_after,
            ] = &category.first_states;
            print!(
                "; first ({x}, {y}, {z}) reference {reference_before} -> {reference_after}, subject {subject_before} -> {subject_after}"
            );
        }
        println!();
    }
    let status = report.status();
    println!(
        "{}",
        match status {
            0 =>
                "matching nonempty sampled transitions and override states; not full terrain acceptance",
            1 => "sampled transitions or override states differ; no cause inferred",
            _ => "no observed change on either side; unqualified effect comparison",
        }
    );
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(entries: &[(i32, &str)]) -> Blocks {
        entries
            .iter()
            .map(|&(x, state)| ([x, 0, 0], state.to_owned()))
            .collect()
    }

    #[test]
    fn distinguishes_every_observed_transition_including_converging_final_states() {
        let area = Area {
            min: [0, 0, 0],
            max: [5, 0, 0],
        };
        let reference_before =
            blocks(&[(0, "stone"), (1, "stone"), (3, "stone"), (5, "blackstone")]);
        let subject_before = blocks(&[
            (0, "stone"),
            (1, "netherrack"),
            (3, "stone"),
            (5, "netherrack"),
        ]);
        let reference_after = blocks(&[
            (0, "stone"),
            (1, "stone"),
            (2, "bricks"),
            (3, "stone"),
            (4, "obsidian"),
            (5, "gilded_blackstone"),
        ]);
        let subject_after = blocks(&[
            (0, "stone"),
            (1, "netherrack"),
            (3, "blackstone"),
            (4, "obsidian"),
            (5, "gilded_blackstone"),
        ]);
        let report = summarize(
            area,
            [
                &reference_before,
                &subject_before,
                &reference_after,
                &subject_after,
            ],
        );
        assert_eq!(report.cells, 6);
        assert_eq!(report.reference_changes, 3);
        assert_eq!(report.subject_changes, 3);
        assert_eq!(report.baseline_mismatches, 2);
        assert_eq!(report.override_mismatches, 3);
        for (x, kind) in (0..6).zip(Kind::ALL) {
            let category = &report.categories[&kind];
            assert_eq!(category.count, 1);
            assert_eq!(category.first_position, [x, 0, 0]);
        }
        assert_eq!(
            report.categories[&Kind::ReferenceOnly].first_states,
            ["minecraft:air", "minecraft:air", "bricks", "minecraft:air"].map(str::to_owned)
        );
        assert_eq!(report.status(), 1);
    }

    #[test]
    fn requires_nonempty_matched_effect_and_no_remaining_saved_mismatch() {
        let area = Area {
            min: [0, 0, 0],
            max: [1, 0, 0],
        };
        let air = blocks(&[]);
        let changed = blocks(&[(0, "stone")]);
        assert_eq!(summarize(area, [&air, &air, &air, &air]).status(), 2);
        assert_eq!(summarize(area, [&air, &air, &changed, &air]).status(), 1);
        assert_eq!(
            summarize(area, [&air, &air, &changed, &changed]).status(),
            0
        );
        let different_baseline = blocks(&[(1, "netherrack")]);
        let different_after = blocks(&[(0, "stone"), (1, "netherrack")]);
        let report = summarize(
            area,
            [&air, &different_baseline, &changed, &different_after],
        );
        assert_eq!(report.count(Kind::SameTransition), 1);
        assert_eq!(report.count(Kind::UnchangedMismatch), 1);
        assert_eq!(report.override_mismatches, 1);
        assert_eq!(report.status(), 1);
        assert_eq!(
            summarize(area, [&air, &different_baseline, &air, &different_baseline]).status(),
            2
        );
    }

    #[test]
    fn witnesses_follow_block_compare_x_z_y_order() {
        let area = Area {
            min: [0, 0, 0],
            max: [0, 1, 1],
        };
        let air = Blocks::new();
        let changed = Blocks::from([
            ([0, 0, 1], "minecraft:obsidian".into()),
            ([0, 1, 0], "minecraft:stone".into()),
        ]);
        let report = summarize(area, [&air, &air, &changed, &changed]);
        let same = &report.categories[&Kind::SameTransition];
        assert_eq!(same.count, 2);
        assert_eq!(same.first_position, [0, 1, 0]);
        assert_eq!(same.first_states[2], "minecraft:stone");
        assert_eq!(report.status(), 0);
    }

    #[test]
    fn four_save_area_keeps_historical_box_but_refuses_expansion() {
        assert!(diagnostic_area("48 0 16 111 127 79").is_ok());
        assert!(diagnostic_area("48 0 16 112 127 79").is_err());
        assert!(diagnostic_area("48 128 16 111 0 79").is_err());
    }

    const LEGACY_PACK_EXPECT: &str = r"expect \bfile/portal-probe\b";
    const BASELINE_PACK_EXPECT: &str = concat!(
        r"expect ^(?:(?:\[[^\r\n]+\]: System chat: )?",
        r"There are 1 data pack\(s\) enabled: \[vanilla \(built-in\)\]|",
        r"There are 2 data pack\(s\) enabled: \[vanilla\], \[pumpkin-unit-test\])$",
    );
    const OVERRIDE_PACK_EXPECT: &str = concat!(
        r"expect ^(?:(?:\[[^\r\n]+\]: System chat: )?",
        r"There are 2 data pack\(s\) enabled: \[vanilla \(built-in\)\], ",
        r"\[file/portal-probe \(world\)\]|",
        r"There are 3 data pack\(s\) enabled: \[vanilla\], \[pumpkin-unit-test\], ",
        r"\[file/portal-probe\])$",
    );

    #[test]
    fn baseline_retains_exact_seed_and_probes_without_the_override() -> Result<(), String> {
        let baseline =
            include_str!("../../../../tests/fixtures/ruined-portal-override/baseline.txt");
        let original = include_str!("../../../../tests/fixtures/ruined-portal-override/probe.txt");
        crate::scenario::parse(baseline)?;
        crate::scenario::parse(original)?;
        let expected = original
            .lines()
            .filter(|line| !line.starts_with('#') && !line.starts_with("datapack-file "))
            .map(|line| {
                if line == LEGACY_PACK_EXPECT {
                    BASELINE_PACK_EXPECT
                } else {
                    line
                }
            })
            .collect::<Vec<_>>();
        let actual = baseline
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        Ok(())
    }

    #[test]
    fn current_probe_pins_metadata_and_admission() -> Result<(), String> {
        let original = include_str!("../../../../tests/fixtures/ruined-portal-override/probe.txt");
        let current =
            include_str!("../../../../tests/fixtures/ruined-portal-override/probe-26.4.1.txt");
        crate::scenario::parse(current)?;
        assert_eq!(
            current,
            original
                .replace(
                    "datapack-file pack.mcmeta portal-probe/pack.mcmeta",
                    "datapack-file pack-26.4.1.mcmeta portal-probe/pack.mcmeta"
                )
                .replace(LEGACY_PACK_EXPECT, OVERRIDE_PACK_EXPECT)
        );
        let legacy_pack: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/ruined-portal-override/pack.mcmeta"
        ))
        .map_err(|error| error.to_string())?;
        let current_pack: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/ruined-portal-override/pack-26.4.1.mcmeta"
        ))
        .map_err(|error| error.to_string())?;
        assert_eq!(legacy_pack["pack"]["min_format"], serde_json::json!(121));
        assert_eq!(legacy_pack["pack"]["max_format"], serde_json::json!(121));
        assert_eq!(
            current_pack["pack"]["min_format"],
            serde_json::json!([129, 0])
        );
        assert_eq!(
            current_pack["pack"]["max_format"],
            serde_json::json!([129, 0])
        );
        Ok(())
    }

    #[test]
    fn pack_receipts_refuse_extra_missing_or_unexpected_enabled_packs()
    -> Result<(), Box<dyn std::error::Error>> {
        let baseline = regex::Regex::new(
            BASELINE_PACK_EXPECT
                .strip_prefix("expect ")
                .ok_or("baseline expect")?,
        )?;
        let overridden = regex::Regex::new(
            OVERRIDE_PACK_EXPECT
                .strip_prefix("expect ")
                .ok_or("override expect")?,
        )?;
        let stock_base =
            "[11:17:27] [Server thread/INFO]: System chat: There are 1 data pack(s) enabled: [vanilla (built-in)]";
        let native_base = "There are 2 data pack(s) enabled: [vanilla], [pumpkin-unit-test]";
        let stock_override =
            "[11:17:27] [Server thread/INFO]: System chat: There are 2 data pack(s) enabled: [vanilla (built-in)], [file/portal-probe (world)]";
        let native_override =
            "There are 3 data pack(s) enabled: [vanilla], [pumpkin-unit-test], [file/portal-probe]";
        for accepted in [stock_base, native_base] {
            assert!(baseline.is_match(accepted));
            assert!(!overridden.is_match(accepted));
        }
        for accepted in [stock_override, native_override] {
            assert!(!baseline.is_match(accepted));
            assert!(overridden.is_match(accepted));
        }
        for refused in [
            "There are 1 data pack(s) enabled: [vanilla]",
            "There are 2 data pack(s) enabled: [vanilla], [file/portal-probe]",
            "[11:17:27] [Server thread/INFO]: System chat: There are 1 data pack(s) enabled: [vanilla]",
            "There are 2 data pack(s) enabled: [vanilla], [file/unexpected]",
            "There are 3 data pack(s) enabled: [vanilla], [file/portal-probe], [file/unexpected]",
            "There are 4 data pack(s) enabled: [vanilla], [pumpkin-unit-test], [file/portal-probe], [file/unexpected]",
            "There are 3 data pack(s) enabled: [vanilla], [file/portal-probe]",
            "Failed: There are 3 data pack(s) enabled: [vanilla], [pumpkin-unit-test], [file/portal-probe]",
            "There are 1 data pack(s) enabled: [vanilla], [file/unexpected]",
        ] {
            assert!(!baseline.is_match(refused), "{refused}");
            assert!(!overridden.is_match(refused), "{refused}");
        }
        Ok(())
    }

    #[test]
    fn repeated_region_directory_is_refused_before_reading_chunks()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let directory = root.path().to_str().ok_or("non-UTF-8 test directory")?;
        let result = cli([
            directory, directory, directory, directory, "0", "0", "0", "0", "0", "0",
        ]
        .into_iter());
        assert_eq!(
            result,
            Err("expected four distinct existing region directories".into())
        );
        Ok(())
    }
}
