//! Explicit saved light nibbles from stopped, Full 26.3 or selected 26.4.1 Anvil chunks.
//! A missing array is not an observation of uniform darkness or skylight.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use pumpkin_nbt::{NbtCompound, tag::NbtTag};
use pumpkin_util::math::vector2::Vector2;

use crate::scenario::{Area, Position};

use super::{compound, decode_palette, read_region_chunk, validate_terrain_chunk};

#[derive(Clone, Copy)]
struct SavedLightVersion {
    minecraft: &'static str,
    data_version: i32,
}

const LEGACY: SavedLightVersion = SavedLightVersion {
    minecraft: "26.3",
    data_version: 5023,
};
const CURRENT: SavedLightVersion = SavedLightVersion {
    minecraft: "26.4.1",
    data_version: 5141,
};
const LIGHT_BYTES: usize = 2048;
const MAX_SAMPLES: usize = 65_536;

#[derive(Debug, PartialEq, Eq)]
struct LightSample {
    state: String,
    sky: u8,
    block: u8,
}

pub struct ChannelComparison {
    pub differences: usize,
    pub reference_range: [u8; 2],
    pub subject_range: [u8; 2],
}

impl ChannelComparison {
    const fn new() -> Self {
        Self {
            differences: 0,
            reference_range: [15, 0],
            subject_range: [15, 0],
        }
    }

    fn observe(&mut self, reference: u8, subject: u8) {
        self.differences += usize::from(reference != subject);
        self.reference_range[0] = self.reference_range[0].min(reference);
        self.reference_range[1] = self.reference_range[1].max(reference);
        self.subject_range[0] = self.subject_range[0].min(subject);
        self.subject_range[1] = self.subject_range[1].max(subject);
    }
}

pub struct LightDifference {
    pub position: Position,
    pub reference: [u8; 2],
    pub subject: [u8; 2],
}

pub struct LightComparison {
    pub samples: usize,
    pub sky: ChannelComparison,
    pub block: ChannelComparison,
    pub examples: Vec<LightDifference>,
}

pub fn compare_lights(
    reference: &Path,
    subject: &Path,
    area: Area,
    minecraft: &str,
) -> Result<LightComparison, String> {
    let version = match minecraft {
        "26.3" => LEGACY,
        "26.4.1" => CURRENT,
        _ => return Err("saved light comparison supports --minecraft 26.3 or 26.4.1".into()),
    };
    compare(
        &lights(reference, area, version)?,
        &lights(subject, area, version)?,
    )
}

fn compare(
    reference: &BTreeMap<Position, LightSample>,
    subject: &BTreeMap<Position, LightSample>,
) -> Result<LightComparison, String> {
    if reference.is_empty() || reference.len() != subject.len() {
        return Err("missing or unequal saved light sample coverage".into());
    }
    // First verify every voxel's actual stored block state, including air.
    // Geometry differences are not evidence of a propagation defect.
    for ((pos, a), (other, b)) in reference.iter().zip(subject) {
        if pos != other {
            return Err(format!(
                "saved light sample coverage differs at {pos:?} and {other:?}"
            ));
        }
        if a.state != b.state {
            return Err(format!(
                "geometry differs at {pos:?}: {} vs {}; light comparison is unverified",
                a.state, b.state
            ));
        }
    }
    let mut report = LightComparison {
        samples: reference.len(),
        sky: ChannelComparison::new(),
        block: ChannelComparison::new(),
        examples: Vec::new(),
    };
    for ((pos, a), (_, b)) in reference.iter().zip(subject) {
        report.sky.observe(a.sky, b.sky);
        report.block.observe(a.block, b.block);
        if (a.sky != b.sky || a.block != b.block) && report.examples.len() < 20 {
            report.examples.push(LightDifference {
                position: *pos,
                reference: [a.sky, a.block],
                subject: [b.sky, b.block],
            });
        }
    }
    Ok(report)
}

