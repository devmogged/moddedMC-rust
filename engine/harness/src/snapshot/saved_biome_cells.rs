//! Compare explicit saved Minecraft 26.4.1 biome cells, not noise-quart representatives.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use pumpkin_nbt::{NbtCompound, tag::NbtTag};
use pumpkin_util::math::vector2::Vector2;

use crate::scenario::{Area, Position};

use super::{compound, decode_named_palette, read_region_chunk, validate_terrain_chunk};

pub const USAGE: &str = "moddedmc-harness compare-biome-cells <reference-region-dir> <subject-region-dir> <x0> <y0> <z0> <x1> <y1> <z1> (saved Minecraft 26.4.1 only)";
const DATA_VERSION: i32 = 5141;
const MAX_SAMPLES: usize = 65_536;

type Samples = BTreeMap<Position, String>;

struct Comparison {
    samples: usize,
    differences: usize,
    examples: Vec<(Position, String, String)>,
}

#[expect(clippy::print_stdout, reason = "CLI saved biome cell comparison")]
pub fn cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let reference = args.next().ok_or(USAGE)?;
    let subject = args.next().ok_or(USAGE)?;
    let area = crate::scenario::parse_area(&args.collect::<Vec<_>>().join(" "))?;
    let report = compare(
        &saved_cells(Path::new(reference), area)?,
        &saved_cells(Path::new(subject), area)?,
    )?;
    for ([x, y, z], expected, actual) in report.examples {
        println!("saved biome @ block {x} {y} {z}: {expected} vs {actual}");
    }
    println!(
        "{} differences across {} explicit saved biome cells (Minecraft 26.4.1)",
        report.differences, report.samples
    );
    Ok(u8::from(report.differences != 0))
}

fn sample_count(area: Area) -> Result<usize, String> {
    (0..3)
        .try_fold(1usize, |count, axis| {
            let length =
                usize::try_from(i64::from(area.max[axis]) - i64::from(area.min[axis]) + 1).ok()?;
            count
                .checked_mul(length)
                .filter(|n| (1..=MAX_SAMPLES).contains(n))
        })
        .ok_or_else(|| "saved biome cell comparison requires 1..=65536 samples".into())
}

fn saved_cells(dir: &Path, area: Area) -> Result<Samples, String> {
    let count = sample_count(area)?;
    let mut samples = BTreeMap::new();
    let mut regions = BTreeMap::new();
    for (x, z) in area.chunks() {
        let data = read_region_chunk(dir, &mut regions, Vector2::new(x, z), true)?
            .ok_or_else(|| format!("missing saved terrain chunk {x} {z} in {}", dir.display()))?;
        collect_chunk(&data, &mut samples, area, x, z)
            .map_err(|error| format!("terrain chunk {x} {z} in {}: {error}", dir.display()))?;
    }
    if samples.len() != count {
        return Err(format!(
            "expected {count} explicit biome cells, read {} in {}",
            samples.len(),
            dir.display()
        ));
    }
    Ok(samples)
}

fn collect_chunk(
    data: &NbtCompound,
    samples: &mut Samples,
    area: Area,
    x: i32,
    z: i32,
) -> Result<(), String> {
    validate_terrain_chunk(data, x, z)?;
    if !matches!(data.get("DataVersion"), Some(NbtTag::Int(value)) if *value == DATA_VERSION) {
        return Err("expected a Minecraft 26.4.1 chunk DataVersion".into());
    }
    let mut seen = BTreeSet::new();
    for entry in data.get_list("sections").ok_or("missing sections list")? {
        let section = compound(entry)?;
        let Some(NbtTag::Byte(section_y)) = section.get("Y") else {
            return Err("section with no signed byte Y".into());
        };
        let y = i32::from(*section_y) * 16;
        if !seen.insert(y) {
            return Err(format!("duplicate section at Y={y}"));
        }
        if y + 15 < area.min[1] || y > area.max[1] {
            continue;
        }
        collect_section(section, samples, area, [x * 16, y, z * 16])
            .map_err(|error| format!("section Y={y}: {error}"))?;
    }
    for y in (area.min[1] >> 4)..=(area.max[1] >> 4) {
        if !seen.contains(&(y * 16)) {
            return Err(format!("missing requested section Y={}", y * 16));
        }
    }
    Ok(())
}

