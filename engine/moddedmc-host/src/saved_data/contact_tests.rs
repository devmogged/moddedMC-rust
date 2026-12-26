use super::*;
use pumpkin_data::{item::Item, item_stack::ItemStack};

#[test]
fn flush_funded_never_restores_a_stale_train_or_spends_its_parcel() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.nbt");
    let train = "create:stations";
    let other = "second:archive";
    let earlier = b"29 parcels; other train in depot";
    let moving = b"29 parcels; other train left depot";
    let mut save = Save {
        values: HashMap::from([
            (train.to_owned(), earlier.to_vec()),
            (other.to_owned(), vec![1]),
        ]),
        dirty: false,
        revision: 41,
    };
    persist(&path, &save.values)?;
    save.values.insert(train.to_owned(), moving.to_vec());
    save.values.insert(other.to_owned(), vec![2]);
    save.dirty = true;
    let original = fs::read(&path)?;
    for (key, expected) in [
        (train, earlier.as_slice()),
        (train, &[]),
        ("missing", moving),
    ] {
        assert!(!flush_funded_image(&mut save, &path, key, expected));
        assert_eq!(fs::read(&path)?, original);
        assert_eq!(save.values[train], moving);
    }
    // A malformed pending owner cannot be assumed clear, even with exact bytes.
    let pending = format!("{TRANSFER_PREFIX}{}", Uuid::new_v4());
    save.values.insert(pending.clone(), vec![0]);
    assert!(!flush_funded_image(&mut save, &path, train, moving));
    assert_eq!(fs::read(&path)?, original);
    save.values.remove(&pending);
    assert!(flush_funded_image(&mut save, &path, train, moving));
    assert_eq!(
        decode(&fs::read(&path)?).map_err(std::io::Error::other)?,
        save.values
    );
    assert_eq!(save.values[train], moving);
    assert_eq!(save.values[other], [2]);
    assert_eq!(save.revision, 41);
    assert!(!save.dirty);
    // An already-durable train does not force an unrelated dirty write or clear it.
    save.values.insert(other.to_owned(), vec![3]);
    save.dirty = true;
    assert!(flush_funded_image(&mut save, &path, train, moving));
    assert_eq!(
        decode(&fs::read(&path)?).map_err(std::io::Error::other)?[other],
        [2]
    );
    assert!(save.dirty);
    assert_eq!(save.revision, 41);
    Ok(())
}

// Keep the external entity image on disk as well as the real journal,
// so a subprocess abort can leave either participant at its preimage.
struct ActorPayloadDisk {
    path: std::path::PathBuf,
    target: Target,
    writes: usize,
}

impl Storage for ActorPayloadDisk {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if *target != self.target {
            return Err(ReplayError::Unavailable);
        }
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(ReplayError::Unavailable),
        }
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        if self.read(&edit.target)? != edit.before {
            return Err(ReplayError::Stale);
        }
        if let Some(after) = &edit.after {
            std::fs::write(&self.path, after)
        } else {
            std::fs::remove_file(&self.path)
        }
        .map_err(|_| ReplayError::Unavailable)?;
        self.writes += 1;
        Ok(())
    }
}

struct PlacedGroundDisk {
    ground: ActorPayloadDisk,
    cell: ActorPayloadDisk,
}

impl Storage for PlacedGroundDisk {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if matches!(target, Target::Cell { .. }) {
            self.cell.read(target)
        } else {
            self.ground.read(target)
        }
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        if matches!(edit.target, Target::Cell { .. }) {
            self.cell.apply(edit)
        } else {
            self.ground.apply(edit)?;
            super::crash_at("host_after_placed_ground_debit");
            Ok(())
        }
    }
}