/// Every requested cell must have a stored state and both explicit light arrays.
/// Never recompute light, invent a default for a missing array, or write terrain.
fn lights(
    dir: &Path,
    area: Area,
    version: SavedLightVersion,
) -> Result<BTreeMap<Position, LightSample>, String> {
    let count = (0..3)
        .try_fold(1usize, |count, axis| {
            let length =
                usize::try_from(i64::from(area.max[axis]) - i64::from(area.min[axis]) + 1).ok()?;
            count
                .checked_mul(length)
                .filter(|n| (1..=MAX_SAMPLES).contains(n))
        })
        .ok_or("saved light comparison requires 1..=65536 samples")?;
    let mut samples = BTreeMap::new();
    let mut regions = BTreeMap::new();
    for (x, z) in area.chunks() {
        let data = read_region_chunk(dir, &mut regions, Vector2::new(x, z), true)?
            .ok_or_else(|| format!("missing saved terrain chunk {x} {z} in {}", dir.display()))?;
        collect_chunk(&data, &mut samples, area, x, z, version)
            .map_err(|error| format!("terrain chunk {x} {z} in {}: {error}", dir.display()))?;
    }
    if samples.len() != count {
        return Err(format!(
            "expected {count} explicit light samples, read {} in {}",
            samples.len(),
            dir.display()
        ));
    }
    Ok(samples)
}

fn collect_chunk(
    data: &NbtCompound,
    samples: &mut BTreeMap<Position, LightSample>,
    area: Area,
    x: i32,
    z: i32,
    version: SavedLightVersion,
) -> Result<(), String> {
    validate_terrain_chunk(data, x, z)?;
    let actual_version = data.get("DataVersion");
    if !matches!(actual_version, Some(NbtTag::Int(value)) if *value == version.data_version) {
        return Err(format!(
            "expected a {} chunk DataVersion",
            version.minecraft
        ));
    }
    if !matches!(data.get("isLightOn"), Some(NbtTag::Byte(1))) {
        return Err("chunk is not explicitly marked light-ready".into());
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
    samples: &mut BTreeMap<Position, LightSample>,
    area: Area,
    origin: Position,
) -> Result<(), String> {
    let sky = light_array(section, "SkyLight")?;
    let block = light_array(section, "BlockLight")?;
    let states = section
        .get_compound("block_states")
        .ok_or("missing explicit block state palette")?;
    let (names, indices) = decode_palette(states)?;
    for (index, id) in (&indices).into_iter().enumerate() {
        let pos = [
            origin[0] + (index & 15) as i32,
            origin[1] + (index >> 8) as i32,
            origin[2] + ((index >> 4) & 15) as i32,
        ];
        if area.contains(pos)
            && samples
                .insert(
                    pos,
                    LightSample {
                        state: names[id as usize].clone(),
                        sky: nibble(sky, index),
                        block: nibble(block, index),
                    },
                )
                .is_some()
        {
            return Err(format!("duplicate light sample at {pos:?}"));
        }
    }
    Ok(())
}

fn light_array<'a>(section: &'a NbtCompound, name: &str) -> Result<&'a [i8], String> {
    match section.get(name) {
        Some(NbtTag::ByteArray(data)) if data.len() == LIGHT_BYTES => Ok(data),
        None => Err(format!(
            "missing explicit {name} array; uniform value is unverified"
        )),
        _ => Err(format!("expected a {LIGHT_BYTES}-byte {name} array")),
    }
}

