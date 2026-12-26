use super::*;
use pumpkin_nbt::Nbt;
use std::fmt::Write as _;

const COORD: [i32; 2] = [-1, 1];
const BLOCK_INDEX: usize = 256 + 16 + 2; // local y=1, z=1, x=2
const BIOME_INDEX: usize = 16 + 4 + 2; // quart y=1, z=1, x=2

fn named(name: &str) -> NbtTag {
    NbtTag::String(name.into())
}

fn state(name: &str, properties: &[(&str, &str)]) -> NbtTag {
    let mut tag = NbtCompound::new();
    tag.put_string("Name", name.into());
    let mut values = NbtCompound::new();
    for &(key, value) in properties {
        values.put_string(key, value.into());
    }
    tag.put_compound("Properties", values);
    NbtTag::Compound(tag)
}

fn palette(names: Vec<NbtTag>, data: Option<Vec<i64>>) -> NbtCompound {
    let mut tag = NbtCompound::new();
    tag.put_list("palette", names);
    if let Some(data) = data {
        tag.put("data", NbtTag::LongArray(data));
    }
    tag
}

fn uniform(field: &str, name: &str, section: &mut NbtCompound) {
    section.put_compound(field, palette(vec![named(name)], None));
}

fn section(y: i8) -> NbtCompound {
    let mut tag = NbtCompound::new();
    tag.put_byte("Y", y);
    uniform("block_states", "minecraft:air", &mut tag);
    uniform("biomes", "minecraft:plains", &mut tag);
    tag
}

fn mixed(reverse: bool, axis: &str, selected_biome: &str) -> NbtCompound {
    let mut section = section(MIN_SECTION);
    let log = if !reverse && axis == "y" {
        named("minecraft:oak_log")
    } else {
        state("oak_log", &[("axis", axis)])
    };
    let mut blocks = vec![named("minecraft:air"), log];
    let mut biomes = vec![named("minecraft:plains"), named(selected_biome)];
    let mut packed_blocks = vec![0i64; 256];
    let mut packed_biomes = vec![0i64; 1];
    if reverse {
        blocks.reverse();
        biomes.reverse();
        packed_blocks.fill(0x1111_1111_1111_1111);
        packed_biomes[0] = -1;
    }
    // Four bits per block, one bit per biome. Invert exactly the same cells
    // when the two palette entries are reversed.
    packed_blocks[BLOCK_INDEX / 16] ^= 1 << ((BLOCK_INDEX % 16) * 4);
    packed_biomes[0] ^= 1 << BIOME_INDEX;
    section.put_compound("block_states", palette(blocks, Some(packed_blocks)));
    section.put_compound("biomes", palette(biomes, Some(packed_biomes)));
    section
}

fn chunk(sections: Vec<NbtTag>) -> NbtCompound {
    let mut data = NbtCompound::new();
    data.put_int("xPos", COORD[0]);
    data.put_int("zPos", COORD[1]);
    data.put_int("yPos", -4);
    data.put_int("DataVersion", DATA_VERSION);
    data.put_string("Status", "minecraft:full".into());
    data.put_list("sections", sections);
    data
}

fn full_sections() -> Vec<NbtTag> {
    (MIN_SECTION..=MAX_SECTION)
        .map(|y| NbtTag::Compound(section(y)))
        .collect()
}

fn fixture(reverse: bool, axis: &str, biome: &str) -> NbtCompound {
    let mut sections = full_sections();
    sections[0] = NbtTag::Compound(mixed(reverse, axis, biome));
    if reverse {
        sections.reverse();
    }
    chunk(sections)
}

