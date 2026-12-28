use super::*;
use pumpkin_data::Block;

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

// The optimized writer encoded sample_chunk(4) with the 26.4.1 data
// version (5141), slot 0 and timestamp 42. The saved NBT stays byte-exact.
// Workspace tests also enable the dev-pack legacy writer (codec 3).
// Decode the actual captured optimized vector in either feature mode.
const CAPTURED_OPTIMIZED_GROUP: [u8; 181] = [
    0x00, 0x00, 0x00, 0x7f, 0x00, 0x00, 0x00, 0x6b, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x7f, 0x15, 0x03, 0x00, 0x32, 0x06, 0x15,
    0x1d, 0x90, 0x37, 0x01, 0x30, 0x90, 0x15, 0x44, 0xb3, 0xc9, 0x80, 0xb2, 0x48, 0xec, 0xfd, 0x5b,
    0xa3, 0xb0, 0xf6, 0x9c, 0x60, 0x19, 0x69, 0x19, 0x6d, 0x24, 0x57, 0x4a, 0xc9, 0xf7, 0x97, 0xfd,
    0xd3, 0x57, 0xd9, 0x47, 0x7d, 0x15, 0x6e, 0x98, 0xee, 0x39, 0xc6, 0xac, 0xfd, 0x50, 0x5f, 0x89,
    0x0c, 0xe3, 0xf2, 0x35, 0x0e, 0x31, 0xa0, 0xb2, 0x48, 0xf7, 0x9c, 0x86, 0xcd, 0x92, 0x60, 0x12,
    0x6e, 0x8b, 0x1a, 0x10, 0x40, 0xf4, 0xbe, 0x62, 0x35, 0xa4, 0xe9, 0x50, 0x1f, 0x8a, 0xc3, 0x3f,
    0x10, 0x7c, 0x13, 0xdf, 0x04, 0x00, 0x05, 0x06, 0x04, 0x39, 0xb9, 0x64, 0x90, 0xdd, 0x2f, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x99, 0x58, 0x39, 0x20,
    0x00, 0x00, 0x00, 0x00, 0x00,
];
const CAPTURED_OPTIMIZED_ENTITY_HEX: &str = concat!(
    "0a08000269640019726566696e656473746f726167653a636f6e74726f6c6c657203000179000000",
    "6404000673746f72656400000000000000230300017a00000401030001780000040100",
);

fn captured_optimized_region(region: Vector2<i32>) -> TestResult<Vec<u8>> {
    assert_eq!(
        hex_bytes(&Sha256::digest(CAPTURED_OPTIMIZED_GROUP)),
        "ed4ef904e11a947d4fe38841f15d391d12d810b3df92fe506beee5dcdfd85834"
    );
    let group_shift = 3;
    let mut index = pump_v2::V3RegionIndex {
        region_x: region.x,
        region_z: region.y,
        group_shift,
        presence: [0; PRESENCE_BYTES_V3],
        groups: vec![pump_v2::V3GroupEntry::default(); pump_v2::v3_group_count(group_shift)],
    };
    index.set_slot(0, true);
    let gid = pump_v2::v3_group_id(0, group_shift);
    let offset = u64::try_from(
        HEADER_BYTES_V3 + PRESENCE_BYTES_V3 + index.groups.len() * GROUP_ENTRY_BYTES_V3,
    )?;
    index.groups[gid] = pump_v2::V3GroupEntry {
        offset,
        compressed_len: u32::try_from(CAPTURED_OPTIMIZED_GROUP.len())?,
        chunk_count: 1,
        codec: 4,
        checksum: 0x516c_f1ea_e7b9_540e,
    };
    let mut original = pump_v2::encode_v3_header_and_index(&index);
    original.extend_from_slice(&CAPTURED_OPTIMIZED_GROUP);
    assert_eq!(
        hex_bytes(&Sha256::digest(&original)),
        "4108338b4caa7798ed805d8a32556703b5e71c4990ed8c6ea85daf9d76f76037"
    );
    Ok(original)
}

fn put_state(bytes: &mut Vec<u8>, raw: u32, wide: bool) -> Result<(), std::num::TryFromIntError> {
    if wide {
        bytes.extend_from_slice(&raw.to_be_bytes());
    } else {
        bytes.extend_from_slice(&u16::try_from(raw)?.to_be_bytes());
    }
    Ok(())
}

