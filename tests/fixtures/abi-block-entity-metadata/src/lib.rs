//! A native drop-in fixture exercising metadata and sign operations through the ABI.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{
        self, BlockEntityMetadataSnapshot, Content, SignLineSnapshot, World, WorldExtension,
    },
};
use std::sync::{Mutex, OnceLock};

const SIGN: Pos = Pos { x: 0, y: 150, z: 0 };
const HANGING: Pos = Pos { x: 2, y: 150, z: 0 };
const CHEST: Pos = Pos { x: 4, y: 150, z: 0 };
const FAR: Pos = Pos {
    x: 4096,
    y: 150,
    z: 4096,
};
const NS: &str = "fixture";
const KEY: &str = "reservation/line";
const OTHER: &str = "other";
const A: &[u8] = &[0, 128, 255, 5];
const B: &[u8] = &[2, 7, 0, 99];
const C: &[u8] = &[9, 8, 7];
static CONTENT: OnceLock<Content> = OnceLock::new();
static CAPTURED: Mutex<Option<(BlockEntityMetadataSnapshot, SignLineSnapshot)>> = Mutex::new(None);
static FAR_CAPTURED: Mutex<Option<BlockEntityMetadataSnapshot>> = Mutex::new(None);

fn metadata(world: World<'_>, pos: Pos, value: Option<&[u8]>) -> bool {
    world
        .native_block_metadata(pos, NS, KEY)
        .is_some_and(|snapshot| snapshot.value.as_deref() == value)
}

fn seed(world: World<'_>) -> bool {
    for (pos, payload) in [(SIGN, A), (HANGING, B), (CHEST, C)] {
        let Some(before) = world.native_block_metadata(pos, NS, KEY) else {
            return false;
        };
        if before.value.is_some()
            || !world.compare_native_block_metadata(pos, NS, KEY, &before, Some(payload))
            || world.compare_native_block_metadata(pos, NS, KEY, &before, Some(b"stale"))
            || !metadata(world, pos, Some(payload))
        {
            return false;
        }
        let Some(other) = world.native_block_metadata(pos, OTHER, KEY) else {
            return false;
        };
        if !world.compare_native_block_metadata(pos, OTHER, KEY, &other, Some(C)) {
            return false;
        }
    }
    world
        .native_block_metadata(
            Pos {
                x: 10_000_000,
                y: 150,
                z: 0,
            },
            NS,
            KEY,
        )
        .is_none()
        && world.native_block_metadata(SIGN, "Invalid", KEY).is_none()
        && world.native_sign_line(CHEST, true, 0).is_none()
        && world.native_sign_line(SIGN, true, 4).is_none()
}

fn update(world: World<'_>) -> bool {
    for (pos, label) in [(SIGN, "Native ordinary"), (HANGING, "Native hanging")] {
        for front in [true, false] {
            let Some(before) = world.native_sign_line(pos, front, 1) else {
                return false;
            };
            let Some(unrelated) = world.native_sign_line(pos, front, 2) else {
                return false;
            };
            let mut wrong = before.clone();
            wrong.filtered.push_str("changed");
            if world.compare_native_sign_line(pos, front, 1, &wrong, "bad")
                || !world.compare_native_sign_line(pos, front, 1, &before, label)
                || world.compare_native_sign_line(pos, front, 1, &before, "stale")
                || !world.native_sign_line(pos, front, 1).is_some_and(|row| {
                    row.raw.contains(label)
                        && row.raw == row.filtered
                        && row.incarnation == before.incarnation
                })
                || !world.native_sign_line(pos, front, 2).is_some_and(|row| {
                    row.raw == unrelated.raw && row.filtered == unrelated.filtered
                })
            {
                return false;
            }
        }
    }
    metadata(world, SIGN, Some(A)) && metadata(world, HANGING, Some(B))
}

fn verify(world: World<'_>) -> bool {
    [(SIGN, A, "Native ordinary"), (HANGING, B, "Native hanging")]
        .into_iter()
        .all(|(pos, value, label)| {
            metadata(world, pos, Some(value))
                && world
                    .native_block_metadata(pos, OTHER, KEY)
                    .is_some_and(|s| s.value.as_deref() == Some(C))
                && [true, false].into_iter().all(|front| {
                    world
                        .native_sign_line(pos, front, 1)
                        .is_some_and(|row| row.raw.contains(label) && row.raw == row.filtered)
                })
        })
        && metadata(world, CHEST, Some(C))
}

fn capture(world: World<'_>, replacement: bool) -> bool {
    if replacement {
        let Some(row) = world.native_sign_line(SIGN, true, 0) else {
            return false;
        };
        if !world.compare_native_sign_line(SIGN, true, 0, &row, "Identity row") {
            return false;
        }
    }
    let (Some(metadata), Some(row)) = (
        world.native_block_metadata(SIGN, NS, KEY),
        world.native_sign_line(SIGN, true, 0),
    ) else {
        return false;
    };
    *CAPTURED.lock().unwrap() = Some((metadata, row));
    true
}