fn reference_hash(values: &[&str]) -> String {
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(format!("[{}]", values.join(","))) {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

#[test]
fn exact_dense_json_order_is_independent_of_palette_and_section_order() -> Result<(), String> {
    let first = digest_chunk(&fixture(false, "y", "minecraft:desert"), COORD)?;
    let second = digest_chunk(&fixture(true, "y", "desert"), COORD)?;
    assert_eq!(first, second);
    // Independent compact JSON preimages: y/z/x fastest and no omitted air
    // or biome cells. The changed index is calculated outside the reader.
    let mut states = vec![r#"["minecraft:air",[]]"#; 98_304];
    states[BLOCK_INDEX] = r#"["minecraft:oak_log",[["axis","y"]]]"#;
    let mut biomes = vec![r#""minecraft:plains""#; 1536];
    biomes[BIOME_INDEX] = r#""minecraft:desert""#;
    assert_eq!(first.blocks_sha256, reference_hash(&states));
    assert_eq!(first.biomes_sha256, reference_hash(&biomes));

    let changed_block = digest_chunk(&fixture(false, "x", "minecraft:desert"), COORD)?;
    assert_ne!(first.blocks_sha256, changed_block.blocks_sha256);
    assert_eq!(first.biomes_sha256, changed_block.biomes_sha256);
    let changed_biome = digest_chunk(&fixture(false, "y", "minecraft:forest"), COORD)?;
    assert_eq!(first.blocks_sha256, changed_biome.blocks_sha256);
    assert_ne!(first.biomes_sha256, changed_biome.biomes_sha256);
    Ok(())
}

#[test]
fn exact_stock_state_shape_and_full_property_map() -> Result<(), String> {
    let properties = [
        ("waterlogged", "false"),
        ("shape", "straight"),
        ("half", "bottom"),
        ("facing", "north"),
    ];
    let expected = r#"["minecraft:oak_stairs",[["facing","north"],["half","bottom"],["shape","straight"],["waterlogged","false"]]]"#;
    assert_eq!(
        block_json(&state("minecraft:oak_stairs", &properties))?,
        expected
    );
    let mut reversed = properties;
    reversed.reverse();
    let mut variant = NbtCompound::new();
    variant.put_string("id", "oak_stairs".into());
    let mut map = NbtCompound::new();
    for (key, value) in reversed {
        map.put_string(key, value.into());
    }
    variant.put_compound("properties", map);
    assert_eq!(block_json(&NbtTag::Compound(variant.clone()))?, expected);
    variant.put_string("Name", "minecraft:oak_stairs".into());
    assert!(block_json(&NbtTag::Compound(variant)).is_err());
    for invalid in [
        named("other:air"),
        named("minecraft:not_a_block"),
        state("oak_stairs", &[("facing", "north")]),
        state("oak_log", &[("axis", "w")]),
        state("oak_log", &[("facing", "east")]),
    ] {
        assert!(block_json(&invalid).is_err());
    }
    let mut invalid_type = NbtCompound::new();
    invalid_type.put_string("Name", "minecraft:oak_log".into());
    let mut values = NbtCompound::new();
    values.put_int("axis", 1);
    invalid_type.put_compound("Properties", values);
    assert!(block_json(&NbtTag::Compound(invalid_type)).is_err());
    assert!(biome_json(&named("minecraft:not_a_biome")).is_err());
    assert!(biome_json(&named("other:plains")).is_err());
    assert!(biome_json(&NbtTag::Int(1)).is_err());
    Ok(())
}

#[test]
fn missing_duplicate_and_out_of_range_geometry_refused() -> Result<(), String> {
    let mut sections = full_sections();
    let _ = sections.pop();
    assert!(digest_chunk(&chunk(sections), COORD).is_err());

    let mut duplicate = full_sections();
    duplicate.push(NbtTag::Compound(section(MIN_SECTION)));
    assert!(digest_chunk(&chunk(duplicate), COORD).is_err());

    let mut edges = full_sections();
    for y in [MIN_SECTION - 1, MAX_SECTION + 1] {
        let mut edge = NbtCompound::new();
        edge.put_byte("Y", y);
        edges.push(NbtTag::Compound(edge));
    }
    assert_eq!(
        digest_chunk(&chunk(edges), COORD)?,
        digest_chunk(&chunk(full_sections()), COORD)?
    );
    let mut outside = full_sections();
    outside.push(NbtTag::Compound(section(MAX_SECTION + 1)));
    assert!(digest_chunk(&chunk(outside), COORD).is_err());

    let mut wrong_y = full_sections();
    let mut section = section(MIN_SECTION);
    section.put_int("Y", i32::from(MIN_SECTION));
    wrong_y[0] = NbtTag::Compound(section);
    assert!(digest_chunk(&chunk(wrong_y), COORD).is_err());

    for field in ["xPos", "zPos", "yPos", "DataVersion", "Status"] {
        let mut wrong = chunk(full_sections());
        let _ = wrong.child_tags.remove(field);
        assert!(digest_chunk(&wrong, COORD).is_err());
    }
    for (field, tag) in [
        ("xPos", NbtTag::Int(0)),
        ("yPos", NbtTag::Int(-3)),
        ("DataVersion", NbtTag::Int(DATA_VERSION - 1)),
        ("Status", named("minecraft:features")),
    ] {
        let mut wrong = chunk(full_sections());
        wrong.put(field, tag);
        assert!(digest_chunk(&wrong, COORD).is_err());
    }
    Ok(())
}

#[test]
fn missing_or_invalid_palettes_never_become_uniform_defaults() {
    for field in ["block_states", "biomes"] {
        let mut sections = full_sections();
        let mut bad = section(MIN_SECTION);
        let _ = bad.child_tags.remove(field);
        sections[0] = NbtTag::Compound(bad);
        assert!(digest_chunk(&chunk(sections), COORD).is_err());

        let cases = if field == "block_states" {
            // Invalid index 2 in a two-entry block palette, short and absent data.
            let mut packed = vec![0; 256];
            packed[0] = 2;
            vec![Some(vec![0]), None, Some(packed)]
        } else {
            // Wrong packed length or absent data for a two-entry biome palette.
            vec![Some(vec![0; 2]), None]
        };
        for invalid in cases {
            let mut bad = section(MIN_SECTION);
            let names = if field == "block_states" {
                ["minecraft:air", "minecraft:stone"]
            } else {
                ["minecraft:plains", "minecraft:desert"]
            };
            bad.put_compound(
                field,
                palette(names.into_iter().map(named).collect(), invalid),
            );
            let mut sections = full_sections();
            sections[0] = NbtTag::Compound(bad);
            assert!(digest_chunk(&chunk(sections), COORD).is_err());
        }
        let mut sections = full_sections();
        let mut bad = section(MIN_SECTION);
        let name = if field == "block_states" {
            "minecraft:air"
        } else {
            "minecraft:plains"
        };
        bad.put_compound(field, palette(vec![named(name)], Some(vec![1])));
        sections[0] = NbtTag::Compound(bad);
        assert!(digest_chunk(&chunk(sections), COORD).is_err());
    }
    let mut bad = section(MIN_SECTION);
    // Three biomes require two bits per quart; index three is invalid.
    bad.put_compound(
        "biomes",
        palette(
            ["minecraft:plains", "minecraft:desert", "minecraft:forest"]
                .into_iter()
                .map(named)
                .collect(),
            Some(vec![3, 0]),
        ),
    );
    let mut sections = full_sections();
    sections[0] = NbtTag::Compound(bad);
    assert!(digest_chunk(&chunk(sections), COORD).is_err());
}

fn region_bytes(data: NbtCompound, timestamp: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let payload = Nbt::new(String::new(), data).write_canonical();
    let sectors = (payload.len() + 5).div_ceil(4096);
    let mut bytes = vec![0; (2 + sectors) * 4096];
    // Storage slot for chunk (-1, 1) in region (-1, 0).
    let slot = (31 + 32) * 4;
    let location = (2u32 << 8) | u32::try_from(sectors)?;
    bytes[slot..slot + 4].copy_from_slice(&location.to_be_bytes());
    bytes[4096 + slot..4096 + slot + 4].copy_from_slice(&timestamp.to_be_bytes());
    let length = u32::try_from(payload.len() + 1)?;
    bytes[8192..8196].copy_from_slice(&length.to_be_bytes());
    bytes[8196] = 3; // uncompressed canonical NBT
    bytes[8197..8197 + payload.len()].copy_from_slice(&payload);
    Ok(bytes)
}

#[test]
fn real_anvil_slots_read_without_writes_not_timestamp_or_palette_hashes()
-> Result<(), Box<dyn std::error::Error>> {
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let a = first.path().join("r.-1.0.mca");
    let b = second.path().join("r.-1.0.mca");
    assert!(canonical_terrain(first.path(), -12345, &[COORD]).is_err());
    assert!(!a.exists());
    let bytes_a = region_bytes(fixture(false, "y", "desert"), 123)?;
    let bytes_b = region_bytes(fixture(true, "y", "desert"), 987)?;
    assert_ne!(bytes_a, bytes_b);
    std::fs::write(&a, &bytes_a)?;
    std::fs::write(&b, &bytes_b)?;
    let report = canonical_terrain(first.path(), -12345, &[COORD])?;
    assert_eq!(report, canonical_terrain(second.path(), -12345, &[COORD])?);
    assert_eq!(report.selection.seed, -12345);
    assert_eq!(report.selection.chunks, [COORD]);
    assert_eq!(report.format, FORMAT);
    assert!(canonical_terrain(first.path(), -12345, &[COORD, [-1, 2]]).is_err());
    assert_eq!(std::fs::read(&a)?, bytes_a);
    assert_eq!(std::fs::read(&b)?, bytes_b);

    let mut bad_header = bytes_b;
    bad_header[..4].copy_from_slice(&257u32.to_be_bytes());
    std::fs::write(&b, &bad_header)?;
    assert!(canonical_terrain(second.path(), -12345, &[COORD]).is_err());
    assert_eq!(std::fs::read(&b)?, bad_header);
    Ok(())
}

#[test]
fn selection_is_bounded_sorted_unique_and_not_an_area_guess() {
    assert!(validate_selection(&[[-1, 0], [-1, 1], [0, 0]]).is_ok());
    assert!(validate_selection(&[]).is_err());
    assert!(validate_selection(&[COORD, COORD]).is_err());
    assert!(validate_selection(&[[0, 0], COORD]).is_err());
    assert!(validate_selection(&[[i32::MIN, 0]]).is_err());
    let too_many: Vec<_> = (0..=MAX_CHUNKS as i32).map(|x| [x, 0]).collect();
    assert!(validate_selection(&too_many).is_err());
}