fn palette(mode: u8, first: u32, second: u32, flat: usize) -> TestResult<Vec<u8>> {
    let mut bytes = vec![mode];
    let wide = mode >= 3;
    match mode {
        0 | 3 => put_state(&mut bytes, first, wide)?,
        1 | 4 => {
            bytes.extend_from_slice(&2u16.to_be_bytes());
            for (raw, count) in [(first, 4095u16), (second, 1)] {
                put_state(&mut bytes, raw, wide)?;
                bytes.extend_from_slice(&count.to_be_bytes());
            }
            let mut indices = [0u8; 4096];
            indices[flat] = 1;
            bytes.extend_from_slice(&indices);
        }
        2 | 5 => {
            for i in 0..4096 {
                put_state(&mut bytes, if i == flat { second } else { first }, wide)?;
            }
        }
        _ => return Err("unsupported test palette mode".into()),
    }
    Ok(bytes)
}

#[test]
fn copied_pchk_raw_palette_reads_all_six_modes_and_refuses_bad_index() -> TestResult<()> {
    let first = Block::GRASS_BLOCK.default_state.id.as_u32();
    let flat = (4 * 16 + 1) * 16 + 1;
    for mode in 0..=5 {
        let second = if mode >= 3 { 100_000 } else { 65_000 };
        let bytes = palette(mode, first, second, flat)?;
        let mut cursor = SavedCursor(&bytes);
        let read = RawBlockPalette::read(&mut cursor)?;
        assert_eq!(read.at(0)?, first);
        assert_eq!(
            read.at(flat)?,
            if mode == 0 || mode == 3 {
                first
            } else {
                second
            }
        );
        assert!(cursor.0.is_empty());
    }
    let mut bad = palette(4, first, 100_000, flat)?;
    let last = bad.len() - 1;
    bad[last] = 2;
    assert!(RawBlockPalette::read(&mut SavedCursor(&bad)).is_err());
    Ok(())
}