fn collect_section(
    section: &NbtCompound,
    samples: &mut Samples,
    area: Area,
    origin: Position,
) -> Result<(), String> {
    let palette = section
        .get_compound("biomes")
        .ok_or("missing explicit saved biome palette")?;
    // The 26.4.1 disk writer emits 4096 entries, including the native
    // expansion of its internal noise quarts. A legacy compact heterogeneous
    // palette cannot establish those stored cells. A singleton is unambiguous.
    let (names, indices) = decode_named_palette::<16>(palette, 0, biome_name)?;
    for (index, id) in (&indices).into_iter().enumerate() {
        let pos = [
            origin[0] + (index & 15) as i32,
            origin[1] + (index >> 8) as i32,
            origin[2] + ((index >> 4) & 15) as i32,
        ];
        if area.contains(pos) && samples.insert(pos, names[id as usize].clone()).is_some() {
            return Err(format!("duplicate saved biome cell at {pos:?}"));
        }
    }
    Ok(())
}

fn biome_name(tag: &NbtTag) -> Result<String, String> {
    let NbtTag::String(name) = tag else {
        return Err("biome palette entries must be registry names".into());
    };
    // Preserve the historical comparison's registry-name spelling policy.
    let name = name.to_string();
    Ok(if name.contains(':') {
        name
    } else {
        format!("minecraft:{name}")
    })
}