fn reject_stale(world: World<'_>, replaced: bool) -> bool {
    let captured = CAPTURED.lock().unwrap();
    let Some((old_meta, old_row)) = captured.as_ref() else {
        return false;
    };
    if replaced {
        let (Some(new_meta), Some(new_row)) = (
            world.native_block_metadata(SIGN, NS, KEY),
            world.native_sign_line(SIGN, true, 0),
        ) else {
            return false;
        };
        if new_meta.value.is_some()
            || !world
                .native_block_metadata(SIGN, OTHER, KEY)
                .is_some_and(|s| s.value.is_none())
            || !world.compare_native_block_metadata(SIGN, NS, KEY, &new_meta, Some(A))
            || !world.compare_native_sign_line(SIGN, true, 0, &new_row, "Identity row")
        {
            return false;
        }
        // Reproduce the same preimages on a different live incarnation. An
        // ordinary value-only CAS would incorrectly accept these old snapshots.
        let (Some(fresh_meta), Some(fresh_row)) = (
            world.native_block_metadata(SIGN, NS, KEY),
            world.native_sign_line(SIGN, true, 0),
        ) else {
            return false;
        };
        fresh_meta.state == old_meta.state
            && fresh_meta.value == old_meta.value
            && fresh_meta.incarnation != old_meta.incarnation
            && fresh_row.state == old_row.state
            && fresh_row.raw == old_row.raw
            && fresh_row.filtered == old_row.filtered
            && fresh_row.incarnation != old_row.incarnation
            && !world.compare_native_block_metadata(SIGN, NS, KEY, old_meta, Some(b"stale"))
            && !world.compare_native_sign_line(SIGN, true, 0, old_row, "stale write")
            && world.compare_native_block_metadata(SIGN, NS, KEY, &fresh_meta, None)
    } else {
        !world.compare_native_sign_line(SIGN, true, 0, old_row, "stale write")
            && metadata(world, SIGN, Some(A))
            && world
                .native_block_metadata(SIGN, NS, KEY)
                .is_some_and(|s| s.incarnation == old_meta.incarnation)
            && world
                .native_sign_line(SIGN, true, 0)
                .is_some_and(|row| row.raw.contains("Player edit"))
    }
}

fn delete(world: World<'_>) -> bool {
    let Some(before) = world.native_block_metadata(HANGING, NS, KEY) else {
        return false;
    };
    before.value.as_deref() == Some(B)
        && world.compare_native_block_metadata(HANGING, NS, KEY, &before, None)
        && !world.compare_native_block_metadata(HANGING, NS, KEY, &before, Some(B))
        && metadata(world, HANGING, None)
        && world
            .native_block_metadata(HANGING, OTHER, KEY)
            .is_some_and(|s| s.value.as_deref() == Some(C))
}

fn verify_deleted(world: World<'_>) -> bool {
    metadata(world, SIGN, None)
        && metadata(world, HANGING, None)
        && world
            .native_block_metadata(HANGING, OTHER, KEY)
            .is_some_and(|s| s.value.as_deref() == Some(C))
        && metadata(world, CHEST, Some(C))
}

fn edit_while_open(world: World<'_>) -> bool {
    // Write the opposite face while the native front editor is open. Its eventual
    // packet must still be authorized, and it must not undo the opposite face.
    let Some(before) = world.native_sign_line(SIGN, false, 3) else {
        return false;
    };
    world.compare_native_sign_line(SIGN, false, 3, &before, "Editor preserved")
        && metadata(world, SIGN, Some(A))
}

fn seed_far(world: World<'_>) -> bool {
    let Some(before) = world.native_block_metadata(FAR, NS, KEY) else {
        return false;
    };
    if before.value.is_some()
        || !world.compare_native_block_metadata(FAR, NS, KEY, &before, Some(B))
    {
        return false;
    }
    *FAR_CAPTURED.lock().unwrap() = world.native_block_metadata(FAR, NS, KEY);
    FAR_CAPTURED.lock().unwrap().is_some()
}

fn verify_far(world: World<'_>) -> bool {
    let captured = FAR_CAPTURED.lock().unwrap();
    let (Some(old), Some(new)) = (captured.as_ref(), world.native_block_metadata(FAR, NS, KEY))
    else {
        return false;
    };
    old.state == new.state
        && old.value == new.value
        && new.value.as_deref() == Some(B)
        && old.incarnation != new.incarnation
        && !world.compare_native_block_metadata(FAR, NS, KEY, old, Some(A))
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let api = content::require()?;
        api.require_extension(WorldExtension::NativeBlockEntityMetadata)?;
        api.require_extension(WorldExtension::NativeSignLines)?;
        let _ = CONTENT.set(api);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for (id, tag) in [
            ("abi_be_seed", 1),
            ("abi_be_update", 2),
            ("abi_be_verify", 3),
            ("abi_be_capture", 4),
            ("abi_be_stale_replacement", 5),
            ("abi_be_delete", 6),
            ("abi_be_verify_deleted", 7),
            ("abi_be_stale_edit", 8),
            ("abi_be_edit_while_open", 9),
            ("abi_be_capture_replacement", 10),
            ("abi_be_seed_far", 11),
            ("abi_be_far_unloaded", 12),
            ("abi_be_verify_far", 13),
        ] {
            registry.add_command(id, "Guarded block entity fixture", tag)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let Some(world) = CONTENT
            .get()
            .and_then(|content| content.command_world(&cmd))
        else {
            return 0;
        };
        let ok = match tag {
            1 => seed(world),
            2 => update(world),
            3 => verify(world),
            4 => capture(world, false),
            5 => reject_stale(world, true),
            6 => delete(world),
            7 => verify_deleted(world),
            8 => reject_stale(world, false),
            9 => edit_while_open(world),
            10 => capture(world, true),
            11 => seed_far(world),
            12 => world.native_block_metadata(FAR, NS, KEY).is_none(),
            13 => verify_far(world),
            _ => false,
        };
        if ok {
            moddedmc_api::info(&format!("abi_be check {tag} PASS"));
        } else {
            moddedmc_api::error(&format!("abi_be check {tag} FAIL"));
        }
        i32::from(ok)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_block_entity_metadata");