fn sample_chunk(mode: u8) -> TestResult<(Vec<u8>, Vec<u8>)> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&PUMP_CHUNK_MAGIC);
    bytes.push(1);
    for value in [WORLD_DATA_VERSION, 64, 64, 96i32] {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes.extend_from_slice(&[9, 0]); // full, no optional heightmaps/tail NBT
    bytes.extend_from_slice(&0u64.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    let first = Block::GRASS_BLOCK.default_state.id.as_u32();
    // Both dense and indexed wide preserve the original custom numeric ID.
    bytes.extend_from_slice(&palette(mode, first, 100_000, (4 * 16 + 1) * 16 + 1)?);
    bytes.extend_from_slice(&[0, 0, 0]); // homogeneous biome, no light arrays
    bytes.extend_from_slice(&0u32.to_be_bytes()); // no block ticks
    bytes.extend_from_slice(&0u32.to_be_bytes()); // no fluid ticks
    bytes.extend_from_slice(&1u32.to_be_bytes());
    let mut nbt = NbtCompound::new();
    nbt.put_string("id", "refinedstorage:controller".to_owned());
    nbt.put_int("x", 1025);
    nbt.put_int("y", 100);
    nbt.put_int("z", 1025);
    nbt.put_long("stored", 35);
    let entity = Nbt::new(String::new(), nbt).write_unnamed();
    bytes.extend_from_slice(&u32::try_from(entity.len())?.to_be_bytes());
    bytes.extend_from_slice(&entity);
    Ok((bytes, entity.to_vec()))
}

/// Old row-major exact-reader semantics retained only as a regression oracle.
fn reference_metrics<R: RegionFile>(
    region: &R,
    region_pos: Vector2<i32>,
    kind: &'static str,
) -> Result<WorldMetrics, String> {
    let mut metrics = WorldMetrics::default();
    for index in 0..CHUNK_COUNT {
        if let Some(raw) = region
            .read_chunk_exact(index)
            .map_err(|error| error.to_string())?
        {
            let bytes = R::decode_chunk(raw).map_err(|error| error.to_string())?;
            inspect_decoded_record(index, region_pos, kind, bytes.as_ref(), &mut metrics)?;
        }
    }
    Ok(metrics)
}

fn metrics_chunk_position(region: Vector2<i32>, index: usize) -> Vector2<i32> {
    Vector2::new(
        region.x * REGION_SIZE as i32 + (index % REGION_SIZE) as i32,
        region.y * REGION_SIZE as i32 + (index / REGION_SIZE) as i32,
    )
}

fn metrics_pchk(region: Vector2<i32>, index: usize) -> TestResult<Vec<u8>> {
    let pos = metrics_chunk_position(region, index);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&PUMP_CHUNK_MAGIC);
    bytes.push(1);
    for value in [WORLD_DATA_VERSION, pos.x, pos.y, 96i32] {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes.extend_from_slice(&[9, 0]);
    bytes.extend_from_slice(&0u64.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    // Dense wide mode deliberately forces the real group fallback codec.
    // Unlike the independent copy-observer fixture, use only known states.
    bytes.extend_from_slice(&palette(
        5,
        Block::GRASS_BLOCK.default_state.id.as_u32(),
        Block::STONE.default_state.id.as_u32(),
        (4 * 16 + 1) * 16 + 1,
    )?);
    bytes.extend_from_slice(&[0, 0, 0]);
    // No block ticks, fluid ticks or block entities.
    bytes.extend_from_slice(&[0; 12]);
    Ok(bytes)
}

#[test]
fn world_metrics_streamed_exact_region_matches_previous_reader() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("r.2.2.pump");
    let region = Vector2::new(2, 2);
    let slots = [0, 1, 8, 1023];
    let mut pump = PumpFile::open_v2(&path, region)?;
    for index in slots {
        let bytes = metrics_pchk(region, index)?;
        let bytes = if index == 8 {
            ChunkData::internal_from_pump_bytes(&bytes, metrics_chunk_position(region, index))?
                .internal_to_bytes()
        } else {
            bytes.into()
        };
        pump.stage_chunk(index, PumpFile::encode_chunk(bytes, &())?);
    }
    pump.flush(true)?;
    drop(pump);
    let original = fs::read(&path)?;
    let mut file = fs::File::open(&path)?;
    let length = file.metadata()?.len();
    let index = read_pump_v3_index(&mut file, length, region)?;
    for slot in slots {
        assert_eq!(
            index.groups[pump_v2::v3_group_id(slot, index.group_shift)].codec,
            3
        );
    }
    drop(file);
    for kind in ["chunks", "entities", "poi"] {
        let expected = reference_metrics(&PumpFile::open(&path, region)?, region, kind)?;
        let mut actual = WorldMetrics::default();
        inspect_records(PumpFile::open(&path, region), region, kind, &mut actual)?;
        assert_eq!(actual.region_records, expected.region_records);
        assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
        assert_eq!(actual.region_records.get(kind), Some(&4));
        assert!(!actual.nbt_bytes_by_kind.is_empty());
    }
    assert_eq!(fs::read(&path)?, original);

    // Corrupt one real, populated group. Omitted callbacks must be an
    // error, not four fewer records or an incomplete successful summary.
    let mut damaged = original;
    let first_group = pump_v2::v3_group_id(0, index.group_shift);
    let offset = usize::try_from(index.groups[first_group].offset)?;
    damaged[offset] ^= 1;
    fs::write(&path, &damaged)?;
    let expected = reference_metrics(&PumpFile::open(&path, region)?, region, "chunks")
        .err()
        .ok_or("old reader accepted corrupted group")?;
    let mut actual = WorldMetrics::default();
    assert_eq!(
        inspect_records(PumpFile::open(&path, region), region, "chunks", &mut actual),
        Err(expected)
    );
    assert_eq!(fs::read(&path)?, damaged);
    Ok(())
}

#[test]
fn world_metrics_streamed_optimized_group_matches_exact_bytes() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("r.2.2.pump");
    let region = Vector2::new(2, 2);
    let original = captured_optimized_region(region)?;
    fs::write(&path, &original)?;
    // The captured codec-4 vector has a raw custom state deliberately
    // unknown to this unit process. Non-terrain records count decoded bytes
    // without normalizing them, exactly as the existing metric does.
    let expected = reference_metrics(&PumpFile::open(&path, region)?, region, "entities")?;
    let mut actual = WorldMetrics::default();
    inspect_records(
        PumpFile::open(&path, region),
        region,
        "entities",
        &mut actual,
    )?;
    assert_eq!(actual.region_records, expected.region_records);
    assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
    assert_eq!(actual.region_records.get("entities"), Some(&1));
    assert!(
        actual
            .nbt_bytes_by_kind
            .get("entities")
            .is_some_and(|count| *count > 0)
    );
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

fn check_default_region_visitor<R: RegionFile>(
    path: &Path,
    region: Vector2<i32>,
    config: &R::Config,
) -> TestResult<()> {
    let mut file = R::open(path, region)?;
    for index in [2, 1000] {
        let mut root = NbtCompound::new();
        root.put_int("DataVersion", WORLD_DATA_VERSION);
        root.put_int("xPos", metrics_chunk_position(region, index).x);
        root.put_int("zPos", metrics_chunk_position(region, index).y);
        let bytes = Nbt::new(String::new(), root).write();
        file.stage_chunk(index, R::encode_chunk(bytes, config)?);
    }
    file.flush(true)?;
    drop(file);
    let original = fs::read(path)?;
    for kind in ["chunks", "entities", "poi"] {
        let expected = reference_metrics(&R::open(path, region)?, region, kind)?;
        let mut actual = WorldMetrics::default();
        inspect_records(R::open(path, region), region, kind, &mut actual)?;
        assert_eq!(actual.region_records, expected.region_records);
        assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);
        assert_eq!(actual.region_records.get(kind), Some(&2));
    }
    assert_eq!(fs::read(path)?, original);
    Ok(())
}

