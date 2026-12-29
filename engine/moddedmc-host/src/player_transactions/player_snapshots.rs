//! Player inventory snapshots and scoped managed viewer custody scans.
use super::{EntityBase, EntityRef, Image, Str, Uuid, WorldRef, abi, menu_checkpoint, prepare};

pub struct ManagedCustody {
    world: WorldRef,
    player: Uuid,
    before: bytes::Bytes,
    after: bytes::Bytes,
}

impl ManagedCustody {
    pub(crate) fn from_pending(world: WorldRef, pending: &menu_checkpoint::Pending) -> Self {
        Self {
            world,
            player: pending.player,
            before: pending.before.clone(),
            after: pending.after.clone(),
        }
    }
}

thread_local! {
    static MANAGED_CUSTODY: std::cell::RefCell<Option<ManagedCustody>> =
        const { std::cell::RefCell::new(None) };
}

struct ManagedCustodyScope;

impl Drop for ManagedCustodyScope {
    fn drop(&mut self) {
        MANAGED_CUSTODY.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

/// Only the native managed runner can lend its validated viewer images while
/// the viewer inventory is fenced. No mod-provided inventory is accepted.
pub fn with_managed_custody(viewer: Option<ManagedCustody>, callback: impl FnOnce()) {
    if MANAGED_CUSTODY.with(|slot| slot.borrow().is_some()) {
        return;
    }
    let _scope = viewer.map(|viewer| {
        MANAGED_CUSTODY.with(|slot| *slot.borrow_mut() = Some(viewer));
        ManagedCustodyScope
    });
    callback();
}

fn scan_managed_custody(
    world: WorldRef,
    player: Uuid,
    scan: &impl Fn(&Image) -> bool,
) -> Option<bool> {
    let (before, after) = MANAGED_CUSTODY.with(|slot| {
        let slot = slot.borrow();
        let managed = slot.as_ref()?;
        (managed.world == world && managed.player == player)
            .then(|| (managed.before.clone(), managed.after.clone()))
    })?;
    // Scan both images, including the cursor. The current click may itself
    // move an item into or out of one of these slots before it is published.
    Some(
        Image::decode(player, &before).as_ref().is_some_and(scan)
            && Image::decode(player, &after).as_ref().is_some_and(scan),
    )
}

pub(super) unsafe extern "C" fn foreign_player_clear(
    raw: WorldRef,
    except: i32,
    ctx: *mut std::ffi::c_void,
    conflicts: unsafe extern "C" fn(*mut std::ffi::c_void, Str) -> bool,
) -> bool {
    // SAFETY: the world and callback context are borrowed by this invocation.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let scan = |image: &Image| -> bool {
        image
            .slots
            .iter()
            .chain(std::iter::once(&image.cursor))
            .all(|stack| {
                if stack.is_empty() {
                    return true;
                }
                let Some(nbt) = stack.to_nbt() else {
                    return false;
                };
                let bytes = pumpkin_nbt::Nbt::from(nbt).write_canonical();
                // SAFETY: stack bytes and predicate context are live for this callback.
                !unsafe { conflicts(ctx, Str::new(&bytes)) }
            })
    };
    let mut live = std::collections::HashSet::new();
    let worlds = server.worlds.load();
    for level in worlds.iter() {
        for player in level.players.load().iter() {
            let id = player.gameprofile.id;
            if !live.insert(id) {
                return false;
            }
            if player.entity_id() == except {
                continue;
            }
            if let Some(clear) = scan_managed_custody(raw, id, &scan) {
                if !clear {
                    return false;
                }
                continue;
            }
            let image = server
                .player_data_storage
                .with_transfer_save(player, |save| {
                    let prepared = prepare(player.inventory(), &[])?;
                    let image = Image::from_nbt(id, &save.nbt)?;
                    prepared.matches_image(&image).then_some(image)
                });
            if !image.as_ref().is_some_and(scan) {
                return false;
            }
        }
    }
    let Ok(ids) = server.player_data_storage.persisted_player_ids() else {
        return false;
    };
    for id in ids {
        if live.contains(&id) {
            continue;
        }
        let Ok(Some(nbt)) = server.player_data_storage.load_persisted_data(&id) else {
            return false;
        };
        let Some(image) = Image::from_nbt(id, &nbt) else {
            return false;
        };
        if !scan(&image) {
            return false;
        }
    }
    true
}

pub(super) unsafe extern "C" fn snapshot_player(raw: EntityRef, out: abi::Sink) -> bool {
    // SAFETY: entity is borrowed for the call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if crate::interaction::has_staged_hand_use(player) {
        return false;
    }
    let Some(server) = player.world().server.upgrade() else {
        return false;
    };
    let image = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let prepared = prepare(player.inventory(), &[])?;
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            prepared.matches_image(&image).then_some(image)
        });
    let Some(image) = image else {
        return false;
    };
    emit_snapshot(&image, &out)
}

pub(super) fn emit_snapshot(image: &Image, out: &abi::Sink) -> bool {
    let Some(fields) = image
        .slots
        .iter()
        .chain(std::iter::once(&image.cursor))
        .map(|stack| {
            if stack.is_empty() {
                Some(Vec::new())
            } else {
                Some(
                    pumpkin_nbt::Nbt::from(stack.to_nbt()?)
                        .write_canonical()
                        .to_vec(),
                )
            }
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    for (index, bytes) in fields.iter().enumerate() {
        // SAFETY: output borrows the field bytes only for the call.
        unsafe { (out.put)(out.ctx, index as u64, Str::new(bytes)) };
    }
    // SAFETY: the selected byte lives through the synchronous callback.
    unsafe { (out.put)(out.ctx, 42, Str::new(&[image.selected])) };
    true
}
