use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    chunks::{self, SavedCellStatus},
    content::loaded_worlds,
};

const DIMENSION: &str = "minecraft:overworld";
const CELLS: [Pos; 3] = [
    Pos {
        x: 1600,
        y: 150,
        z: 1600,
    },
    Pos {
        x: 1601,
        y: 150,
        z: 1600,
    },
    Pos {
        x: 1602,
        y: 150,
        z: 1600,
    },
];
const FAR: Pos = Pos {
    x: 1_000_000,
    y: 150,
    z: 1_000_000,
};

fn contains(bytes: &[u8], value: &str) -> bool {
    bytes
        .windows(value.len())
        .any(|part| part == value.as_bytes())
}

fn loaded(pos: Pos) -> Option<bool> {
    loaded_worlds::require()
        .ok()?
        .with_world(DIMENSION, |world| {
            let mut state = [abi::UNLOADED_STATE];
            world
                .read(&[pos], &mut state)
                .then_some(state[0] != abi::UNLOADED_STATE)
        })
        .flatten()
}

fn snapshot_bytes(cells: &[chunks::SavedCell]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for cell in cells {
        let SavedCellStatus::Present { state, entity } = &cell.status else {
            return None;
        };
        bytes.extend_from_slice(&(state.len() as u32).to_le_bytes());
        bytes.extend_from_slice(state);
        let entity = entity.as_deref().unwrap_or_default();
        bytes.extend_from_slice(&(entity.len() as u32).to_le_bytes());
        bytes.extend_from_slice(entity);
    }
    Some(bytes)
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        chunks::require_saved_snapshots()?;
        loaded_worlds::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for (name, tag) in [
            ("snapshot_live_probe", 0),
            ("snapshot_saved_probe", 1),
            ("snapshot_missing_probe", 2),
            ("snapshot_invalid_probe", 3),
            ("snapshot_changed_probe", 4),
        ] {
            registry.add_command(name, "Exercise saved chunk snapshots", tag)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Ok(api) = chunks::require_saved_snapshots() else {
            return 0;
        };
        if tag == 3 {
            let rejected = !api.request(DIMENSION, &[], |_, _| panic!("empty accepted"))
                && !api.request(DIMENSION, &[CELLS[0], FAR], |_, _| {
                    panic!("cross-chunk accepted")
                })
                && !api.request("fixture:missing", &CELLS, |_, _| {
                    panic!("invalid dimension accepted")
                })
                && !api.request(
                    DIMENSION,
                    &[Pos {
                        y: i32::MAX,
                        ..CELLS[0]
                    }],
                    |_, _| panic!("invalid height accepted"),
                )
                && !api.request(DIMENSION, &[CELLS[0]; 257], |_, _| {
                    panic!("oversized accepted")
                });
            moddedmc_api::info(&format!("snapshot invalid passed={rejected}"));
            return i32::from(rejected);
        }
        let expected_loaded = tag == 0 || tag == 4;
        let positions = if tag == 2 { &[FAR][..] } else { &CELLS[..] };
        let first = positions[0];
        let before = loaded(first);
        let accepted = api.request(DIMENSION, positions, move |dimension, cells| {
            let mode = match tag { 0 => "live", 1 => "saved", 2 => "missing", _ => "changed" };
            let mut passed = dimension == DIMENSION
                && cells.iter().map(|cell| cell.pos).eq(positions.iter().copied())
                && before == Some(expected_loaded)
                && loaded(first) == Some(expected_loaded);
            if tag == 2 {
                passed &= cells.first().is_some_and(|cell| cell.status == SavedCellStatus::Missing);
            } else if let [stone, chest, air] = cells.as_slice() {
                let expected = if tag == 4 { "minecraft:dirt" } else { "minecraft:stone" };
                passed &= matches!(&stone.status, SavedCellStatus::Present { state, entity: None } if contains(state, expected));
                passed &= matches!(&chest.status, SavedCellStatus::Present { state, entity: Some(entity) } if contains(state, "minecraft:chest") && contains(state, "facing") && contains(entity, "minecraft:chest") && contains(entity, "minecraft:diamond") && contains(entity, "Items"));
                passed &= matches!(&air.status, SavedCellStatus::Present { state, entity: None } if contains(state, "minecraft:air"));
                let path = moddedmc_api::data_dir().join("expected.bin");
                if let Some(bytes) = snapshot_bytes(&cells) {
                    match tag {
                        0 => passed &= std::fs::write(path, bytes).is_ok(),
                        1 => passed &= std::fs::read(path).is_ok_and(|expected| expected == bytes),
                        _ => {}
                    }
                } else {
                    passed = false;
                }
            } else {
                passed = false;
            }
            if !passed {
                for cell in &cells {
                    let detail = match &cell.status {
                        SavedCellStatus::Unknown => "unknown".to_owned(),
                        SavedCellStatus::Missing => "missing".to_owned(),
                        SavedCellStatus::Present { state, entity } => format!(
                            "state={:?}, entity_bytes={}, diamond={}",
                            String::from_utf8_lossy(&state[..state.len().min(256)]),
                            entity.as_ref().map_or(0, Vec::len),
                            entity.as_ref().is_some_and(|data| contains(data, "minecraft:diamond"))
                        ),
                    };
                    moddedmc_api::info(&format!("snapshot diagnostic ({},{},{}): {detail}", cell.pos.x, cell.pos.y, cell.pos.z));
                }
            }
            moddedmc_api::info(&format!("snapshot {mode} passed={passed} before={before:?} after={:?}", loaded(first)));
        });
        command.reply(if accepted {
            "Snapshot request accepted"
        } else {
            "Snapshot request rejected"
        });
        i32::from(accepted)
    }
}

moddedmc_api::export_mod!(Fixture, id = "saved_chunk_snapshot_probe");