#[test]
fn world_metrics_default_visitors_preserve_anvil_and_linear() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let region = Vector2::new(2, 2);
    check_default_region_visitor::<AnvilRegion>(
        &dir.path().join(AnvilRegion::file_name(region)),
        region,
        &<AnvilRegion as RegionFile>::Config::default(),
    )?;
    check_default_region_visitor::<LinearV2File>(
        &dir.path().join(LinearV2File::file_name(region)),
        region,
        &(),
    )?;
    Ok(())
}

#[test]
fn world_metrics_rejects_nonlist_sections_without_changing_valid_counts() -> TestResult<()> {
    let region = Vector2::new(2, 2);
    let mut base = NbtCompound::new();
    base.put_int("DataVersion", WORLD_DATA_VERSION);
    base.put_int("xPos", metrics_chunk_position(region, 0).x);
    base.put_int("zPos", metrics_chunk_position(region, 0).y);
    let observe = |root: NbtCompound| -> Result<WorldMetrics, String> {
        let bytes = Nbt::new(String::new(), root).write();
        let mut metrics = WorldMetrics::default();
        inspect_decoded_record(0, region, "chunks", bytes.as_ref(), &mut metrics)?;
        Ok(metrics)
    };

    let absent = observe(base.clone())?;
    let mut empty = base.clone();
    empty.put_list("sections", Vec::new());
    let empty = observe(empty)?;
    assert_eq!(absent.region_records, empty.region_records);
    assert_eq!(absent.region_records.get("chunks"), Some(&1));
    assert_eq!(absent.nbt_bytes_by_kind, empty.nbt_bytes_by_kind);

    let mut root = base.clone();
    let mut block_states = NbtCompound::new();
    let mut entry = NbtCompound::new();
    entry.put_string("id", "minecraft:stone".to_owned());
    block_states.put_list("palette", vec![NbtTag::Compound(entry)]);
    let mut section = NbtCompound::new();
    section.put("block_states", NbtTag::Compound(block_states.clone()));
    root.put_list("sections", vec![NbtTag::Compound(section)]);
    let actual = observe(root)?;
    let mut expected = absent;
    count_tag(
        "block_states",
        NbtTag::Compound(block_states),
        &mut expected,
    )?;
    assert_eq!(actual.region_records, expected.region_records);
    assert_eq!(actual.nbt_bytes_by_kind, expected.nbt_bytes_by_kind);

    for malformed in [NbtTag::Int(1), NbtTag::Compound(NbtCompound::new())] {
        let mut root = base.clone();
        root.put("sections", malformed);
        assert_eq!(
            observe(root).err().as_deref(),
            Some("invalid chunk sections: expected a list")
        );
    }
    let mut root = base;
    root.put_list("sections", vec![NbtTag::Int(1)]);
    assert_eq!(
        observe(root).err().as_deref(),
        Some("invalid chunk section")
    );
    Ok(())
}