const fn nibble(bytes: &[i8], index: usize) -> u8 {
    (bytes[index >> 1] as u8 >> ((index & 1) * 4)) & 0x0f
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_nbt::Nbt;

    const AREA: Area = Area {
        min: [-16, -16, 16],
        max: [-15, -15, 17],
    };

    fn section(y: i8) -> NbtCompound {
        let mut section = NbtCompound::new();
        section.put_byte("Y", y);
        let mut states = NbtCompound::new();
        states.put_list("palette", vec![NbtTag::String("minecraft:air".into())]);
        section.put_compound("block_states", states);
        // Signed bytes exercise low/high nibble order and the y/z stride.
        let yz_byte = 136; // y=1, z=1, x=0/1
        let mut sky = vec![0; LIGHT_BYTES];
        sky[0] = 0xe3u8 as i8;
        sky[yz_byte] = 0xb4u8 as i8;
        section.put("SkyLight", NbtTag::ByteArray(sky.into_boxed_slice()));
        let mut block = vec![0; LIGHT_BYTES];
        block[0] = 0x21;
        block[yz_byte] = 0x75;
        section.put("BlockLight", NbtTag::ByteArray(block.into_boxed_slice()));
        section
    }

    fn chunk(sections: Vec<NbtTag>) -> NbtCompound {
        let mut data = NbtCompound::new();
        data.put_int("xPos", -1);
        data.put_int("zPos", 1);
        data.put_int("DataVersion", LEGACY.data_version);
        data.put_string("Status", "minecraft:full".into());
        data.put_bool("isLightOn", true);
        data.put_list("sections", sections);
        data
    }

    fn read(data: &NbtCompound) -> Result<BTreeMap<Position, LightSample>, String> {
        let mut samples = BTreeMap::new();
        collect_chunk(data, &mut samples, AREA, -1, 1, LEGACY)?;
        Ok(samples)
    }

    #[test]
    fn actual_fixture_requires_exact_native_or_java_system_chat_receipts() -> Result<(), String> {
        let fixture = crate::scenario::parse(include_str!(
            "../../../../tests/harness/saved-light-propagation.txt"
        ))?;
        let receipts: Vec<_> = fixture
            .steps
            .iter()
            .filter_map(|step| match &step.action {
                crate::scenario::Action::Expect(regex) => Some(regex),
                _ => None,
            })
            .collect();
        assert_eq!(receipts.len(), 2);
        for receipt in receipts {
            for line in [
                "Test passed",
                "[Server thread/INFO]: System chat: Test passed",
                "[17:23:59] [Server thread/INFO]: System chat: Test passed",
                "[17:23:59] [Server thread/INFO] [minecraft/MinecraftServer]: System chat: Test passed",
            ] {
                assert!(receipt.is_match(line), "{line}");
            }
            for line in [
                "Test failed",
                "System chat: Test passed",
                "unrelated]: System chat: Test passed",
                "[Server thread/INFO]: Test passed",
                "[Server thread/INFO]: System chat: Test passed. Count: 1",
                "Test passed unexpectedly",
                "before Test passed",
                "Test passed\nextra",
            ] {
                assert!(!receipt.is_match(line), "{line}");
            }
        }
        Ok(())
    }

    #[test]
    fn signed_coordinates_air_and_nibble_axes_are_explicit() -> Result<(), String> {
        let samples = read(&chunk(vec![NbtTag::Compound(section(-1))]))?;
        assert_eq!(samples.len(), 8);
        for (pos, sky, block) in [
            ([-16, -16, 16], 3, 1),
            ([-15, -16, 16], 14, 2),
            ([-16, -15, 17], 4, 5),
            ([-15, -15, 17], 11, 7),
        ] {
            let sample = samples.get(&pos).ok_or("missing test sample")?;
            assert_eq!(sample.state, "minecraft:air");
            assert_eq!((sample.sky, sample.block), (sky, block));
        }
        Ok(())
    }

    #[test]
    fn absent_wrong_type_and_wrong_size_arrays_never_become_zero() {
        for name in ["SkyLight", "BlockLight"] {
            for invalid in [
                None,
                Some(NbtTag::String("dark".into())),
                Some(NbtTag::ByteArray(
                    vec![0; LIGHT_BYTES - 1].into_boxed_slice(),
                )),
            ] {
                let mut bad = section(-1);
                if let Some(value) = invalid {
                    bad.put(name, value);
                } else {
                    let _ = bad.child_tags.remove(name);
                }
                let data = chunk(vec![NbtTag::Compound(bad)]);
                assert!(read(&data).is_err());
            }
        }
        let mut no_states = section(-1);
        let _ = no_states.child_tags.remove("block_states");
        assert!(read(&chunk(vec![NbtTag::Compound(no_states)])).is_err());
    }

    #[test]
    fn only_full_matching_light_ready_chunks_with_every_section_are_admitted() {
        for (name, invalid) in [
            ("xPos", Some(NbtTag::Int(0))),
            ("zPos", Some(NbtTag::Int(0))),
            ("Status", Some(NbtTag::String("minecraft:spawn".into()))),
            ("DataVersion", Some(NbtTag::Int(LEGACY.data_version - 1))),
            ("isLightOn", Some(NbtTag::Byte(0))),
            ("isLightOn", Some(NbtTag::Int(1))),
            ("isLightOn", None),
        ] {
            let mut data = chunk(vec![NbtTag::Compound(section(-1))]);
            if let Some(value) = invalid {
                data.put(name, value);
            } else {
                let _ = data.child_tags.remove(name);
            }
            assert!(read(&data).is_err());
        }
        let duplicate = chunk(vec![
            NbtTag::Compound(section(-1)),
            NbtTag::Compound(section(-1)),
        ]);
        assert!(read(&duplicate).is_err());
        assert!(read(&chunk(vec![NbtTag::Compound(section(0))])).is_err());
        let mut bad_y = section(-1);
        bad_y.put_int("Y", -1);
        assert!(read(&chunk(vec![NbtTag::Compound(bad_y)])).is_err());
    }

    #[test]
    fn geometry_and_coverage_precede_separate_channel_comparison() -> Result<(), String> {
        let data = chunk(vec![NbtTag::Compound(section(-1))]);
        let reference = read(&data)?;
        let mut subject = read(&data)?;
        let same = compare(&reference, &subject)?;
        assert_eq!(same.samples, 8);
        assert_eq!(same.sky.differences, 0);
        assert_eq!(same.block.differences, 0);
        assert_eq!(same.sky.reference_range, [0, 14]);
        assert_eq!(same.block.subject_range, [0, 7]);
        let pos = [-15, -16, 16];
        subject.get_mut(&pos).ok_or("test sample missing")?.sky = 12;
        let different = compare(&reference, &subject)?;
        assert_eq!(different.sky.differences, 1);
        assert_eq!(different.block.differences, 0);
        assert_eq!(different.examples.len(), 1);
        assert_eq!(different.examples[0].position, pos);
        assert_eq!(different.examples[0].reference, [14, 2]);
        assert_eq!(different.examples[0].subject, [12, 2]);
        subject.get_mut(&pos).ok_or("test sample missing")?.state = "minecraft:dirt".into();
        assert!(compare(&reference, &subject).is_err());
        let _ = subject.remove(&pos);
        assert!(compare(&reference, &subject).is_err());
        Ok(())
    }

    fn region_bytes(data: NbtCompound) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        // One uncompressed region record in the exact slot for (-1, 1).
        let payload = Nbt::new(String::new(), data).write_canonical();
        let sectors = (payload.len() + 5).div_ceil(4096);
        let mut bytes = vec![0; (2 + sectors) * 4096];
        let slot = (31 + 32) * 4;
        let location = (2u32 << 8) | u32::try_from(sectors)?;
        bytes[slot..slot + 4].copy_from_slice(&location.to_be_bytes());
        let length = u32::try_from(payload.len() + 1)?;
        bytes[8192..8196].copy_from_slice(&length.to_be_bytes());
        bytes[8196] = 3;
        bytes[8197..8197 + payload.len()].copy_from_slice(&payload);
        Ok(bytes)
    }

    #[test]
    fn actual_anvil_region_is_read_without_writes_and_bad_header_is_refused()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let region = dir.path().join("r.-1.0.mca");
        assert!(lights(dir.path(), AREA, LEGACY).is_err());
        assert!(!region.exists());

        let data = chunk(vec![NbtTag::Compound(section(-1))]);
        let mut bytes = region_bytes(data)?;
        std::fs::write(&region, &bytes)?;

        let samples = lights(dir.path(), AREA, LEGACY)?;
        assert_eq!(samples.len(), 8);
        assert_eq!(
            samples.get(&[-15, -16, 16]).map(|sample| sample.sky),
            Some(14)
        );
        assert_eq!(std::fs::read(&region)?, bytes);

        // Unrelated malformed header slot must refuse even a readable target.
        bytes[..4].copy_from_slice(&257u32.to_be_bytes());
        std::fs::write(&region, &bytes)?;
        assert!(lights(dir.path(), AREA, LEGACY).is_err());
        assert_eq!(std::fs::read(&region)?, bytes);
        Ok(())
    }

    #[test]
    fn explicit_current_version_is_required_on_both_saved_region_inputs()
    -> Result<(), Box<dyn std::error::Error>> {
        let reference = tempfile::tempdir()?;
        let subject = tempfile::tempdir()?;
        let reference_file = reference.path().join("r.-1.0.mca");
        let subject_file = subject.path().join("r.-1.0.mca");
        let run = |options: &[&str]| {
            let mut args = vec![
                "compare-lights".to_owned(),
                reference.path().to_string_lossy().into_owned(),
                subject.path().to_string_lossy().into_owned(),
                "-16".into(),
                "-16".into(),
                "16".into(),
                "-15".into(),
                "-15".into(),
                "17".into(),
            ];
            args.extend(options.iter().map(|option| (*option).to_owned()));
            crate::cli(&args)
        };

        let legacy = region_bytes(chunk(vec![NbtTag::Compound(section(-1))]))?;
        std::fs::write(&reference_file, &legacy)?;
        std::fs::write(&subject_file, &legacy)?;
        assert_eq!(run(&[])?, 0);
        assert_eq!(run(&["--minecraft", "26.3"])?, 0);
        assert!(run(&["--minecraft", "26.4.1"]).is_err());

        // Both current status spellings are known, but the data version
        // must agree across both inputs. Use each writer's palette form.
        let mut current_reference = chunk(vec![NbtTag::Compound(section(-1))]);
        current_reference.put_int("DataVersion", CURRENT.data_version);
        let _ = current_reference.child_tags.remove("Status");
        current_reference.put_string("status", "minecraft:full".into());
        let current_reference = region_bytes(current_reference)?;

        let mut native_section = section(-1);
        let mut palette_entry = NbtCompound::new();
        palette_entry.put_string("Name", "minecraft:air".into());
        let mut states = NbtCompound::new();
        states.put_list("palette", vec![NbtTag::Compound(palette_entry)]);
        native_section.put_compound("block_states", states);
        let mut current_subject = chunk(vec![NbtTag::Compound(native_section)]);
        current_subject.put_int("DataVersion", CURRENT.data_version);
        let current_subject = region_bytes(current_subject)?;

        std::fs::write(&reference_file, &current_reference)?;
        assert!(run(&[]).is_err());
        assert!(run(&["--minecraft", "26.4.1"]).is_err());
        std::fs::write(&subject_file, &current_subject)?;
        assert_eq!(run(&["--minecraft", "26.4.1"])?, 0);
        assert!(run(&[]).is_err());
        assert!(run(&["--minecraft", "26.3"]).is_err());
        assert!(run(&["--minecraft", "26.4"]).is_err());
        assert!(run(&["--minecraft"]).is_err());
        assert!(run(&["--minecraft", "26.4.1", "--minecraft", "26.4.1"]).is_err());
        assert_eq!(std::fs::read(&reference_file)?, current_reference);
        assert_eq!(std::fs::read(&subject_file)?, current_subject);
        Ok(())
    }

    #[test]
    fn selected_current_version_never_defaults_missing_or_invalid_light() {
        let read_current = |data: &NbtCompound| {
            let mut samples = BTreeMap::new();
            collect_chunk(data, &mut samples, AREA, -1, 1, CURRENT)
        };
        let mut section_without_sky = section(-1);
        let _ = section_without_sky.child_tags.remove("SkyLight");
        let current_chunk = |section| {
            let mut data = chunk(vec![NbtTag::Compound(section)]);
            data.put_int("DataVersion", CURRENT.data_version);
            data
        };
        assert!(read_current(&current_chunk(section(-1))).is_ok());
        assert!(read_current(&current_chunk(section_without_sky)).is_err());

        let mut partial = current_chunk(section(-1));
        partial.put_string("status", "minecraft:light".into());
        assert!(read_current(&partial).is_err());

        let mut not_ready = current_chunk(section(-1));
        not_ready.put_bool("isLightOn", false);
        assert!(read_current(&not_ready).is_err());

        let mut wrong_type = current_chunk(section(-1));
        wrong_type.put("DataVersion", NbtTag::Long(i64::from(CURRENT.data_version)));
        assert!(read_current(&wrong_type).is_err());
    }
}