#[test]
#[ignore = "subprocess for placed ground collection crash injection"]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn placed_ground_crash_child() -> std::io::Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
    let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
    let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
    let mut disk = PlacedGroundDisk {
        ground: ActorPayloadDisk {
            path: root.join("ground"),
            target: transfer.edits[0].target.clone(),
            writes: 0,
        },
        cell: ActorPayloadDisk {
            path: root.join("cell"),
            target: transfer.edits[2].target.clone(),
            writes: 0,
        },
    };
    let _ = crate::stacks::commit_ground_take(&root.join("data.nbt"), &transfer, &mut disk);
    Err(std::io::Error::other(
        "crash injection did not terminate the process",
    ))
}

#[test]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
#[allow(clippy::too_many_lines)]
fn placed_contact_collection_recovers_exact_cell_and_archive() -> std::io::Result<()> {
    for source_count in [5, 7] {
        let root = std::env::temp_dir().join(format!("mmc-placed-ground-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:placed_storage";
        let id = Uuid::new_v4();
        let ground = Target::Entity(id);
        let cell = Target::Cell {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        let mut transfer = {
            record.put_string("id", "minecraft:item".into());
            record.put_short("PickupDelay", i16::MAX);
            let stack = ItemStack::new(source_count, &Item::DIAMOND)
                .to_nbt()
                .unwrap();
            let image = Nbt::from(stack.clone()).write_canonical().to_vec();
            record.put_compound("Item", stack);
            let legacy = crate::stacks::ground_archive_transfer(
                "world",
                id,
                &record,
                owner.into(),
                &image,
                5,
                (b"0", b"5"),
                None,
            );
            assert!(legacy.is_none());
            let (transfer, remainder) = crate::stacks::ground_archive_transfer_with_policy(
                "world",
                id,
                &record,
                owner.into(),
                &image,
                5,
                (b"0", b"5"),
                None,
                crate::player_transactions::PickupDelayPolicy::Contact,
            )
            .unwrap();
            assert_eq!(remainder.item_count, source_count - 5);
            transfer
        };
        let cell_image = |revision| {
            let mut state = NbtCompound::new();
            state.put_string("Name", "fixture:placed_storage".into());
            let mut entity = NbtCompound::new();
            entity.put_string("id", "fixture:placed_storage".into());
            entity.put_int("x", 1);
            entity.put_int("y", 64);
            entity.put_int("z", 2);
            entity.put_int("revision", revision);
            let mut image = NbtCompound::new();
            image.put_compound("state", state);
            image.put_compound("entity", entity);
            Nbt::from(image).write_canonical().to_vec()
        };
        let before = cell_image(1);
        let after = cell_image(2);
        transfer.edits.push(TransferEdit {
            target: cell.clone(),
            before: Some(before.clone()),
            after: Some(after.clone()),
        });
        let ground_before = transfer.edits[0].before.clone();
        let ground_after = transfer.edits[0].after.clone();
        persist(&path, &HashMap::from([(owner.into(), b"0".to_vec())]))?;
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        std::fs::write(root.join("ground"), ground_before.as_ref().unwrap())?;
        std::fs::write(root.join("cell"), cell_image(3))?;
        let mut disk = PlacedGroundDisk {
            ground: ActorPayloadDisk {
                path: root.join("ground"),
                target: ground.clone(),
                writes: 0,
            },
            cell: ActorPayloadDisk {
                path: root.join("cell"),
                target: cell.clone(),
                writes: 0,
            },
        };
        assert_eq!(
            crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        assert_eq!(disk.read(&ground), Ok(ground_before));
        assert_eq!(disk.ground.writes, 0);
        assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], b"0");
        std::fs::write(root.join("cell"), &before)?;
        saves().remove(&path);
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::contact_tests::placed_ground_crash_child",
            ])
            .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
            .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_placed_ground_debit")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        assert_eq!(disk.read(&ground), Ok(ground_after.clone()));
        assert_eq!(disk.read(&cell), Ok(Some(before)));
        for _ in 0..2 {
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&ground), Ok(ground_after.clone()));
            assert_eq!(disk.read(&cell), Ok(Some(after.clone())));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), b"5".to_vec())])
            );
        }
        assert_eq!(disk.ground.writes, 0);
        assert_eq!(disk.cell.writes, 1);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}