#[test]
fn world_metrics_visit_refuses_missing_duplicate_invalid_and_trailing() {
    let mut scan = ExactRegionScan::new();
    for index in (0..CHUNK_COUNT).rev() {
        if index != 3 {
            scan.observe(index, || {
                if index == 7 {
                    Err("later parse error".into())
                } else {
                    Ok(())
                }
            });
        }
    }
    let mut diagnosed = None;
    assert_eq!(
        scan.finish(|index| {
            diagnosed = Some(index);
            format!("missing {index}")
        }),
        Err("missing 3".into())
    );
    assert_eq!(diagnosed, Some(3));

    let mut scan = ExactRegionScan::new();
    for index in (0..CHUNK_COUNT).rev() {
        if index != 8 {
            scan.observe(index, || {
                if index == 2 {
                    Err("earliest parse error".into())
                } else {
                    Ok(())
                }
            });
        }
    }
    assert_eq!(
        scan.finish(|_| "unexpected diagnosis".into()),
        Err("earliest parse error".into())
    );

    let mut scan = ExactRegionScan::new();
    scan.observe(0, || Ok(()));
    let mut reprocessed = false;
    scan.observe(0, || {
        reprocessed = true;
        Ok(())
    });
    assert!(!reprocessed);
    assert_eq!(
        scan.finish(|_| "unexpected diagnosis".into()),
        Err("exact region slot 0 visited twice".into())
    );
    let mut scan = ExactRegionScan::new();
    let mut invalid_processed = false;
    scan.observe(CHUNK_COUNT, || {
        invalid_processed = true;
        Ok(())
    });
    assert!(!invalid_processed);
    assert_eq!(
        scan.finish(|_| "unexpected diagnosis".into()),
        Err(format!("out-of-range exact region slot {CHUNK_COUNT}"))
    );

    let mut root = NbtCompound::new();
    root.put_int("DataVersion", WORLD_DATA_VERSION);
    let mut trailing = Nbt::new(String::new(), root).write().to_vec();
    trailing.push(0);
    assert_eq!(
        inspect_decoded_record(
            3,
            Vector2::new(2, 2),
            "chunks",
            &trailing,
            &mut WorldMetrics::default(),
        ),
        Err("chunk slot 3 has trailing data".into())
    );
}

#[test]
fn copied_pump_v3_preserves_unknown_state_and_original_entity_bytes_read_only() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("r.2.2.pump");
    let region = Vector2::new(2, 2);
    let (bytes, entity) = sample_chunk(5)?;
    let mut pump = PumpFile::open_v2(&path, region)?;
    pump.stage_chunk(0, PumpFile::encode_chunk(bytes.clone().into(), &())?);
    pump.flush(true)?;
    drop(pump);
    let original = fs::read(&path)?;
    // Dense-wide mode 5 deliberately exercises the real fallback codec.
    let mut file = fs::File::open(&path)?;
    let length = file.metadata()?.len();
    let index = read_pump_v3_index(&mut file, length, region)?;
    assert_eq!(
        index.groups[pump_v2::v3_group_id(0, index.group_shift)].codec,
        3
    );
    drop(file);
    let digest = hex_bytes(&Sha256::digest(&original));
    let wanted = [[1024, 96, 1024], [1025, 100, 1025]];
    let result = inspect_pump_copy(&path, &digest, &wanted)?;
    assert_eq!(result.sha256, digest);
    assert_eq!(
        result.cells[0].vanilla_name.as_deref(),
        Some("minecraft:grass_block")
    );
    assert!(result.cells[0].block_entity_id.is_none());
    assert_eq!(result.cells[1].raw_state_id, 100_000);
    assert!(result.cells[1].vanilla_name.is_none());
    assert_eq!(
        result.cells[1].block_entity_id.as_deref(),
        Some("refinedstorage:controller")
    );
    assert_eq!(
        result.cells[1].block_entity_nbt_hex.as_deref(),
        Some(hex_bytes(&entity).as_str())
    );
    assert_eq!(fs::read(&path)?, original);
    assert!(inspect_pump_copy(&path, &"0".repeat(64), &wanted).is_err());
    assert!(inspect_pump_copy(&path, &digest, &[[1536, 100, 1025]]).is_err());
    assert!(inspect_pump_copy(&path, &digest, &[[1040, 100, 1025]]).is_err());

    // Even a newly matching whole-file digest must not admit a broken group.
    let corrupted_dir = tempfile::tempdir()?;
    let corrupted_path = corrupted_dir.path().join("r.2.2.pump");
    let mut corrupted = original;
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    fs::write(&corrupted_path, &corrupted)?;
    let corrupted_digest = hex_bytes(&Sha256::digest(&corrupted));
    assert!(inspect_pump_copy(&corrupted_path, &corrupted_digest, &wanted).is_err());
    assert!(observe_pchk(&bytes[..bytes.len() - 1], Vector2::new(64, 64), &wanted, 1).is_err());
    Ok(())
}