fn compare(reference: &Samples, subject: &Samples) -> Result<Comparison, String> {
    if reference.is_empty() || reference.len() != subject.len() {
        return Err("missing or unequal saved biome cell coverage".into());
    }
    let mut report = Comparison {
        samples: reference.len(),
        differences: 0,
        examples: Vec::new(),
    };
    for ((pos, expected), (other, actual)) in reference.iter().zip(subject) {
        if pos != other {
            return Err(format!("saved biome cell coverage differs at {pos:?}"));
        }
        if expected != actual {
            report.differences += 1;
            if report.examples.len() < 20 {
                report
                    .examples
                    .push((*pos, expected.clone(), actual.clone()));
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = Area {
        min: [-16, -16, 16],
        max: [-1, -1, 31],
    };

    fn section(y: i8, packed: Option<Vec<i64>>) -> NbtCompound {
        let mut section = NbtCompound::new();
        section.put_byte("Y", y);
        let mut palette = NbtCompound::new();
        let mut names = vec![NbtTag::String("plains".into())];
        if let Some(data) = packed {
            names.push(NbtTag::String("minecraft:forest".into()));
            palette.put("data", NbtTag::LongArray(data));
        }
        palette.put_list("palette", names);
        section.put_compound("biomes", palette);
        section
    }

    fn chunk(sections: Vec<NbtTag>) -> NbtCompound {
        let mut data = NbtCompound::new();
        data.put_int("xPos", -1);
        data.put_int("zPos", 1);
        data.put_int("DataVersion", DATA_VERSION);
        data.put_string("status", "minecraft:full".into());
        data.put_list("sections", sections);
        data
    }

    fn read(data: &NbtCompound) -> Result<Samples, String> {
        let mut samples = BTreeMap::new();
        collect_chunk(data, &mut samples, AREA, -1, 1)?;
        Ok(samples)
    }

    #[test]
    fn saved_cells_detect_off_center_change_that_quart_comparison_misses() -> Result<(), String> {
        let mut packed = vec![0i64; 64];
        // Both have a forest cell at the representative (2,2,2).
        let center = 2 * 256 + 2 * 16 + 2;
        packed[center / 64] |= 1 << (center % 64);
        let reference = chunk(vec![NbtTag::Compound(section(-1, Some(packed.clone())))]);
        // One additional forest cell at x=1, y=z=0 is invisible at quart centers.
        packed[0] |= 1 << 1;
        let subject = chunk(vec![NbtTag::Compound(section(-1, Some(packed)))]);
        let quart_area = Area {
            min: AREA.min.map(|coordinate| coordinate >> 2),
            max: AREA.max.map(|coordinate| coordinate >> 2),
        };
        let mut old_reference = BTreeMap::new();
        let mut old_subject = BTreeMap::new();
        super::super::collect_biomes(&reference, &mut old_reference, quart_area, -1, 1)?;
        super::super::collect_biomes(&subject, &mut old_subject, quart_area, -1, 1)?;
        assert_eq!(old_reference.len(), 64);
        assert_eq!(old_reference, old_subject);

        let reference = read(&reference)?;
        let subject = read(&subject)?;
        assert_eq!(reference.len(), 4096);
        assert_eq!(
            reference.get(&[-14, -14, 18]).map(String::as_str),
            Some("minecraft:forest")
        );
        assert_eq!(compare(&reference, &reference)?.differences, 0);
        let report = compare(&reference, &subject)?;
        assert_eq!((report.samples, report.differences), (4096, 1));
        assert_eq!(
            report.examples,
            vec![(
                [-15, -16, 16],
                String::from("minecraft:plains"),
                String::from("minecraft:forest"),
            )]
        );
        Ok(())
    }

    #[test]
    fn saved_cells_require_current_full_coordinates_and_explicit_sections() -> Result<(), String> {
        let valid = chunk(vec![NbtTag::Compound(section(-1, None))]);
        let samples = read(&valid)?;
        assert_eq!(samples.len(), 4096);
        assert_eq!(
            samples.get(&AREA.min).map(String::as_str),
            Some("minecraft:plains")
        );
        assert_eq!(
            samples.get(&AREA.max).map(String::as_str),
            Some("minecraft:plains")
        );
        let mut native = valid.clone();
        let _ = native.child_tags.remove("status");
        native.put_string("Status", "minecraft:full".into());
        assert_eq!(read(&native)?, samples);
        for (name, invalid) in [
            ("DataVersion", Some(NbtTag::Int(5023))),
            ("DataVersion", Some(NbtTag::Long(i64::from(DATA_VERSION)))),
            ("DataVersion", None),
            ("xPos", Some(NbtTag::Int(0))),
            ("zPos", Some(NbtTag::Int(0))),
            (
                "status",
                Some(NbtTag::String("minecraft:noise_biomes".into())),
            ),
            ("status", None),
            ("Status", Some(NbtTag::String("minecraft:spawn".into()))),
        ] {
            let mut data = valid.clone();
            if let Some(value) = invalid {
                data.put(name, value);
            } else {
                let _ = data.child_tags.remove(name);
            }
            assert!(read(&data).is_err(), "{name}");
        }
        let missing = chunk(vec![NbtTag::Compound(section(0, None))]);
        assert!(read(&missing).is_err());
        let duplicate = chunk(vec![
            NbtTag::Compound(section(-1, None)),
            NbtTag::Compound(section(-1, None)),
        ]);
        assert!(read(&duplicate).is_err());
        let mut bad_y = section(-1, None);
        bad_y.put_int("Y", -1);
        assert!(read(&chunk(vec![NbtTag::Compound(bad_y)])).is_err());
        Ok(())
    }

    #[test]
    fn saved_cells_refuse_legacy_packing_and_unequal_coverage() -> Result<(), String> {
        // Real 64-cell one-bit packing is too short for 4096 stored cells.
        for packed in [vec![1], vec![0; 63], vec![0; 65]] {
            let data = chunk(vec![NbtTag::Compound(section(-1, Some(packed)))]);
            assert!(read(&data).is_err());
        }
        let mut missing = section(-1, None);
        let _ = missing.child_tags.remove("biomes");
        assert!(read(&chunk(vec![NbtTag::Compound(missing)])).is_err());
        let mut wrong_type = section(-1, None);
        wrong_type.put_int("biomes", 1);
        assert!(read(&chunk(vec![NbtTag::Compound(wrong_type)])).is_err());

        let reference = read(&chunk(vec![NbtTag::Compound(section(-1, None))]))?;
        let mut subject = reference.clone();
        let _ = subject.remove(&AREA.min);
        assert!(compare(&reference, &subject).is_err());
        subject.insert([0, 0, 0], "minecraft:plains".into());
        assert!(compare(&reference, &subject).is_err());
        assert!(compare(&Samples::new(), &Samples::new()).is_err());
        assert_eq!(sample_count(AREA)?, 4096);
        assert_eq!(
            sample_count(Area {
                min: [0, 0, 0],
                max: [255, 255, 0],
            })?,
            MAX_SAMPLES
        );
        assert!(
            sample_count(Area {
                min: [0, 0, 0],
                max: [256, 255, 0],
            })
            .is_err()
        );
        Ok(())
    }
}