#[test]
fn copied_pchk_rejects_raw_state_ids_from_a_different_data_version() -> TestResult<()> {
    let (mut payload, _) = sample_chunk(4)?;
    let chunk = Vector2::new(64, 64);
    let wanted = [[1024, 96, 1024]];
    assert_eq!(
        observe_pchk(&payload, chunk, &wanted, 42)?[0].raw_state_id,
        Block::GRASS_BLOCK.default_state.id.as_u32()
    );
    // Only the data version changes. Numeric block IDs are registry-specific.
    payload[5..9].copy_from_slice(&5023i32.to_be_bytes());
    assert!(matches!(
        observe_pchk(&payload, chunk, &wanted, 42),
        Err(message) if message == "unsupported saved PCHK version or mismatched chunk coordinates"
    ));
    Ok(())
}

#[test]
fn copied_pump_v3_optimized_codec_preserves_raw_ids_and_entity_bytes() -> TestResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("r.2.2.pump");
    let region = Vector2::new(2, 2);
    let (bytes, _) = sample_chunk(4)?;
    fs::write(&path, captured_optimized_region(region)?)?;

    let original = fs::read(&path)?;
    let digest = hex_bytes(&Sha256::digest(&original));
    let mut file = fs::File::open(&path)?;
    let length = file.metadata()?.len();
    let index = read_pump_v3_index(&mut file, length, region)?;
    drop(file);
    // The production optimized group codec is 4 (pump_v3_codec::CODEC_ZSTD_V3).
    let gid = pump_v2::v3_group_id(0, index.group_shift);
    assert_eq!(index.groups[gid].codec, 4);
    let wanted = [[1024, 96, 1024], [1025, 100, 1025]];
    let result = inspect_pump_copy(&path, &digest, &wanted)?;
    assert_eq!(result.sha256, digest);
    assert_eq!(result.cells[0].saved_chunk_timestamp, 42);
    assert_eq!(result.cells[1].saved_chunk_timestamp, 42);
    assert_eq!(
        result.cells[0].vanilla_name.as_deref(),
        Some("minecraft:grass_block")
    );
    assert!(result.cells[0].block_entity_id.is_none());
    assert_eq!(result.cells[1].raw_state_id, 100_000);
    assert!(result.cells[1].vanilla_name.is_none());
    assert_eq!(
        result.cells[1].block_entity_id.as_deref(),
        Some("refinedstorage:controller")
    );
    assert_eq!(
        result.cells[1].block_entity_nbt_hex.as_deref(),
        Some(CAPTURED_OPTIMIZED_ENTITY_HEX)
    );
    assert_eq!(fs::read(&path)?, original);

    let mut out_of_range = bytes;
    out_of_range[17..21].copy_from_slice(&2048i32.to_be_bytes());
    assert!(matches!(
        observe_pchk(&out_of_range, Vector2::new(64, 64), &[[1024, 2048, 1024]], 1),
        Err(message) if message == "copied PCHK is not a full supported saved chunk"
    ));
    for offset in [17, 20] {
        let mut unsupported = original.clone();
        unsupported[offset] = 1;
        let unsupported_digest = hex_bytes(&Sha256::digest(&unsupported));
        let other = tempfile::tempdir()?;
        let other_path = other.path().join("r.2.2.pump");
        fs::write(&other_path, &unsupported)?;
        assert!(inspect_pump_copy(&other_path, &unsupported_digest, &wanted).is_err());
        assert_eq!(fs::read(&other_path)?, unsupported);
    }
    Ok(())
}
