//! Save-global mod data. Writes are staged in memory and flushed through the world-save
//! lifecycle to a single atomic file per save (shared by all its dimensions).
//!
//! Keys are reserved during each mod's registration, never retained as raw mod memory,
//! and activate only after the full registration commits.

use std::{
    collections::HashMap,
    ffi::c_void,
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, Reg, Sink, Str, WorldRef, code};
use pumpkin_nbt::{
    BYTE_ARRAY_ID, COMPOUND_ID, END_ID, Nbt,
    compound::NbtCompound,
    deserializer::{NbtReadHelper, NbtReadHelperJava},
    tag::NbtTag,
};

use crate::menu_checkpoint::transfer::{
    Edit as TransferEdit, MAX_TRANSFER_BYTES, ReplayError, Storage, Target, Transfer,
    read_bounded_byte_array,
};
use crate::menu_checkpoint::{self, DropPlan, Journal, Pending};
use crate::{content, native};
use pumpkin_core::data::player_server::ServerPlayerData;
use pumpkin_world::data::player_data::PlayerDataError;
use uuid::Uuid;

const CHECKPOINT_PREFIX: &str = "@menu/";
const DROP_PREFIX: &str = "@drop/";
const TRANSFER_PREFIX: &str = "@transfer/";

const MAX_TOTAL_BYTES: usize = 64 << 20;
const MAX_KEYS: usize = 4096;

#[derive(Clone)]
struct RegisteredKey {
    stored: String,
}

#[derive(Default)]
struct Save {
    values: HashMap<String, Vec<u8>>,
    dirty: bool,
    revision: u64,
}

enum Loaded {
    Ready(Save),
    Failed,
}

static KEYS: LazyLock<Mutex<HashMap<u64, RegisteredKey>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SAVES: LazyLock<Mutex<HashMap<PathBuf, Loaded>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);
// Serialize flush attempts so an older snapshot cannot overwrite a newer save.
static FLUSH: Mutex<()> = Mutex::new(());

pub static MENU_EXPERIENCE: abi::InventoryMenuExperienceV1 = abi::InventoryMenuExperienceV1 {
    size: std::mem::size_of::<abi::InventoryMenuExperienceV1>(),
    commit: Transaction::commit_experience,
};

pub struct Transaction {
    world: WorldRef,
    owner: &'static str,
    pub committed: bool,
    before_slots: Option<Vec<Option<bytes::Bytes>>>,
    checkpoint: Option<Pending>,
    checkpoint_required: bool,
    pub checkpoint_committed: bool,
}

#[derive(Clone)]
pub struct ExternalCheckpoint {
    pub path: PathBuf,
    pub player: Uuid,
    pub before_order: u64,
    pub before_nbt: NbtCompound,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

impl ExternalCheckpoint {
    fn from_pending(world: WorldRef, pending: &Pending) -> Option<Self> {
        Some(Self {
            path: data_path(world)?,
            player: pending.player,
            before_order: pending.before_order,
            before_nbt: pending.before_nbt.clone()?,
            before: pending.before.clone(),
            after: pending.after.clone(),
        })
    }
}

thread_local! {
    static EXTERNAL_CHECKPOINT: std::cell::RefCell<Option<(ExternalCheckpoint, bool)>> =
        const { std::cell::RefCell::new(None) };
}

pub fn external_checkpoint() -> Option<(ExternalCheckpoint, bool)> {
    EXTERNAL_CHECKPOINT.with(|slot| slot.borrow().clone())
}

pub fn acknowledge_external_checkpoint() {
    EXTERNAL_CHECKPOINT.with(|slot| {
        if let Some((_, committed)) = slot.borrow_mut().as_mut() {
            *committed = true;
        }
    });
}

struct ExternalScope;

impl Drop for ExternalScope {
    fn drop(&mut self) {
        if EXTERNAL_CHECKPOINT.with(|slot| {
            slot.borrow_mut()
                .take()
                .is_some_and(|(_, committed)| committed)
        }) {
            fail_stop("external checkpoint unwound after durable commit");
        }
    }
}

impl Transaction {
    pub fn persist_external(&mut self, persist: impl FnOnce() -> bool) -> bool {
        if self.committed || self.has_world_drops() || external_checkpoint().is_some() {
            return false;
        }
        if let Some(pending) = &self.checkpoint {
            let Some(checkpoint) = ExternalCheckpoint::from_pending(self.world, pending) else {
                return false;
            };
            EXTERNAL_CHECKPOINT.with(|slot| *slot.borrow_mut() = Some((checkpoint, false)));
            let scope = ExternalScope;
            let success = persist();
            let Some((checkpoint, mut committed)) =
                EXTERNAL_CHECKPOINT.with(|slot| slot.borrow_mut().take())
            else {
                fail_stop("external callback lost its checkpoint");
            };
            drop(scope);
            if committed && !success {
                fail_stop("external callback rejected an already committed checkpoint");
            }
            if success && !committed {
                committed = settle_external_player(self.world, &checkpoint);
            }
            self.checkpoint_committed = committed;
            self.committed = success;
        } else {
            self.committed = !self.checkpoint_required && persist();
        }
        self.committed
    }

    pub fn persist_journaled_external(
        &mut self,
        persist: impl FnOnce(WorldRef, &str, ExternalCheckpoint) -> bool,
    ) -> bool {
        if self.committed || self.has_world_drops() || external_checkpoint().is_some() {
            return false;
        }
        let Some(checkpoint) = self
            .checkpoint
            .as_ref()
            .and_then(|pending| ExternalCheckpoint::from_pending(self.world, pending))
        else {
            return false;
        };
        EXTERNAL_CHECKPOINT.with(|slot| *slot.borrow_mut() = Some((checkpoint.clone(), false)));
        let scope = ExternalScope;
        let success = persist(self.world, self.owner, checkpoint);
        let Some((_, committed)) = EXTERNAL_CHECKPOINT.with(|slot| slot.borrow_mut().take()) else {
            fail_stop("journaled external callback lost its checkpoint");
        };
        drop(scope);
        if success != committed {
            fail_stop("journaled external callback disagreed with its durable decision");
        }
        if !committed {
            return false;
        }
        self.committed = true;
        self.checkpoint_committed = true;
        true
    }

    pub const fn new(world: WorldRef, owner: &'static str) -> Self {
        Self {
            world,
            owner,
            committed: false,
            before_slots: None,
            checkpoint: None,
            checkpoint_required: false,
            checkpoint_committed: false,
        }
    }

    pub fn with_before_slots(mut self, before_slots: Vec<Option<bytes::Bytes>>) -> Self {
        self.before_slots = Some(before_slots);
        self
    }

    pub fn with_checkpoint(mut self, checkpoint: Option<Pending>, required: bool) -> Self {
        self.checkpoint = checkpoint;
        self.checkpoint_required = required;
        self
    }

    pub fn publish_checkpoint(&self, player: &pumpkin_core::entity::player::Player) {
        if self.checkpoint_committed
            && let Some(checkpoint) = &self.checkpoint
            && let Some(metadata) = menu_checkpoint::metadata(&checkpoint.nbt)
        {
            player.menu_checkpoint.store(metadata);
        }
    }

    /// External participants cannot atomically own a queued world drop.
    pub fn has_world_drops(&self) -> bool {
        self.checkpoint
            .as_ref()
            .is_some_and(|pending| !pending.drops.is_empty())
    }

    pub unsafe extern "C" fn before_slots(
        transaction: *mut c_void,
        out: *mut Str,
        count: usize,
    ) -> bool {
        // SAFETY: the caller borrows the live transaction for the callback.
        let Some(transaction) = (unsafe { transaction.cast::<Self>().as_ref() }) else {
            return false;
        };
        let Some(before) = transaction.before_slots.as_ref() else {
            return false;
        };
        if out.is_null() || count != before.len() {
            return false;
        }
        // SAFETY: caller supplies count writable descriptors; the transaction
        // owns the underlying immutable bytes until its callback returns.
        let out = unsafe { std::slice::from_raw_parts_mut(out, count) };
        for (out, stack) in out.iter_mut().zip(before) {
            *out = stack.as_deref().map_or(Str::EMPTY, Str::new);
        }
        true
    }

    unsafe extern "C" fn commit_experience(
        raw: *mut c_void,
        key: u64,
        value: Str,
        amount: u32,
    ) -> bool {
        // SAFETY: the managed menu lends its current transaction until return.
        let Some(transaction) = (unsafe { raw.cast::<Self>().as_mut() }) else {
            return false;
        };
        if transaction.committed {
            return false;
        }
        // SAFETY: the transaction borrows this world throughout the callback.
        let Some(world) = (unsafe { content::world(transaction.world) }) else {
            return false;
        };
        let Some(pending) = transaction.checkpoint.as_mut() else {
            return false;
        };
        let before = pending.drops.len();
        if pending.add_experience(world, amount).is_none() {
            return false;
        }
        // SAFETY: the transaction and value are still live and exclusively borrowed.
        let committed = unsafe { Self::commit((&raw mut *transaction).cast(), key, value) };
        if !committed && let Some(pending) = &mut transaction.checkpoint {
            pending.drops.truncate(before);
        }
        committed
    }

    pub unsafe extern "C" fn commit(transaction: *mut c_void, key: u64, value: Str) -> bool {
        // SAFETY: the current callback borrows a mutable transaction.
        let Some(transaction) = (unsafe { transaction.cast::<Self>().as_mut() }) else {
            return false;
        };
        if transaction.committed {
            return false;
        }
        if transaction.checkpoint_required && transaction.checkpoint.is_none() {
            return false;
        }
        // SAFETY: world and bytes are live until the synchronous write returns.
        transaction.committed = if let Some(checkpoint) = &transaction.checkpoint {
            let Some(key) = keys().get(&key).cloned() else {
                return false;
            };
            if value.len > abi::MAX_SAVED_DATA_BYTES
                || key
                    .stored
                    .split_once(':')
                    .is_none_or(|(owner, _)| owner != transaction.owner)
            {
                return false;
            }
            // SAFETY: value is borrowed for the synchronous commit.
            let result = commit_menu(
                transaction.world,
                checkpoint,
                Some((key.stored, unsafe { value.bytes() })),
            );
            transaction.checkpoint_committed = result;
            result
        } else {
            // SAFETY: the transaction borrows the live world and value for this synchronous write.
            unsafe { write_value(transaction.world, key, value, Some(transaction.owner), true) }
        };
        transaction.committed
    }
}

/// A legacy callback cannot identify or acknowledge its durable backing image.
/// Once it reports success, persist the host-owned player side before publishing
/// the click. The callback itself is never replayed.
fn settle_external_player(raw: WorldRef, checkpoint: &ExternalCheckpoint) -> bool {
    // SAFETY: raw is borrowed from the live managed menu callback.
    let Some(server) = (unsafe { content::world(raw) }).and_then(|world| world.server.upgrade())
    else {
        return false;
    };
    let storage = &server.player_data_storage;
    if storage
        .save_root()
        .is_none_or(|root| root.join("moddedmc").join("saved_data.nbt") != checkpoint.path)
    {
        // Independent world roots retain the legacy path; their player files
        // do not belong to this save's checkpoint archive.
        return false;
    }
    let before = storage
        .save_menu_preimage(
            &checkpoint.player,
            checkpoint.before_order,
            checkpoint.before_nbt.clone(),
        )
        .unwrap_or_else(|error| fail_stop(&error.to_string()));
    if menu_checkpoint::Image::from_nbt(checkpoint.player, &before)
        .and_then(|image| image.encode())
        .as_ref()
        != Some(&checkpoint.before)
    {
        fail_stop("external menu player preimage changed after callback success");
    }
    let mut disk = menu_checkpoint::transfer::player::PlayerStorage(storage);
    if commit_external_player(checkpoint, &mut disk) != TransferOutcome::Applied {
        // Returning false here would roll back only the live player side of
        // an already successful external write.
        fail_stop("external menu player checkpoint could not settle");
    }
    true
}

fn commit_external_player(
    checkpoint: &ExternalCheckpoint,
    storage: &mut impl Storage,
) -> TransferOutcome {
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![TransferEdit {
            target: Target::Player(checkpoint.player),
            before: Some(checkpoint.before.clone()),
            after: Some(checkpoint.after.clone()),
        }],
    };
    commit_transfer(&checkpoint.path, &transfer, storage)
}

fn keys() -> MutexGuard<'static, HashMap<u64, RegisteredKey>> {
    KEYS.lock().unwrap_or_else(PoisonError::into_inner)
}
fn saves() -> MutexGuard<'static, HashMap<PathBuf, Loaded>> {
    SAVES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-/".contains(&c))
}

pub fn valid_checkpoint_participant(name: &str) -> bool {
    name.split_once(':')
        .is_some_and(|(owner, name)| crate::valid_namespace(owner) && valid_name(name))
}

pub static SAVED_DATA: abi::SavedDataV1Transfer = abi::SavedDataV1Transfer {
    base: abi::SavedDataV1Commit {
        base: abi::SavedDataV1 {
            size: size_of::<abi::SavedDataV1Transfer>(),
            register_key,
            read,
            write,
        },
        commit,
    },
    compare_transfer,
};

unsafe extern "C" fn register_key(reg: Reg, name: Str, out: *mut u64) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration owns staging and the name throughout the call.
    let staging = unsafe { native::staging(reg) };
    // SAFETY: the caller keeps the borrowed name bytes alive for this registration call.
    let name = unsafe { name.str() };
    if !valid_name(name) {
        return code::INVALID_DEFINITION;
    }
    if staging.saved_keys.iter().any(|(_, other)| other == name) {
        return code::DUPLICATE_ID;
    }
    let handle = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    if handle == 0 {
        return code::INVALID_DEFINITION;
    }
    staging.saved_keys.push((handle, name.to_owned()));
    // SAFETY: caller provides an output pointer to one u64.
    unsafe { *out = handle };
    code::OK
}

pub fn register(owner: &str, staged: Vec<(u64, String)>) {
    let mut entries = keys();
    for (handle, name) in staged {
        entries.insert(
            handle,
            RegisteredKey {
                stored: format!("{owner}:{name}"),
            },
        );
    }
}

fn data_path(raw: WorldRef) -> Option<PathBuf> {
    // SAFETY: the world pointer is valid only during this synchronous callback.
    let world = unsafe { content::world(raw) }?;
    Some(
        world
            .level
            .level_folder
            .root_folder
            .join("moddedmc")
            .join("saved_data.nbt"),
    )
}

/// Registered keys are capabilities allocated to the owning mod during
/// registration. The durable adapter never accepts an arbitrary archive name.
pub fn transfer_key_name(handle: u64) -> Option<String> {
    keys().get(&handle).map(|key| key.stored.clone())
}

/// Resolve an owned death-claim key and its exact archive preimage.
pub fn death_claim_archive(
    world: &pumpkin_core::world::World,
    owner: &str,
    handle: u64,
) -> Option<(String, Option<Vec<u8>>)> {
    let key = transfer_key_name(handle)?;
    if key.split_once(':')?.0 != owner {
        return None;
    }
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, &world_save_path(world)) else {
        return None;
    };
    if !participant_available(&save.values, &key) {
        return None;
    }
    let before = save.values.get(&key).cloned();
    Some((key, before))
}

pub unsafe extern "C" fn read_transfer_value(raw: WorldRef, handle: u64, out: Sink) -> u8 {
    let (Some(path), Some(key)) = (data_path(raw), transfer_key_name(handle)) else {
        return 0;
    };
    let value = {
        let mut all = saves();
        let Loaded::Ready(save) = get_or_load(&mut all, &path) else {
            return 0;
        };
        if !participant_available(&save.values, &key) {
            return 0;
        }
        save.values.get(&key).cloned()
    };
    value.map_or(1, |value| {
        // SAFETY: output borrows these bytes for the call.
        unsafe { (out.put)(out.ctx, 0, Str::new(&value)) };
        2
    })
}

pub fn output_archive_key(handle: u64) -> Option<String> {
    transfer_key_name(handle)
}

pub fn pickup_archive_image(path: &Path, key: &str) -> Option<Vec<u8>> {
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return None;
    };
    if !participant_available(&save.values, key) {
        return None;
    }
    save.values.get(key).cloned()
}

fn decode(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    if bytes.len() > MAX_TOTAL_BYTES {
        return Err("saved data exceeds maximum file size".into());
    }
    // SavedData is a flat NBT compound whose byte arrays use host-specific limits.
    let mut reader = NbtReadHelperJava::new(Cursor::new(bytes));
    let parse_error = |error| format!("cannot parse saved data: {error}");
    if reader.get_u8().map_err(parse_error)? != COMPOUND_ID {
        return Err("invalid saved data root tag".into());
    }
    reader.get_string().map_err(parse_error)?;
    let mut values = HashMap::new();
    loop {
        let tag = reader.get_u8().map_err(parse_error)?;
        if tag == END_ID {
            break;
        }
        let key = reader.get_string().map_err(parse_error)?;
        if tag != BYTE_ARRAY_ID {
            return Err(format!("invalid saved data tag for {key}"));
        }
        if values.len() == MAX_KEYS {
            return Err("too many saved data keys".into());
        }
        let limit = if let Some(suffix) = key.strip_prefix(TRANSFER_PREFIX) {
            if Uuid::parse_str(suffix).is_ok_and(|id| id.to_string() == suffix) {
                MAX_TRANSFER_BYTES
            } else {
                return Err(format!("invalid saved data transfer key {key}"));
            }
        } else {
            abi::MAX_SAVED_DATA_BYTES
        };
        let data = read_bounded_byte_array(&mut reader, limit).map_err(parse_error)?;
        if values.insert(key.into_owned(), data).is_some() {
            return Err("duplicate saved data key".into());
        }
    }
    if reader.reader().position() != bytes.len() as u64 {
        return Err("trailing bytes in saved data".into());
    }
    Ok(values)
}

/// Reads at most one byte past the limit, so an oversized file is rejected without loading it.
fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_TOTAL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn load(path: &Path) -> Loaded {
    match read_bounded(path) {
        Ok(bytes) => match decode(&bytes) {
            Ok(values) => Loaded::Ready(Save {
                values,
                ..Save::default()
            }),
            Err(error) => {
                tracing::error!("moddedmc: {}: {error}", path.display());
                Loaded::Failed
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Loaded::Ready(Save::default())
        }
        Err(error) => {
            tracing::error!("moddedmc: cannot read {}: {error}", path.display());
            Loaded::Failed
        }
    }
}

fn get_or_load<'a>(all: &'a mut HashMap<PathBuf, Loaded>, path: &Path) -> &'a mut Loaded {
    all.entry(path.to_owned()).or_insert_with(|| load(path))
}

unsafe extern "C" fn read(raw: WorldRef, handle: u64, out: Sink) -> bool {
    let Some(key) = keys().get(&handle).cloned() else {
        return false;
    };
    let Some(path) = data_path(raw) else {
        return false;
    };
    let data = {
        let mut all = saves();
        match get_or_load(&mut all, &path) {
            Loaded::Ready(save) => save.values.get(&key.stored).cloned(),
            Loaded::Failed => None,
        }
    };
    let Some(data) = data else { return false };
    // SAFETY: the sink copies before the local bytes are dropped.
    unsafe { (out.put)(out.ctx, 0, Str::new(&data)) };
    true
}

unsafe extern "C" fn write(raw: WorldRef, handle: u64, value: Str) -> bool {
    // SAFETY: the ABI borrows the value for this call.
    unsafe { write_value(raw, handle, value, None, false) }
}

/// Commit the same snapshot used by inventory transactions before publishing external effects.
/// The claim survives a process restart even if the normal world save has not run.
/// Chunk entities are independent: callers must never replay a committed claim.
unsafe extern "C" fn commit(raw: WorldRef, handle: u64, value: Str) -> bool {
    // SAFETY: the ABI borrows the value for this call.
    unsafe { write_value(raw, handle, value, None, true) }
}

/// No external owners participate: both records live in the same durable archive.
struct ArchiveOnlyStorage;

impl Storage for ArchiveOnlyStorage {
    fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        Err(ReplayError::Unavailable)
    }

    fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
        Err(ReplayError::Unavailable)
    }
}

fn archive_pair(edits: [TransferEdit; 2]) -> Option<Transfer> {
    if edits[0].target == edits[1].target || edits.iter().any(|edit| edit.before == edit.after) {
        return None;
    }
    Some(Transfer {
        id: Uuid::new_v4(),
        edits: Vec::from(edits),
    })
}

unsafe fn archive_edit(handle: u64, before: Str, after: Str) -> Option<TransferEdit> {
    if [before, after].iter().any(|value| {
        value.len > abi::MAX_SAVED_DATA_BYTES || (value.len != 0 && value.ptr.is_null())
    }) {
        return None;
    }
    // SAFETY: the ABI caller borrows both bounded byte images for this call.
    let (before, after) = unsafe { (before.bytes(), after.bytes()) };
    Some(TransferEdit {
        target: Target::Archive(transfer_key_name(handle)?),
        before: Some(before.to_vec()),
        after: Some(after.to_vec()),
    })
}

unsafe extern "C" fn compare_transfer(
    raw: WorldRef,
    source: u64,
    source_before: Str,
    source_after: Str,
    destination: u64,
    destination_before: Str,
    destination_after: Str,
) -> bool {
    let (Some(path), Some(source), Some(destination)) = (
        data_path(raw),
        // SAFETY: the ABI caller borrows the source images for this call.
        unsafe { archive_edit(source, source_before, source_after) },
        // SAFETY: the ABI caller borrows the destination images for this call.
        unsafe { archive_edit(destination, destination_before, destination_after) },
    ) else {
        return false;
    };
    let Some(transfer) = archive_pair([source, destination]) else {
        return false;
    };
    match commit_persisted_archive_transfer(&path, &transfer, &mut ArchiveOnlyStorage) {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(error) => fail_stop(&format!(
            "archive transfer requires restart recovery: {error:?}"
        )),
    }
}

unsafe fn write_value(
    raw: WorldRef,
    handle: u64,
    value: Str,
    owner: Option<&str>,
    committed: bool,
) -> bool {
    if value.len > abi::MAX_SAVED_DATA_BYTES {
        return false;
    }
    let Some(key) = keys().get(&handle).cloned() else {
        return false;
    };
    if let Some(owner) = owner
        && key
            .stored
            .split_once(':')
            .is_none_or(|(registered, _)| registered != owner)
    {
        return false;
    }
    let Some(path) = data_path(raw) else {
        return false;
    };
    // SAFETY: the supplied bytes live through this synchronous write.
    let value = unsafe { value.bytes() };
    let _flush = committed.then(|| FLUSH.lock().unwrap_or_else(PoisonError::into_inner));
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, &path) else {
        return false;
    };
    if !participant_available(&save.values, &key.stored) {
        return false;
    }
    let Some((reserved_keys, reserved_bytes)) = publication_reservation(&save.values) else {
        return false;
    };
    if !save.values.contains_key(&key.stored) && save.values.len() + reserved_keys >= MAX_KEYS {
        return false;
    }
    let current = save.values.get(&key.stored).map_or(0, Vec::len);
    let new_entry_overhead = if save.values.contains_key(&key.stored) {
        0
    } else {
        key.stored.len() + 7 // tag ID + name length + array length
    };
    // Match the actual on-disk NBT byte bound, including metadata and root framing.
    if encoded_size(&save.values) - current + value.len() + new_entry_overhead + reserved_bytes
        > MAX_TOTAL_BYTES
    {
        return false;
    }
    if committed {
        if let Err(error) = replace_committed(&mut save.values, &path, key.stored, value.to_vec()) {
            tracing::error!("moddedmc: cannot commit {}: {error}", path.display());
            return false;
        }
    } else {
        save.values.insert(key.stored, value.to_vec());
    }
    save.dirty = !committed;
    save.revision = save.revision.wrapping_add(1);
    true
}

fn replace_committed(
    values: &mut HashMap<String, Vec<u8>>,
    path: &Path,
    key: String,
    bytes: Vec<u8>,
) -> std::io::Result<()> {
    let previous = values.insert(key.clone(), bytes);
    if let Err(error) = persist(path, values) {
        match previous {
            Some(previous) => values.insert(key, previous),
            None => values.remove(&key),
        };
        return Err(error);
    }
    Ok(())
}

fn checkpoint_key(player: Uuid) -> String {
    format!("{CHECKPOINT_PREFIX}{player}")
}

fn drop_key(id: Uuid) -> String {
    format!("{DROP_PREFIX}{id}")
}

fn transfer_key(id: Uuid) -> String {
    format!("{TRANSFER_PREFIX}{id}")
}

fn transfer_available(values: &HashMap<String, Vec<u8>>, target: &Target) -> bool {
    values
        .iter()
        .filter(|(key, _)| key.starts_with(TRANSFER_PREFIX))
        .all(|(key, bytes)| {
            key.strip_prefix(TRANSFER_PREFIX)
                .and_then(|id| Uuid::parse_str(id).ok())
                .and_then(|id| Transfer::decode(id, bytes))
                .is_some_and(|transfer| {
                    !transfer
                        .edits
                        .iter()
                        .any(|edit| edit.target.overlaps(target))
                })
        })
}

fn target_available(values: &HashMap<String, Vec<u8>>, target: &Target) -> bool {
    match target {
        Target::Player(id)
        | Target::PlayerExperience(id)
        | Target::PlayerInventoryExperience(id)
        | Target::PlayerArrivalVitals(id)
        | Target::PlayerArrival(id)
        | Target::PlayerLiving(id)
        | Target::PlayerVitals(id)
        | Target::PlayerConsumption(id)
        | Target::PlayerFood(id)
        | Target::PlayerMeal(id) => {
            !values.contains_key(&checkpoint_key(*id)) && transfer_available(values, target)
        }
        Target::Entity(id) | Target::Publication(id) | Target::EntityTree { id, .. } => {
            !values.contains_key(&drop_key(*id))
                && transfer_available(values, target)
                && menu_output_available(values, *id)
        }
        Target::PassengerDismount(dismount) => dismount
            .ids()
            .into_iter()
            .all(|id| target_available(values, &Target::Entity(id))),
        Target::Archive(key) => participant_available(values, key),
        Target::Block { .. } | Target::Cell { .. } => transfer_available(values, target),
    }
}

fn menu_output_available(values: &HashMap<String, Vec<u8>>, id: Uuid) -> bool {
    values
        .iter()
        .filter(|(key, _)| key.starts_with(CHECKPOINT_PREFIX))
        .all(|(key, bytes)| {
            key.strip_prefix(CHECKPOINT_PREFIX)
                .and_then(|key| Uuid::parse_str(key).ok())
                .and_then(|player| Journal::decode(player, bytes))
                .is_some_and(|journal| {
                    journal
                        .pending
                        .drops
                        .iter()
                        .all(|drop| drop.id() != Some(id))
                })
        })
}

/// The archive participants commit in the very same replacement as the
/// journal; other participants must be read from authoritative disk storage.
struct TransferStorage<'a, S> {
    values: &'a HashMap<String, Vec<u8>>,
    external: &'a mut S,
}

impl<S: Storage> Storage for TransferStorage<'_, S> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if let Target::Archive(key) = target {
            return Ok(self.values.get(key).cloned());
        }
        if let Target::Publication(id) = target {
            return self.external.read(&Target::Entity(*id));
        }
        self.external.read(target)
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        if matches!(&edit.target, Target::Archive(_) | Target::Publication(_)) {
            // An archive edit that is still at its preimage after the commit
            // is evidence of a corrupt/inconsistent decision file.
            return Err(ReplayError::Stale);
        }
        self.external.apply(edit)
    }
}

/// All external preimages must already have been flushed while the caller
/// holds its participant fences. This is the sole commit point.
fn stage_transfer(
    save: &mut Save,
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
) -> Result<(), ReplayError> {
    let key = transfer_key(transfer.id);
    let encoded = transfer.encode().ok_or(ReplayError::Stale)?;
    if save.values.contains_key(&key)
        || transfer
            .edits
            .iter()
            .any(|edit| !target_available(&save.values, &edit.target))
    {
        return Err(ReplayError::Stale);
    }
    transfer.check_preimages(&mut TransferStorage {
        values: &save.values,
        external,
    })?;
    let mut values = save.values.clone();
    for edit in &transfer.edits {
        if let Target::Archive(key) = &edit.target {
            if let Some(after) = &edit.after {
                values.insert(key.clone(), after.clone());
            } else {
                values.remove(key);
            }
        }
    }
    values.insert(key, encoded);
    // Reserve capacity for the eventual atomic handoff, before debiting anything.
    transfer_retirement(&values, transfer).ok_or(ReplayError::Unavailable)?;
    crash_at("host_before_transfer_commit");
    if !replace_values(save, path, values) {
        return Err(ReplayError::Unavailable);
    }
    crash_at("host_after_transfer_commit");
    Ok(())
}

fn finish_transfer(
    save: &mut Save,
    path: &Path,
    id: Uuid,
    external: &mut impl Storage,
) -> Result<(), ReplayError> {
    let key = transfer_key(id);
    let Some(encoded) = save.values.get(&key) else {
        // A completed decision can be acknowledged repeatedly.
        return Ok(());
    };
    let mut transfer = Transfer::decode(id, encoded).ok_or(ReplayError::Stale)?;
    let values = transfer_retirement(&save.values, &transfer).ok_or(ReplayError::Stale)?;
    // The output is still absent. It must not become visible until all
    // source images have been applied and the decision has been retired.
    for edit in &transfer.edits {
        if let Target::Publication(id) = &edit.target
            && external.read(&Target::Entity(*id))?.is_some()
        {
            return Err(ReplayError::Stale);
        }
    }
    transfer
        .edits
        .retain(|edit| !matches!(edit.target, Target::Publication(_)));
    // Check the archive decision before touching any external participant.
    if transfer.edits.iter().any(|edit| {
        matches!(&edit.target, Target::Archive(key) if save.values.get(key) != edit.after.as_ref())
    }) {
        return Err(ReplayError::Stale);
    }
    transfer.replay(&mut TransferStorage {
        values: &save.values,
        external,
    })?;
    crash_at("host_before_transfer_retirement");
    if !replace_values(save, path, values) {
        return Err(ReplayError::Unavailable);
    }
    Ok(())
}

fn transfer_retirement(
    values: &HashMap<String, Vec<u8>>,
    transfer: &Transfer,
) -> Option<HashMap<String, Vec<u8>>> {
    let mut values = values.clone();
    values.remove(&transfer_key(transfer.id))?;
    for edit in &transfer.edits {
        if let Target::Publication(id) = &edit.target {
            let encoded = edit.after.as_ref()?;
            DropPlan::decode(*id, encoded)?;
            if values.insert(drop_key(*id), encoded.clone()).is_some() {
                return None;
            }
        }
    }
    fits_with_publications(&values).then_some(values)
}

/// Reserve the maximum growth of every pending decision, independent of
/// retirement order. A batch can replace one journal key with many drop keys.
fn publication_reservation(values: &HashMap<String, Vec<u8>>) -> Option<(usize, usize)> {
    let mut keys = 0;
    let mut bytes = 0;
    for (key, encoded) in values {
        let (count, output_bytes) = if let Some(id) = key.strip_prefix(TRANSFER_PREFIX) {
            let transfer = Transfer::decode(Uuid::parse_str(id).ok()?, encoded)?;
            let mut count = 0;
            let mut output_bytes = 0;
            for edit in &transfer.edits {
                if let Target::Publication(id) = edit.target {
                    count += 1;
                    output_bytes += drop_key(id).len() + 7 + edit.after.as_ref()?.len();
                }
            }
            (count, output_bytes)
        } else if let Some(id) = key.strip_prefix(CHECKPOINT_PREFIX) {
            let journal = Journal::decode(Uuid::parse_str(id).ok()?, encoded)?;
            let mut output_bytes = 0;
            for drop in &journal.pending.drops {
                output_bytes += drop_key(drop.id()?).len() + 7 + drop.encode()?.len();
            }
            (journal.pending.drops.len(), output_bytes)
        } else {
            continue;
        };
        keys += count.saturating_sub(1);
        bytes += output_bytes.saturating_sub(key.len() + 7 + encoded.len());
    }
    Some((keys, bytes))
}

fn fits_with_publications(values: &HashMap<String, Vec<u8>>) -> bool {
    publication_reservation(values).is_some_and(|(keys, bytes)| {
        values.len() + keys <= MAX_KEYS && encoded_size(values) + bytes <= MAX_TOTAL_BYTES
    })
}

/// After the commit point, a failed acknowledgement is a pending decision,
/// never an instruction to repeat or roll back the transfer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransferOutcome {
    Rejected(ReplayError),
    CommittedPending(ReplayError),
    Applied,
}

// Live world adapters are added separately; they must hold their mutation
// fences through both phases and fail-stop after CommittedPending.
#[allow(
    dead_code,
    reason = "entry point for the fenced world transfer adapters"
)]
pub fn commit_transfer(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
) -> TransferOutcome {
    commit_transfer_inner(path, transfer, external, false)
}

/// A caller-owned stack must already have a durable archive preimage before
/// offering it to another participant. Check under the same flush fence.
pub fn commit_persisted_archive_transfer(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
) -> TransferOutcome {
    commit_transfer_inner(path, transfer, external, true)
}

fn commit_transfer_inner(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
    require_persisted_archive: bool,
) -> TransferOutcome {
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return TransferOutcome::Rejected(ReplayError::Unavailable);
    };
    if require_persisted_archive && save.dirty {
        let Some(durable) = read_bounded(path)
            .ok()
            .and_then(|bytes| decode(&bytes).ok())
        else {
            return TransferOutcome::Rejected(ReplayError::Unavailable);
        };
        if transfer.edits.iter().any(|edit| {
            matches!(&edit.target, Target::Archive(key) if durable.get(key) != edit.before.as_ref())
        }) {
            return TransferOutcome::Rejected(ReplayError::Stale);
        }
    }
    if let Err(error) = stage_transfer(save, path, transfer, external) {
        return TransferOutcome::Rejected(error);
    }
    match finish_transfer(save, path, transfer.id, external) {
        Ok(()) => TransferOutcome::Applied,
        Err(error) => TransferOutcome::CommittedPending(error),
    }
}

#[allow(
    dead_code,
    reason = "entry point for the startup transfer recovery adapter"
)]
pub fn recover_transfers(path: &Path, external: &mut impl Storage) -> Result<(), ReplayError> {
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return Err(ReplayError::Unavailable);
    };
    let mut targets: Vec<Target> = Vec::new();
    let mut ids = Vec::new();
    for (key, bytes) in &save.values {
        let Some(id) = key.strip_prefix(TRANSFER_PREFIX) else {
            continue;
        };
        let id = Uuid::parse_str(id).map_err(|_| ReplayError::Stale)?;
        let transfer = Transfer::decode(id, bytes).ok_or(ReplayError::Stale)?;
        if transfer
            .edits
            .iter()
            .any(|edit| targets.iter().any(|target| target.overlaps(&edit.target)))
        {
            return Err(ReplayError::Stale);
        }
        targets.extend(transfer.edits.into_iter().map(|edit| edit.target));
        ids.push(id);
    }
    for id in ids {
        finish_transfer(save, path, id, external)?;
    }
    Ok(())
}

fn retire_checkpoint(
    values: &HashMap<String, Vec<u8>>,
    key: &str,
    pending: &Pending,
) -> Option<HashMap<String, Vec<u8>>> {
    let mut values = values.clone();
    values.remove(key)?;
    for drop in &pending.drops {
        let id = drop.id()?;
        let encoded = drop.encode()?;
        DropPlan::decode(id, &encoded)?;
        if !target_available(&values, &Target::Publication(id)) {
            return None;
        }
        if values.insert(drop_key(id), encoded).is_some() {
            return None;
        }
    }
    fits_with_publications(&values).then_some(values)
}

pub fn world_save_path(world: &pumpkin_core::world::World) -> PathBuf {
    world
        .level
        .level_folder
        .root_folder
        .join("moddedmc")
        .join("saved_data.nbt")
}

/// Inspect current foreign archive images. The predicate is pure and must not
/// call back into saved data while this lock is held.
pub fn audit_foreign_archives(
    world: &pumpkin_core::world::World,
    own: u64,
    clear: impl Fn(&[u8]) -> bool,
) -> bool {
    let Some(own) = transfer_key_name(own) else {
        return false;
    };
    let mut all = saves();
    match get_or_load(&mut all, &world_save_path(world)) {
        Loaded::Ready(save) => save
            .values
            .iter()
            .all(|(key, bytes)| key == &own || key.starts_with('@') || clear(bytes)),
        Loaded::Failed => false,
    }
}

/// Called during entity activation. An unreadable archive is never evidence
/// that a publication was acknowledged.
pub fn drop_pending(world: &pumpkin_core::world::World, id: Uuid) -> bool {
    let path = world_save_path(world);
    let mut all = saves();
    match get_or_load(&mut all, &path) {
        Loaded::Ready(save) => {
            save.values.contains_key(&drop_key(id))
                || !transfer_available(&save.values, &Target::Entity(id))
                || !menu_output_available(&save.values, id)
        }
        Loaded::Failed => true,
    }
}

fn acknowledge_drop(path: &Path, key: &str, expected: &[u8]) -> bool {
    acknowledge_drops(path, std::iter::once((key, expected)))
}

fn acknowledge_drops<'a>(
    path: &Path,
    entries: impl Iterator<Item = (&'a str, &'a [u8])> + Clone,
) -> bool {
    crash_at("host_after_drop_entity_persist");
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return false;
    };
    if !entries
        .clone()
        .all(|(key, expected)| save.values.get(key).is_some_and(|bytes| bytes == expected))
    {
        return false;
    }
    let mut values = save.values.clone();
    for (key, _) in entries {
        values.remove(key);
    }
    if !replace_values(save, path, values) {
        return false;
    }
    crash_at("host_after_drop_retirement");
    true
}

type PendingDrop = (String, Vec<u8>, DropPlan);
type ProjectileBatches = std::collections::BTreeMap<Uuid, Vec<PendingDrop>>;

fn pending_drops(
    values: &HashMap<String, Vec<u8>>,
    dimension: &str,
) -> (Vec<PendingDrop>, ProjectileBatches) {
    use crate::journaled_projectiles::{LAUNCH_BATCH_TAG, LAUNCH_ORDER_TAG};

    let mut ordinary = Vec::new();
    let mut batches = ProjectileBatches::new();
    for (key, bytes) in values {
        let Some(id) = key
            .strip_prefix(DROP_PREFIX)
            .and_then(|key| Uuid::parse_str(key).ok())
        else {
            continue;
        };
        let Some(drop) = DropPlan::decode(id, bytes).filter(|drop| drop.dimension == dimension)
        else {
            continue;
        };
        if let Some(id) = drop.record.get_uuid(LAUNCH_BATCH_TAG) {
            batches
                .entry(id)
                .or_default()
                .push((key.clone(), bytes.clone(), drop));
        } else if ordinary.len() < 8 {
            ordinary.push((key.clone(), bytes.clone(), drop));
        }
    }
    for batch in batches.values_mut() {
        batch.sort_unstable_by_key(|(_, _, drop)| drop.record.get_int(LAUNCH_ORDER_TAG));
    }
    (ordinary, batches)
}

/// Publish only decisions whose player/participant checkpoint has already
/// been acknowledged. Never hold archive locks while awaiting world I/O.
pub async fn publish_drops(server: &pumpkin_core::server::Server) {
    for world in server.worlds.load_full().iter() {
        let Some(dimension) = menu_checkpoint::dimension_key(world) else {
            continue;
        };
        let path = world_save_path(world);
        let (pending, batches) = {
            let mut all = saves();
            let Loaded::Ready(save) = get_or_load(&mut all, &path) else {
                continue;
            };
            pending_drops(&save.values, &dimension)
        };
        for (key, bytes, drop) in pending {
            crash_at("host_before_drop_entity_persist");
            world
                .publish_durable_entity(&drop.record, || acknowledge_drop(&path, &key, &bytes))
                .await;
        }
        for batch in batches.into_values().take(8) {
            let records: Vec<_> = batch.iter().map(|(_, _, drop)| &drop.record).collect();
            let entries = batch
                .iter()
                .map(|(key, bytes, _)| (key.as_str(), bytes.as_slice()));
            crash_at("host_before_drop_entity_persist");
            world
                .publish_durable_entities(&records, || acknowledge_drops(&path, entries))
                .await;
        }
    }
}

fn participant_available(values: &HashMap<String, Vec<u8>>, key: &str) -> bool {
    transfer_available(values, &Target::Archive(key.to_owned()))
        && values
            .iter()
            .filter(|(name, _)| name.starts_with(CHECKPOINT_PREFIX))
            .all(|(name, bytes)| {
                name.strip_prefix(CHECKPOINT_PREFIX)
                    .and_then(|name| Uuid::parse_str(name).ok())
                    .and_then(|player| Journal::decode(player, bytes))
                    .is_some_and(|journal| {
                        journal
                            .participant
                            .is_none_or(|(participant, _, _)| participant != key)
                    })
            })
}

fn replace_values(save: &mut Save, path: &Path, values: HashMap<String, Vec<u8>>) -> bool {
    if !fits_with_publications(&values) {
        return false;
    }
    if let Err(error) = persist(path, &values) {
        tracing::error!("moddedmc: cannot commit {}: {error}", path.display());
        return false;
    }
    save.values = values;
    save.dirty = false;
    save.revision = save.revision.wrapping_add(1);
    true
}

pub fn crash_at(boundary: &str) {
    if std::env::var_os("MODDEDMC_CRASH_AT").is_some_and(|value| value == boundary) {
        tracing::error!("moddedmc: injected process termination at {boundary}");
        std::process::abort();
    }
}

pub fn fail_stop(reason: &str) -> ! {
    tracing::error!("moddedmc: durable menu transaction requires restart: {reason}");
    std::process::abort()
}

#[allow(clippy::too_many_lines)] // Keep the durable commit and acknowledgement sequence together.
pub fn commit_menu(raw: WorldRef, pending: &Pending, participant: Option<(String, &[u8])>) -> bool {
    let Some(path) = data_path(raw) else {
        return false;
    };
    // SAFETY: raw is the world borrowed by the live menu callback.
    let Some(server) = (unsafe { content::world(raw) }).and_then(|world| world.server.upgrade())
    else {
        return false;
    };
    // A custom independent world root has a separate archive but shares the
    // server's player file directory. Do not create a checkpoint that login
    // recovery cannot discover.
    if server
        .player_data_storage
        .save_root()
        .is_none_or(|root| root.join("moddedmc").join("saved_data.nbt") != path)
    {
        return false;
    }
    let key = checkpoint_key(pending.player);
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, &path) else {
        return false;
    };
    if !target_available(&save.values, &Target::Player(pending.player)) {
        return false;
    }
    let mut values = save.values.clone();
    let participant = if let Some((name, value)) = participant {
        if !participant_available(&values, &name) {
            return false;
        }
        let before = values
            .insert(name.clone(), value.to_vec())
            .map(|bytes| menu_checkpoint::digest(&bytes));
        Some((name, before, menu_checkpoint::digest(value)))
    } else {
        None
    };
    let journal = Journal {
        pending: Pending {
            player: pending.player,
            before_order: pending.before_order,
            order: pending.order,
            predecessor: pending.predecessor,
            before: pending.before.clone(),
            after: pending.after.clone(),
            nbt: pending.nbt.clone(),
            before_nbt: None,
            trial: pending.trial.clone(),
            drops: pending.drops.clone(),
        },
        participant,
    };
    let Some(encoded) = journal.encode() else {
        return false;
    };
    if Journal::decode(pending.player, &encoded).is_none() {
        return false;
    }
    values.insert(key.clone(), encoded);
    if values.len() > MAX_KEYS
        || encoded_size(&values) > MAX_TOTAL_BYTES
        || retire_checkpoint(&values, &key, pending).is_none()
    {
        return false;
    }
    let Some(before) = pending.before_nbt.clone() else {
        return false;
    };
    if !journal.matches_preimage(&before) {
        return false;
    }
    let Ok(saved_before) = server.player_data_storage.save_menu_preimage(
        &pending.player,
        pending.before_order,
        before,
    ) else {
        return false;
    };
    if !journal.matches_preimage(&saved_before) {
        return false;
    }
    crash_at("host_before_durable_commit");
    if !replace_values(save, &path, values) {
        return false;
    }
    crash_at("host_after_durable_commit");
    let saved = match server.player_data_storage.save_menu_snapshot(
        &pending.player,
        Some(pending.order),
        pending.nbt.clone(),
    ) {
        Ok(saved) => saved,
        Err(error) => fail_stop(&error.to_string()),
    };
    if !journal.acknowledges(&saved) {
        fail_stop("player file does not acknowledge the committed after-image");
    }
    crash_at("host_before_checkpoint_retirement");
    let Some(values) = retire_checkpoint(&save.values, &key, pending) else {
        fail_stop("cannot transfer acknowledged world drops");
    };
    if !replace_values(save, &path, values) {
        fail_stop("cannot retire acknowledged checkpoint");
    }
    true
}

pub fn recover_menu(
    storage: &ServerPlayerData,
    root: &Path,
    player: &Uuid,
    data: Option<NbtCompound>,
) -> Result<Option<NbtCompound>, PlayerDataError> {
    let path = root.join("moddedmc").join("saved_data.nbt");
    let key = checkpoint_key(*player);
    let invalid = || PlayerDataError::Nbt("invalid or stale native menu checkpoint".into());
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, &path) else {
        return Err(invalid());
    };
    if !transfer_available(&save.values, &Target::Player(*player)) {
        return Err(invalid());
    }
    let Some(encoded) = save.values.get(&key) else {
        if data
            .as_ref()
            .is_some_and(|data| menu_checkpoint::metadata(data).is_none())
        {
            return Err(invalid());
        }
        return Ok(data);
    };
    let journal = Journal::decode(*player, encoded).ok_or_else(invalid)?;
    if let Some((name, _, after)) = &journal.participant
        && save
            .values
            .get(name)
            .is_none_or(|bytes| menu_checkpoint::digest(bytes) != *after)
    {
        return Err(invalid());
    }
    let saved = if let Some(data) = data.as_ref().filter(|data| journal.acknowledges(data)) {
        data.clone()
    } else {
        if data
            .as_ref()
            .is_none_or(|data| !journal.matches_preimage(data))
        {
            return Err(invalid());
        }
        let saved = storage.save_menu_snapshot(player, None, journal.pending.nbt.clone())?;
        if !journal.acknowledges(&saved) {
            return Err(invalid());
        }
        saved
    };
    let values = retire_checkpoint(&save.values, &key, &journal.pending).ok_or_else(invalid)?;
    if !replace_values(save, &path, values) {
        return Err(invalid());
    }
    Ok(Some(saved))
}

fn encoded_size(values: &HashMap<String, Vec<u8>>) -> usize {
    4 + values
        .iter()
        .map(|(key, data)| key.len() + 7 + data.len())
        .sum::<usize>()
}

fn encode(values: &HashMap<String, Vec<u8>>) -> Vec<u8> {
    let mut compound = NbtCompound::new();
    for (name, bytes) in values {
        compound.child_tags.insert(
            name.clone().into(),
            NbtTag::ByteArray(bytes.iter().map(|&b| b as i8).collect::<Vec<_>>().into()),
        );
    }
    Nbt::from(compound).write_canonical().to_vec()
}

fn persist(path: &Path, values: &HashMap<String, Vec<u8>>) -> std::io::Result<()> {
    let data = encode(values);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let nonce = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("nbt.{}.{}.tmp", std::process::id(), nonce));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Flush dirty snapshots on world save and shutdown; concurrent writes stay marked dirty.
pub fn flush_all() {
    let _guard = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let snapshots: Vec<_> = {
        let all = saves();
        all.iter()
            .filter_map(|(path, loaded)| match loaded {
                Loaded::Ready(save) if save.dirty => {
                    Some((path.clone(), save.revision, save.values.clone()))
                }
                Loaded::Ready(_) | Loaded::Failed => None,
            })
            .collect()
    };
    for (path, revision, values) in snapshots {
        match persist(&path, &values) {
            Ok(()) => {
                let mut all = saves();
                if let Some(Loaded::Ready(save)) = all.get_mut(&path)
                    && save.revision == revision
                {
                    save.dirty = false;
                }
            }
            Err(error) => tracing::error!("moddedmc: cannot save {}: {error}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn content_cell_replacement_recovers_owner_and_cell_once() -> std::io::Result<()> {
        let stack = |count| ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
        let archive_image = |count| Nbt::from(stack(count)).write_canonical().to_vec();
        let cell_image = |name: &str, count: Option<u8>| {
            let mut state = NbtCompound::new();
            state.put_string("Name", name.into());
            let mut cell = NbtCompound::new();
            cell.put_compound("state", state);
            if let Some(count) = count {
                let mut entity = NbtCompound::new();
                entity.put_string("id", name.into());
                entity.put_int("x", 1);
                entity.put_int("y", 64);
                entity.put_int("z", 2);
                entity.put_compound("stack", stack(count));
                cell.put_compound("entity", entity);
            }
            Nbt::from(cell).write_canonical().to_vec()
        };
        // Replace a container with a fuller one, or remove it and credit its contents.
        for (destination, owner_new, cell_new) in [
            ("fixture:replacement", 4, Some(5)),
            ("minecraft:air", 9, None),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-cell-replace-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:inventory";
            let target = Target::Cell {
                dimension: "world".into(),
                pos: [1, 64, 2],
            };
            let owner_before = archive_image(7);
            let owner_after = archive_image(owner_new);
            let cell_before = cell_image("fixture:container", Some(2));
            let cell_after = cell_image(destination, cell_new);
            persist(
                &path,
                &HashMap::from([(owner.into(), owner_before.clone())]),
            )?;
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), cell_before.clone())]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            let archive = TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(owner_before.clone()),
                after: Some(owner_after.clone()),
            };
            let cell = TransferEdit {
                target: target.clone(),
                before: Some(cell_before.clone()),
                after: Some(cell_after.clone()),
            };
            let mut stale = archive.clone();
            stale.before = Some(archive_image(1));
            assert_eq!(
                crate::content::commit_content_entity_replacement(
                    &path,
                    stale,
                    cell.clone(),
                    &mut disk
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            let mut stale = cell.clone();
            stale.before = Some(cell_image("fixture:container", Some(1)));
            assert_eq!(
                crate::content::commit_content_entity_replacement(
                    &path,
                    archive.clone(),
                    stale,
                    &mut disk
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], owner_before);
            assert_eq!(disk.read(&target), Ok(Some(cell_before.clone())));
            assert_eq!(
                crate::content::commit_content_entity_replacement(
                    &path,
                    archive.clone(),
                    cell.clone(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(staged[owner], owner_after);
            assert_eq!(staged.len(), 2);
            assert_eq!(disk.read(&target), Ok(Some(cell_before)));
            assert_eq!(disk.writes, 0);
            // Restart with the persisted decision and unchanged external cell.
            saves().remove(&path);
            let mut restarted = DiskImages {
                values: disk.values,
                ..DiskImages::default()
            };
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(restarted.writes, 1);
            assert_eq!(
                crate::content::commit_content_entity_replacement(
                    &path,
                    archive,
                    cell,
                    &mut restarted
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled, HashMap::from([(owner.into(), owner_after)]));
            let recovered = restarted.read(&target).unwrap().unwrap();
            assert_eq!(recovered, cell_after);
            let owner_stack = crate::content::read_nbt(&settled[owner]).unwrap();
            let cell_tag = crate::content::read_nbt(&recovered).unwrap();
            let cell_count = cell_tag.get_compound("entity").map_or(0, |entity| {
                let cell_stack = entity.get_compound("stack").unwrap();
                assert_eq!(owner_stack.get_string("id"), cell_stack.get_string("id"));
                cell_stack.get_int("count").unwrap()
            });
            assert_eq!(owner_stack.get_int("count").unwrap() + cell_count, 9);
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn content_cell_cas_recovers_owner_and_cell_once() -> std::io::Result<()> {
        let stack = |count| ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
        let archive_image = |count| Nbt::from(stack(count)).write_canonical().to_vec();
        let cell_image = |count| {
            let mut entity = NbtCompound::new();
            entity.put_string("id", "fixture:container".into());
            entity.put_int("x", 1);
            entity.put_int("y", 64);
            entity.put_int("z", 2);
            entity.put_compound("stack", stack(count));
            let mut state = NbtCompound::new();
            state.put_string("Name", "fixture:container".into());
            let mut cell = NbtCompound::new();
            cell.put_compound("state", state);
            cell.put_compound("entity", entity);
            Nbt::from(cell).write_canonical().to_vec()
        };
        // Both insertion and extraction use the same direct CAS route.
        for (owner_old, cell_old, owner_new, cell_new) in [(7, 2, 4, 5), (4, 5, 7, 2)] {
            let root = std::env::temp_dir().join(format!("mmc-cell-cas-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:inventory";
            let target = Target::Cell {
                dimension: "world".into(),
                pos: [1, 64, 2],
            };
            let owner_before = archive_image(owner_old);
            let owner_after = archive_image(owner_new);
            let cell_before = cell_image(cell_old);
            let cell_after = cell_image(cell_new);
            persist(
                &path,
                &HashMap::from([(owner.into(), owner_before.clone())]),
            )?;
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), cell_before.clone())]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            let archive = TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(owner_before.clone()),
                after: Some(owner_after.clone()),
            };
            let cell = TransferEdit {
                target: target.clone(),
                before: Some(cell_before.clone()),
                after: Some(cell_after.clone()),
            };
            let mut stale = archive.clone();
            stale.before = Some(archive_image(1));
            assert_eq!(
                crate::content::commit_content_entity_archive(
                    &path,
                    stale,
                    cell.clone(),
                    &mut disk
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            let mut stale = cell.clone();
            stale.before = Some(cell_image(1));
            assert_eq!(
                crate::content::commit_content_entity_archive(
                    &path,
                    archive.clone(),
                    stale,
                    &mut disk
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], owner_before);
            assert_eq!(disk.read(&target), Ok(Some(cell_before.clone())));
            assert_eq!(
                crate::content::commit_content_entity_archive(
                    &path,
                    archive.clone(),
                    cell.clone(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(staged[owner], owner_after);
            assert_eq!(staged.len(), 2);
            assert_eq!(disk.read(&target), Ok(Some(cell_before)));
            assert_eq!(disk.writes, 0);
            // Restart with only the persisted archive decision and external images.
            saves().remove(&path);
            let mut restarted = DiskImages {
                values: disk.values,
                ..DiskImages::default()
            };
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(restarted.writes, 1);
            assert_eq!(
                crate::content::commit_content_entity_archive(&path, archive, cell, &mut restarted),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled, HashMap::from([(owner.into(), owner_after)]));
            let recovered = restarted.read(&target).unwrap().unwrap();
            assert_eq!(recovered, cell_after);
            let owner_stack = crate::content::read_nbt(&settled[owner]).unwrap();
            let cell_tag = crate::content::read_nbt(&recovered).unwrap();
            let cell_stack = cell_tag
                .get_compound("entity")
                .unwrap()
                .get_compound("stack")
                .unwrap();
            assert_eq!(owner_stack.get_string("id"), cell_stack.get_string("id"));
            assert_eq!(
                owner_stack.get_int("count").unwrap() + cell_stack.get_int("count").unwrap(),
                i32::from(owner_old + cell_old)
            );
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    use super::{ReplayError, Storage, Target, Transfer, TransferEdit, TransferOutcome};
    use super::{checkpoint_key, participant_available, recover_menu, saves};
    use super::{decode, encode, encoded_size, persist, replace_committed, valid_name};
    use crate::menu_checkpoint::fixture_journal;
    use crate::menu_checkpoint::transfer::passenger::{DismountLayout, DismountTarget};
    use crate::menu_checkpoint::{Image, transfer::player::PlayerStorage};
    use pumpkin_core::{
        data::player_server::ServerPlayerData, entity::player::PlayerInventoryDrop,
    };
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
    use std::collections::HashMap;
    use std::{path::Path, time::Duration};
    use uuid::Uuid;

    #[derive(Default)]
    struct DiskImages {
        values: HashMap<Target, Vec<u8>>,
        writes: usize,
        fail_after: Option<usize>,
    }

    impl Storage for DiskImages {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            Ok(self.values.get(target).cloned())
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if self.fail_after == Some(self.writes) {
                return Err(ReplayError::Unavailable);
            }
            if self.read(&edit.target)? != edit.before {
                return Err(ReplayError::Stale);
            }
            if let Some(value) = &edit.after {
                self.values.insert(edit.target.clone(), value.clone());
            } else {
                self.values.remove(&edit.target);
            }
            self.writes += 1;
            Ok(())
        }
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn falling_landing_replays_only_missing_participants() -> std::io::Result<()> {
        let actor_target = Target::Entity(Uuid::new_v4());
        let cell_target = Target::Cell {
            dimension: String::new(),
            pos: [1, 60, 2],
        };
        let archive_key = "fixture:claims";
        let old = b"two private claims at y=64".to_vec();
        let new = b"two private claims at y=60".to_vec();
        let payload = b"exact falling actor image".to_vec();
        let empty = b"air".to_vec();
        let landed = b"same custom block entity at y=60".to_vec();
        let archive = TransferEdit {
            target: Target::Archive(archive_key.into()),
            before: Some(old.clone()),
            after: Some(new.clone()),
        };
        let actor = TransferEdit {
            target: actor_target.clone(),
            before: Some(payload.clone()),
            after: None,
        };
        let cell = TransferEdit {
            target: cell_target.clone(),
            before: Some(empty.clone()),
            after: Some(landed.clone()),
        };
        for fail_after in [0, 1] {
            let root = std::env::temp_dir().join(format!("mmc-fall-replay-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            persist(&path, &HashMap::from([(archive_key.into(), old.clone())]))?;
            let mut disk = DiskImages {
                values: HashMap::from([
                    (actor_target.clone(), payload.clone()),
                    (cell_target.clone(), empty.clone()),
                ]),
                fail_after: Some(fail_after),
                ..DiskImages::default()
            };
            for stale in [
                crate::falling_blocks::landing_transfer(
                    TransferEdit {
                        before: Some(vec![1]),
                        ..actor.clone()
                    },
                    cell.clone(),
                    Some(archive.clone()),
                ),
                crate::falling_blocks::landing_transfer(
                    actor.clone(),
                    TransferEdit {
                        before: Some(vec![1]),
                        ..cell.clone()
                    },
                    Some(archive.clone()),
                ),
                crate::falling_blocks::landing_transfer(
                    actor.clone(),
                    cell.clone(),
                    Some(TransferEdit {
                        before: Some(vec![1]),
                        ..archive.clone()
                    }),
                ),
            ] {
                assert_eq!(
                    super::commit_persisted_archive_transfer(&path, &stale, &mut disk),
                    TransferOutcome::Rejected(ReplayError::Stale)
                );
            }
            assert_eq!(disk.writes, 0);
            assert_eq!(decode(&std::fs::read(&path)?).unwrap()[archive_key], old);
            let transfer = crate::falling_blocks::landing_transfer(
                actor.clone(),
                cell.clone(),
                Some(archive.clone()),
            );
            assert_eq!(
                super::commit_persisted_archive_transfer(&path, &transfer, &mut disk),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, fail_after);
            saves().remove(&path);
            disk.fail_after = None;
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, 2);
            assert_eq!(disk.read(&actor_target), Ok(None));
            assert_eq!(disk.read(&cell_target), Ok(Some(landed.clone())));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(archive_key.into(), new.clone())])
            );
            assert_eq!(
                super::commit_persisted_archive_transfer(&path, &transfer, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    fn dismount_transfer_fixture(layout: DismountLayout) -> Transfer {
        let target = DismountTarget {
            layout,
            dimension: "world".into(),
            source: [0, -1],
            destination: [1, -1],
            vehicle: Uuid::from_u128(2),
            passenger: Uuid::from_u128(3),
        };
        let record = |id, kind: &str, x, z| {
            let mut entity = NbtCompound::new();
            entity.put_uuid("UUID", id);
            entity.put_string("id", kind.into());
            entity.put_list(
                "Pos",
                vec![NbtTag::Double(x), NbtTag::Double(64.0), NbtTag::Double(z)],
            );
            entity
        };
        let cart = record(target.vehicle, "minecraft:interaction", 0.5, -0.5);
        let horse = record(target.passenger, "minecraft:horse", 16.5, -0.5);
        let mut before = NbtCompound::new();
        let mut source = cart.clone();
        if let DismountLayout::Saved {
            prior: Some([x, z]),
        } = layout
        {
            let prior = record(
                target.passenger,
                "minecraft:horse",
                f64::from(x) * 16.0 + 0.5,
                f64::from(z) * 16.0 + 0.5,
            );
            before.put_compound("detached", prior);
        } else {
            let mut mounted = record(target.passenger, "minecraft:horse", 0.5, -0.5);
            mounted.put_int("moddedmc_seat", 1);
            source.put_list("Passengers", vec![NbtTag::Compound(mounted)]);
        }
        before.put_compound("vehicle", source);
        let mut after = NbtCompound::new();
        after.put_compound("vehicle", cart);
        after.put_compound("detached", horse);
        Transfer {
            id: Uuid::from_u128(1),
            edits: vec![TransferEdit {
                target: Target::PassengerDismount(target),
                before: Some(Nbt::from(before).write_canonical().to_vec()),
                after: Some(Nbt::from(after).write_canonical().to_vec()),
            }],
        }
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn passenger_dismount_journal_finishes_and_recovers_v1_chunk_layouts() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-dismount-layout-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        for layout in [
            DismountLayout::Legacy,
            DismountLayout::Saved { prior: None },
            DismountLayout::Saved {
                prior: Some([-1, -1]),
            },
        ] {
            let transfer = dismount_transfer_fixture(layout);
            let edit = &transfer.edits[0];
            let new_disk = || DiskImages {
                values: HashMap::from([(edit.target.clone(), edit.before.clone().unwrap())]),
                ..DiskImages::default()
            };
            let mut live = new_disk();
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut live),
                TransferOutcome::Applied,
                "{layout:?}"
            );
            assert_eq!(live.writes, 1);
            assert_eq!(live.read(&edit.target), Ok(edit.after.clone()));
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());

            let mut restarting = new_disk();
            let super::Loaded::Ready(mut save) = super::load(&path) else {
                return Err(std::io::Error::other("could not load dismount journal"));
            };
            super::stage_transfer(&mut save, &path, &transfer, &mut restarting).unwrap();
            drop(save);
            let staged = decode(&std::fs::read(&path)?).unwrap();
            let encoded = &staged[&super::transfer_key(transfer.id)];
            assert_eq!(Some(encoded), transfer.encode().as_ref());
            assert_eq!(Transfer::decode(transfer.id, encoded), Some(transfer));
            assert_eq!(restarting.writes, 0);
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut restarting), Ok(()));
                assert_eq!(restarting.writes, 1);
                assert_eq!(restarting.values, live.values);
                assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
            }
        }
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn passenger_dismount_journal_rejects_malformed_v1_targets() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-dismount-malformed-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let transfer = dismount_transfer_fixture(DismountLayout::Saved {
            prior: Some([-1, -1]),
        });
        let encoded = transfer.encode().unwrap();
        let payload = crate::content::read_nbt(&encoded[..encoded.len() - 32]).unwrap();
        let key = super::transfer_key(transfer.id);
        for (field, tag) in [
            ("chunks", NbtTag::IntArray(vec![0, -1, 1, -1, -1])),
            ("chunks", NbtTag::IntArray(vec![0, -1, 1, -1, -1, -1, 0])),
            ("kind", NbtTag::String("passenger_dismount".into())),
            ("passenger", NbtTag::IntArray(vec![0, 0, 0, 3, 0, 0])),
            ("vehicle", NbtTag::IntArray(vec![0, 0, 0, 2, 0, 0])),
            ("id", NbtTag::IntArray(vec![0, 0, 0, 1, 0, 0])),
        ] {
            let mut decision = payload.clone();
            if field == "id" {
                decision.put(field, tag);
            } else {
                let mut edit = decision.get_list("edits").unwrap()[0]
                    .extract_compound()
                    .unwrap()
                    .clone();
                let mut target = edit.get_compound("target").unwrap().clone();
                target.put(field, tag);
                edit.put_compound("target", target);
                decision.put_list("edits", vec![NbtTag::Compound(edit)]);
            }
            let mut malformed = Nbt::from(decision).write_canonical().to_vec();
            malformed.extend_from_slice(&crate::menu_checkpoint::digest(&malformed));
            assert!(
                Transfer::decode(transfer.id, &malformed).is_none(),
                "{field}"
            );
            let values = HashMap::from([(key.clone(), malformed)]);
            persist(&path, &values)?;
            let super::Loaded::Ready(mut save) = super::load(&path) else {
                return Err(std::io::Error::other(
                    "could not load malformed dismount journal",
                ));
            };
            let edit = &transfer.edits[0];
            let mut disk = DiskImages {
                values: HashMap::from([(edit.target.clone(), edit.before.clone().unwrap())]),
                ..DiskImages::default()
            };
            assert_eq!(
                super::finish_transfer(&mut save, &path, transfer.id, &mut disk),
                Err(ReplayError::Stale),
                "{field}"
            );
            saves().remove(&path);
            assert_eq!(
                super::recover_transfers(&path, &mut disk),
                Err(ReplayError::Stale),
                "{field}"
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(disk.read(&edit.target), Ok(edit.before.clone()));
            assert_eq!(decode(&std::fs::read(&path)?).unwrap(), values);
        }
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    struct DeathDropDisk<'a> {
        root: &'a Path,
        source: Uuid,
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn large_archive_cart_discard_recovers_without_losing_other_rows() -> std::io::Result<()> {
        let limit = moddedmc_api::abi::MAX_SAVED_DATA_BYTES;
        let mut rows = NbtCompound::new();
        for index in 0..32i8 {
            rows.put(
                &format!("unrelated_{index:02}"),
                NbtTag::ByteArray(vec![index; limit / 32 - 64].into()),
            );
        }
        rows.put("cart", NbtTag::ByteArray(vec![1, 2, 3].into()));
        rows.put("padding", NbtTag::ByteArray(Box::new([])));
        let padding = limit - Nbt::from(rows.clone()).write_canonical().len();
        rows.put("padding", NbtTag::ByteArray(vec![0; padding].into()));
        let before = Nbt::from(rows.clone()).write_canonical().to_vec();
        rows.child_tags.remove("cart");
        let after = Nbt::from(rows).write_canonical().to_vec();
        assert_eq!(before.len(), limit);
        assert!(after.len() > limit / 2);

        let source = Uuid::new_v4();
        let owner = "fixture:cart_claims";
        let root = std::env::temp_dir().join(format!("mmc-large-claims-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (journal, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let plan = &journal.pending.drops[0];
        let mut cart = NbtCompound::new();
        cart.put_uuid("UUID", source);
        cart.put_string("id", "minecraft:chest_minecart".into());
        cart.put(
            "Items",
            NbtTag::List(vec![NbtTag::Compound(
                plan.record.get_compound("Item").unwrap().clone(),
            )]),
        );
        let cart =
            crate::menu_checkpoint::transfer::entity::encode("world", source, &cart).unwrap();
        let transfer = crate::entities::discard_drop_transfer(
            TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(before.clone()),
                after: Some(after.clone()),
            },
            source,
            cart.clone(),
            std::slice::from_ref(plan),
        )
        .unwrap();
        assert!(transfer.encode().unwrap().len() > 2 * limit);
        persist(&path, &HashMap::from([(owner.into(), before)]))?;
        std::fs::write(root.join(source.to_string()), &cart)?;
        let mut disk = DeathDropDisk {
            root: &root,
            source,
        };

        // Simulate stopping after the archive and decision hit disk, before touching the cart.
        let super::Loaded::Ready(mut save) = super::load(&path) else {
            return Err(std::io::Error::other("could not load large claims fixture"));
        };
        save.values.get_mut(owner).unwrap()[limit / 2] ^= 1;
        assert_eq!(
            super::stage_transfer(&mut save, &path, &transfer, &mut disk),
            Err(ReplayError::Stale)
        );
        save.values.get_mut(owner).unwrap()[limit / 2] ^= 1;
        super::stage_transfer(&mut save, &path, &transfer, &mut disk).unwrap();
        drop(save);
        let output = super::drop_key(plan.id().unwrap());
        let staged = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(staged[owner], after);
        assert!(staged.contains_key(&super::transfer_key(transfer.id)));
        assert!(!staged.contains_key(&output));
        assert_eq!(disk.read(&Target::Entity(source)), Ok(Some(cart)));
        drop(staged);

        let settled = HashMap::from([(owner.into(), after), (output, plan.encode().unwrap())]);
        for _ in 0..2 {
            saves().remove(&path);
            super::recover_transfers(&path, &mut disk).unwrap();
            assert_eq!(decode(&std::fs::read(&path)?).unwrap(), settled);
            assert_eq!(disk.read(&Target::Entity(source)), Ok(None));
        }
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn large_archive_journal_reader_recovers_legacy_v1() -> std::io::Result<()> {
        // A v1 record with an archive already committed and an entity still present.
        let mut encoded = b"\x0a\0\0\x09\0\x05edits\x0a\0\0\0\x02\
            \x07\0\x05after\0\0\0\x01\x02\x07\0\x06before\0\0\0\x01\x01\
            \x0a\0\x06target\x08\0\x03key\0\x0dfixture:claim\x08\0\x04kind\0\x07archive\0\0\
            \x07\0\x06before\0\0\0\x01\x03\x0a\0\x06target\
            \x0b\0\x02id\0\0\0\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x02\
            \x08\0\x04kind\0\x06entity\0\0\
            \x0b\0\x02id\0\0\0\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\
            \x03\0\x07version\0\0\0\x01\0"
            .to_vec();
        encoded.extend_from_slice(&crate::menu_checkpoint::digest(&encoded));
        let root = std::env::temp_dir().join(format!("mmc-legacy-claims-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let mut values = HashMap::from([("fixture:claim".into(), vec![2])]);
        values.insert(super::transfer_key(Uuid::from_u128(1)), encoded);
        persist(&path, &values)?;
        let mut disk = DiskImages {
            values: HashMap::from([(Target::Entity(Uuid::from_u128(2)), vec![3])]),
            ..DiskImages::default()
        };
        for _ in 0..2 {
            saves().remove(&path);
            super::recover_transfers(&path, &mut disk).unwrap();
            assert_eq!(disk.writes, 1);
            assert!(disk.values.is_empty());
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([("fixture:claim".into(), vec![2])])
            );
        }
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    fn large_archive_oversized_ordinary_value_is_rejected() {
        let limit = moddedmc_api::abi::MAX_SAVED_DATA_BYTES;
        let values = HashMap::from([("fixture:claims".into(), vec![0; limit + 1])]);
        assert!(decode(&encode(&values)).is_err());
    }

    impl Storage for DeathDropDisk<'_> {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            let Target::Entity(id) = target else {
                return Err(ReplayError::Unavailable);
            };
            match std::fs::read(self.root.join(id.to_string())) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(ReplayError::Unavailable),
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if edit.target != Target::Entity(self.source)
                || edit.after.is_some()
                || self.read(&edit.target)? != edit.before
            {
                return Err(ReplayError::Stale);
            }
            std::fs::remove_file(self.root.join(self.source.to_string()))
                .map_err(|_| ReplayError::Unavailable)
        }
    }

    #[test]
    #[ignore = "subprocess for mob death drop crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn mob_death_drops_crash_child() -> std::io::Result<()> {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let source =
            Uuid::parse_str(&std::env::var("MODDEDMC_TEST_DEATH_SOURCE").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
        let _ = super::commit_persisted_archive_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut DeathDropDisk {
                root: &root,
                source,
            },
        );
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn actor_discard_archive_and_drops_recover_together() -> std::io::Result<()> {
        let source = Uuid::new_v4();
        let target = Target::Entity(source);
        let (journal, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let plan = journal.pending.drops[0].clone();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", source);
        record.put_string("id", "minecraft:donkey".into());
        record.put(
            "Items",
            NbtTag::List(vec![NbtTag::Compound(
                plan.record.get_compound("Item").unwrap().clone(),
            )]),
        );
        let before =
            crate::menu_checkpoint::transfer::entity::encode("world", source, &record).unwrap();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-actor-discard-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:actor_claim";
            let transfer = crate::entities::discard_drop_transfer(
                TransferEdit {
                    target: Target::Archive(owner.into()),
                    before: None,
                    after: Some(vec![1]),
                },
                source,
                before.clone(),
                std::slice::from_ref(&plan),
            )
            .unwrap();
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join(source.to_string()), &before)?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::mob_death_drops_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_TEST_DEATH_SOURCE", source.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!child.status.success(), "{child:?}");
            assert_ne!(child.status.code(), Some(101), "{child:?}");
            let id = plan.id().unwrap();
            let key = super::drop_key(id);
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert!(!staged.contains_key(&key));
            let mut disk = DeathDropDisk {
                root: &root,
                source,
            };
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                let settled = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(disk.read(&target), Ok((!committed).then(|| before.clone())));
                assert_eq!(settled.get(owner), committed.then_some(&vec![1]));
                assert_eq!(settled.len(), if committed { 2 } else { 0 });
                if committed {
                    assert_eq!(
                        super::DropPlan::decode(id, &settled[&key]).unwrap().record,
                        plan.record
                    );
                }
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn mob_death_drops_conserve_inventory_across_crash_and_restart() -> std::io::Result<()> {
        let source = Uuid::new_v4();
        let target = Target::Entity(source);
        let (first, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let (second, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let plans = [
            first.pending.drops[0].clone(),
            second.pending.drops[0].clone(),
        ];
        let mut mob = NbtCompound::new();
        mob.put_uuid("UUID", source);
        mob.put_string("id", "minecraft:donkey".into());
        mob.put("Health", NbtTag::Float(0.0));
        mob.put(
            "Items",
            NbtTag::List(
                plans
                    .iter()
                    .map(|plan| NbtTag::Compound(plan.record.get_compound("Item").unwrap().clone()))
                    .collect(),
            ),
        );
        let before =
            crate::menu_checkpoint::transfer::entity::encode("world", source, &mob).unwrap();
        let total: i32 = mob
            .get_list("Items")
            .unwrap()
            .iter()
            .map(|stack| stack.extract_compound().unwrap().get_int("count").unwrap())
            .sum();
        for (boundary, committed, removed) in [
            ("host_before_transfer_commit", false, false),
            ("host_after_transfer_commit", true, false),
            ("host_before_transfer_retirement", true, true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-mob-death-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let transfer =
                crate::entities::death_drop_transfer(source, before.clone(), &plans).unwrap();
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join(source.to_string()), &before)?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::mob_death_drops_crash_child",
                    "--nocapture",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_TEST_DEATH_SOURCE", source.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                staged.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            assert!(
                plans
                    .iter()
                    .all(|plan| !staged.contains_key(&super::drop_key(plan.id().unwrap())))
            );
            let mut disk = DeathDropDisk {
                root: &root,
                source,
            };
            assert_eq!(disk.read(&target), Ok((!removed).then(|| before.clone())));
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&target), Ok((!committed).then(|| before.clone())));
            if !committed {
                // A restarted corpse still owns its complete inventory and can retry.
                assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
                assert_eq!(
                    super::commit_transfer(&path, &transfer, &mut disk),
                    TransferOutcome::Applied
                );
            }
            assert_eq!(disk.read(&target), Ok(None));
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled.len(), plans.len());
            let mut ground = 0;
            for plan in &plans {
                let id = plan.id().unwrap();
                let key = super::drop_key(id);
                let pending = &settled[&key];
                let drop = super::DropPlan::decode(id, pending).unwrap();
                assert_eq!(drop.record, plan.record);
                ground += drop
                    .record
                    .get_compound("Item")
                    .unwrap()
                    .get_int("count")
                    .unwrap();
                assert_eq!(disk.read(&Target::Entity(id)), Ok(None));
                std::fs::write(root.join(id.to_string()), pending)?;
                assert!(super::acknowledge_drop(&path, &key, pending));
                assert!(!super::acknowledge_drop(&path, &key, pending));
            }
            assert_eq!(ground, total);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(disk.read(&target), Ok(None));
            for plan in &plans {
                let id = plan.id().unwrap();
                assert_eq!(disk.read(&Target::Entity(id)), Ok(plan.encode()));
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    struct BreakDropDisk<'a> {
        root: &'a Path,
        cell: &'a Target,
    }

    impl Storage for BreakDropDisk<'_> {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            let path = if target == self.cell {
                self.root.join("cell")
            } else if let Target::Entity(id) = target {
                self.root.join(id.to_string())
            } else {
                return Err(ReplayError::Unavailable);
            };
            match std::fs::read(path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(ReplayError::Unavailable),
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if &edit.target != self.cell || self.read(&edit.target)? != edit.before {
                return Err(ReplayError::Stale);
            }
            let bytes = edit.after.as_ref().ok_or(ReplayError::Stale)?;
            let path = self.root.join("cell");
            std::fs::write(&path, bytes).map_err(|_| ReplayError::Unavailable)?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .and_then(|file| file.sync_all())
                .map_err(|_| ReplayError::Unavailable)
        }
    }

    #[test]
    #[ignore = "subprocess for block break crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn break_drops_crash_child() -> std::io::Result<()> {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
        let cell = &transfer.edits.last().unwrap().target;
        let _ = super::commit_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut BreakDropDisk { root: &root, cell },
        );
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn block_break_drops_conserve_items_across_crash_and_restart() -> std::io::Result<()> {
        let target = Target::Cell {
            dimension: "dimensions/minecraft/overworld".into(),
            pos: [10, 100, -21],
        };
        let (first, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let (second, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
        let plans = [
            first.pending.drops[0].clone(),
            second.pending.drops[0].clone(),
        ];
        let mut entity = NbtCompound::new();
        entity.put_string("id", "fixture:container".into());
        entity.put_int("x", 10);
        entity.put_int("y", 100);
        entity.put_int("z", -21);
        entity.put(
            "Items",
            NbtTag::List(
                plans
                    .iter()
                    .map(|plan| NbtTag::Compound(plan.record.get_compound("Item").unwrap().clone()))
                    .collect(),
            ),
        );
        let mut state = NbtCompound::new();
        state.put_string("Name", "fixture:container".into());
        let mut cell = NbtCompound::new();
        cell.put_compound("state", state);
        cell.put_compound("entity", entity);
        let before = Nbt::from(cell).write_canonical().to_vec();
        let mut state = NbtCompound::new();
        state.put_string("Name", "minecraft:air".into());
        let mut cell = NbtCompound::new();
        cell.put_compound("state", state);
        let after = Nbt::from(cell).write_canonical().to_vec();
        for (boundary, committed, cell_applied) in [
            ("host_before_transfer_commit", false, false),
            ("host_after_transfer_commit", true, false),
            ("host_before_transfer_retirement", true, true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-break-drops-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let transfer = crate::block_output::cell_drop_transfer(
                TransferEdit {
                    target: target.clone(),
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                },
                None,
                &plans,
            )
            .unwrap();
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join("cell"), &before)?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::break_drops_crash_child",
                    "--nocapture",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                staged.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            assert_eq!(
                &std::fs::read(root.join("cell"))?,
                if cell_applied { &after } else { &before }
            );
            assert!(
                plans
                    .iter()
                    .all(|plan| !staged.contains_key(&super::drop_key(plan.id().unwrap())))
            );
            let mut disk = BreakDropDisk {
                root: &root,
                cell: &target,
            };
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled.len(), if committed { plans.len() } else { 0 });
            assert_eq!(
                &std::fs::read(root.join("cell"))?,
                if committed { &after } else { &before }
            );
            let mut ground_count = 0;
            for plan in &plans {
                let id = plan.id().unwrap();
                let key = super::drop_key(id);
                if committed {
                    let pending = &settled[&key];
                    let drop = super::DropPlan::decode(id, pending).unwrap();
                    assert_eq!(drop.record, plan.record);
                    ground_count += drop
                        .record
                        .get_compound("Item")
                        .unwrap()
                        .get_int("count")
                        .unwrap();
                    // Model durable UUID publication before acknowledging the queue entry.
                    std::fs::write(root.join(id.to_string()), pending)?;
                    assert!(super::acknowledge_drop(&path, &key, pending));
                    assert!(!super::acknowledge_drop(&path, &key, pending));
                } else {
                    assert_eq!(disk.read(&Target::Entity(id)), Ok(None));
                }
            }
            let remaining = if committed { 0 } else { 8 };
            assert_eq!(remaining + ground_count, 8);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
            for plan in &plans {
                let id = plan.id().unwrap();
                assert_eq!(
                    disk.read(&Target::Entity(id)),
                    Ok(if committed { plan.encode() } else { None })
                );
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn caller_archive_transfer_conserves_items_on_restart() -> std::io::Result<()> {
        for interrupted in [false, true] {
            let root = std::env::temp_dir().join(format!("mmc-archive-pair-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let source = "fixture:inventory";
            let destination = "fixture:archive";
            let stack = |count| {
                Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                    .write_canonical()
                    .to_vec()
            };
            let edit = |key: &str, before, after| TransferEdit {
                target: Target::Archive(key.to_owned()),
                before: Some(stack(before)),
                after: Some(stack(after)),
            };
            let transfer =
                super::archive_pair([edit(source, 32, 12), edit(destination, 4, 24)]).unwrap();
            let initial = HashMap::from([
                (source.to_owned(), stack(32)),
                (destination.to_owned(), stack(4)),
            ]);
            super::persist(&path, &initial)?;
            if interrupted {
                // Crash after the atomic decision file is replaced, before retirement.
                let super::Loaded::Ready(mut save) = super::load(&path) else {
                    return Err(std::io::Error::other("could not load fixture"));
                };
                super::stage_transfer(&mut save, &path, &transfer, &mut super::ArchiveOnlyStorage)
                    .unwrap();
            }
            super::recover_transfers(&path, &mut super::ArchiveOnlyStorage).unwrap();
            super::recover_transfers(&path, &mut super::ArchiveOnlyStorage).unwrap();
            let values = super::decode(&std::fs::read(&path)?).unwrap();
            let count = |key: &str| {
                crate::stacks::read_stack(moddedmc_api::abi::Str::new(&values[key]))
                    .unwrap()
                    .item_count
            };
            assert_eq!(count(source) + count(destination), 36);
            assert_eq!(
                (count(source), count(destination)),
                if interrupted { (12, 24) } else { (32, 4) }
            );
            assert_eq!(values.len(), 2);
            if interrupted {
                assert!(matches!(
                    super::commit_persisted_archive_transfer(
                        &path,
                        &transfer,
                        &mut super::ArchiveOnlyStorage,
                    ),
                    super::TransferOutcome::Rejected(_)
                ));
            } else {
                assert_eq!(
                    super::commit_persisted_archive_transfer(
                        &path,
                        &transfer,
                        &mut super::ArchiveOnlyStorage,
                    ),
                    super::TransferOutcome::Applied
                );
            }
            super::saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    fn transfer_fixture() -> (Transfer, DiskImages) {
        let player = Target::Player(uuid::Uuid::new_v4());
        let block = Target::Block {
            dimension: "world".into(),
            pos: [-12, 64, 99],
        };
        let entity = Target::Entity(uuid::Uuid::new_v4());
        let archive = Target::Archive("fixture:backpack".into());
        let edits = vec![
            TransferEdit {
                target: player.clone(),
                before: Some(vec![1]),
                after: Some(vec![]),
            },
            TransferEdit {
                target: block.clone(),
                before: Some(vec![]),
                after: Some(vec![1]),
            },
            TransferEdit {
                target: entity.clone(),
                before: Some(vec![2]),
                after: None,
            },
            TransferEdit {
                target: archive,
                before: None,
                after: Some(vec![2]),
            },
        ];
        let disk = DiskImages {
            values: HashMap::from([(player, vec![1]), (block, vec![]), (entity, vec![2])]),
            ..DiskImages::default()
        };
        (
            Transfer {
                id: uuid::Uuid::new_v4(),
                edits,
            },
            disk,
        )
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn managed_menu_replacement_replays_exactly_once() -> std::io::Result<()> {
        use pumpkin_inventory::wide_stack::WideStack;

        for wide in [false, true] {
            let root = std::env::temp_dir().join(format!("mmc-menu-mutate-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let count = if wide { 1024 } else { 32 };
            let moved = if wide { 512 } else { 16 };
            let stack = |count: u32| {
                let item = ItemStack::new(1, &Item::DIAMOND);
                let tag = if wide {
                    WideStack::new(&item, count).unwrap().to_nbt().unwrap()
                } else {
                    item.copy_with_count(u8::try_from(count).unwrap())
                        .to_nbt()
                        .unwrap()
                };
                Nbt::from(tag).write_canonical().to_vec()
            };
            let read_count = |bytes: &[u8]| {
                if wide {
                    crate::menu_checkpoint::read_wide(bytes).unwrap().count()
                } else {
                    u32::from(
                        crate::stacks::read_stack(moddedmc_api::abi::Str::new(bytes))
                            .unwrap()
                            .item_count,
                    )
                }
            };
            let key = "fixture:managed";
            let cell = Target::Cell {
                dimension: "world".into(),
                pos: [1, 64, 2],
            };
            let before = stack(count);
            let after = stack(count - moved);
            let source = stack(moved);
            let values = HashMap::from([(key.to_owned(), before.clone())]);
            persist(&path, &values)?;
            let transfer = Transfer {
                id: Uuid::new_v4(),
                edits: vec![
                    TransferEdit {
                        target: Target::Archive(key.into()),
                        before: Some(before),
                        after: Some(after.clone()),
                    },
                    TransferEdit {
                        target: cell.clone(),
                        before: Some(vec![]),
                        after: Some(source.clone()),
                    },
                ],
            };
            let mut disk = DiskImages {
                values: HashMap::from([(cell.clone(), vec![])]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            assert_eq!(
                crate::inventory_menu::managed::replacement::commit_images(
                    &path,
                    transfer.id,
                    Some(transfer.edits[0].clone()),
                    Some(transfer.edits[1].clone()),
                    &mut disk,
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            let journal_key = super::transfer_key(transfer.id);
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                Transfer::decode(transfer.id, &staged[&journal_key]),
                Some(transfer)
            );
            assert_eq!(staged[key], after);
            assert_eq!(disk.writes, 0);

            saves().remove(&path);
            disk.fail_after = None;
            super::recover_transfers(&path, &mut disk).unwrap();
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert!(!settled.contains_key(&journal_key));
            assert_eq!(disk.values[&cell], source);
            assert_eq!(
                read_count(&settled[key]) + read_count(&disk.values[&cell]),
                count
            );
            saves().remove(&path);
            super::recover_transfers(&path, &mut disk).unwrap();
            assert_eq!(disk.writes, 1);
            assert_eq!(decode(&std::fs::read(&path)?).unwrap(), settled);
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    fn death_player_storage(root: &Path) -> ServerPlayerData {
        ServerPlayerData::new(
            root.join("players").join("data"),
            Duration::from_secs(60),
            true,
        )
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn external_menu_player_recovery_conserves_items() -> std::io::Result<()> {
        struct InterruptedPlayer<'a>(PlayerStorage<'a>);

        impl Storage for InterruptedPlayer<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }

            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }

        let root = std::env::temp_dir().join(format!("mmc-external-menu-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let player = Uuid::new_v4();
        let mut before = Image {
            player,
            revision: 3,
            selected: 0,
            slots: vec![ItemStack::EMPTY.clone(); 41],
            cursor: ItemStack::new(2, &Item::DIAMOND),
        };
        before.slots[0] = ItemStack::new(5, &Item::DIAMOND);
        let mut nbt = NbtCompound::new();
        before.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage
            .save_menu_snapshot(&player, None, nbt.clone())
            .unwrap();
        let mut after = before;
        after.cursor = ItemStack::EMPTY.clone();
        after.revision += 1;
        let mut disk = InterruptedPlayer(PlayerStorage(&storage));
        let target = Target::Player(player);
        let checkpoint = super::ExternalCheckpoint {
            path: path.clone(),
            player,
            before_order: 0,
            before_nbt: nbt,
            before: disk.read(&target).unwrap().unwrap(),
            after: after.encode().unwrap(),
        };
        // The legacy callback has successfully accepted the two cursor items.
        // Its storage is independent of the player's durable checkpoint.
        std::fs::write(root.join("external"), [2])?;
        assert_eq!(
            super::commit_external_player(&checkpoint, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        // Interrupt after the journal is durable, before the player file changes.
        assert_eq!(disk.read(&target).unwrap(), Some(checkpoint.before));
        saves().remove(&path);
        drop(storage);
        let restarted = death_player_storage(&root);
        let mut disk = PlayerStorage(&restarted);
        for _ in 0..2 {
            super::recover_transfers(&path, &mut disk).unwrap();
            assert_eq!(disk.read(&target).unwrap(), after.encode());
            let actual = Image::decode(player, &disk.read(&target).unwrap().unwrap()).unwrap();
            assert!(actual.cursor.is_empty());
            assert!(actual.slots[0].are_equal(&ItemStack::new(5, &Item::DIAMOND)));
            assert_eq!(std::fs::read(root.join("external"))?, [2]);
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
            saves().remove(&path);
        }
        std::fs::remove_dir_all(root)
    }

    #[allow(clippy::unwrap_used)]
    fn death_claim_fixture(root: &Path) -> (Transfer, Image) {
        let mut before = Image {
            player: Uuid::new_v4(),
            revision: 3,
            selected: 2,
            slots: vec![ItemStack::EMPTY.clone(); 41],
            cursor: ItemStack::new(4, &Item::GOLD_INGOT),
        };
        before.slots[2] = ItemStack::new(7, &Item::DIAMOND);
        before.slots[38] = ItemStack::new(1, &Item::IRON_CHESTPLATE);
        before.slots[40] = ItemStack::new(5, &Item::ARROW);
        let drops = [2, 38, 40].map(|slot| PlayerInventoryDrop {
            slot,
            stack: before.slots[slot as usize].clone(),
        });
        let mut archive = NbtCompound::new();
        archive.put(
            "drops",
            NbtTag::List(
                drops
                    .iter()
                    .map(|drop| {
                        let mut stack = drop.stack.to_nbt().unwrap();
                        stack.put_int("slot", drop.slot as i32);
                        NbtTag::Compound(stack)
                    })
                    .collect(),
            ),
        );
        let record = Nbt::from(archive).write_canonical().to_vec();
        let (transfer, after) = crate::player_transactions::death_claim_transfer(
            &before,
            &drops,
            "fixture:corpse".into(),
            Some(b"previous death".to_vec()),
            record.clone(),
        )
        .unwrap();
        assert!(
            crate::player_transactions::death_claim_transfer(
                &before,
                &drops[..2],
                "fixture:corpse".into(),
                None,
                record,
            )
            .is_none(),
            "a stale or incomplete batch must not clear another stack"
        );
        assert_eq!(after.revision, 4);
        assert_eq!(after.selected, 2);
        assert!(after.slots.iter().all(ItemStack::is_empty));
        assert!(after.cursor.are_equal(&before.cursor));
        let mut nbt = NbtCompound::new();
        nbt.put_int("Unrelated", 42);
        before.write_nbt(&mut nbt).unwrap();
        death_player_storage(root)
            .save_menu_snapshot(&before.player, None, nbt)
            .unwrap();
        persist(
            &root.join("data.nbt"),
            &HashMap::from([("fixture:corpse".into(), b"previous death".to_vec())]),
        )
        .unwrap();
        (transfer, after)
    }

    #[allow(clippy::unwrap_used)]
    fn assert_death_claim_settled(root: &Path, transfer: &Transfer, after: &Image) {
        let values = decode(&std::fs::read(root.join("data.nbt")).unwrap()).unwrap();
        assert_eq!(
            values,
            HashMap::from([(
                "fixture:corpse".into(),
                transfer.edits[0].after.clone().unwrap(),
            )])
        );
        let nbt = death_player_storage(root)
            .load_persisted_data(&after.player)
            .unwrap()
            .unwrap();
        let actual = Image::from_nbt(after.player, &nbt).unwrap();
        assert_eq!(actual.encode(), after.encode());
        assert!(actual.slots.iter().all(ItemStack::is_empty));
        assert_eq!(nbt.get_int("Unrelated"), Some(42));
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn death_claim_settles_player_and_archive() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-death-normal-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (transfer, after) = death_claim_fixture(&root);
        let player = death_player_storage(&root);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut PlayerStorage(&player)),
            TransferOutcome::Applied
        );
        assert_death_claim_settled(&root, &transfer, &after);
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[ignore = "subprocess for death claim crash injection"]
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn death_claim_crash_child() {
        let root = std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_DEATH_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_DEATH_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let player = death_player_storage(&root);
        let _ = super::commit_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut PlayerStorage(&player),
        );
        panic!("death claim crash injection did not terminate the process");
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn death_claim_crash_after_journal_replays_exactly_once() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-death-crash-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (transfer, after) = death_claim_fixture(&root);
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::tests::death_claim_crash_child",
                "--nocapture",
            ])
            .env("MODDEDMC_TEST_DEATH_ROOT", &root)
            .env("MODDEDMC_TEST_DEATH_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_transfer_commit")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        let values = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &values[&super::transfer_key(transfer.id)]),
            Some(transfer.clone())
        );
        assert_eq!(
            values.get("fixture:corpse"),
            transfer.edits[0].after.as_ref()
        );
        let player = death_player_storage(&root);
        let mut disk = PlayerStorage(&player);
        assert_eq!(
            disk.read(&Target::Player(after.player)),
            Ok(transfer.edits[1].before.clone()),
            "the crash occurred after the archive decision but before the player debit"
        );
        super::recover_transfers(&path, &mut disk).unwrap();
        assert_death_claim_settled(&root, &transfer, &after);
        saves().remove(&path);
        super::recover_transfers(&path, &mut disk).unwrap();
        assert_death_claim_settled(&root, &transfer, &after);
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn actor_only_decision_round_trips_and_replays_once() {
        let (mut transfer, mut disk) = transfer_fixture();
        transfer
            .edits
            .retain(|edit| matches!(edit.target, Target::Entity(_)));
        let edit = &mut transfer.edits[0];
        edit.after = Some(vec![3]);
        let encoded = transfer.encode().unwrap();
        let decoded = Transfer::decode(transfer.id, &encoded).unwrap();
        decoded.check_preimages(&mut disk).unwrap();
        decoded.replay(&mut disk).unwrap();
        decoded.replay(&mut disk).unwrap();
        assert_eq!(disk.writes, 1);
        assert_eq!(disk.values.get(&decoded.edits[0].target), Some(&vec![3]));
    }

    // Spawned explicitly by the boundary test. A real process abort ensures
    // that neither unwinding nor a final save can mask the crash.
    #[test]
    #[ignore = "subprocess for transfer crash injection"]
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn transfer_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id =
            uuid::Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let mut disk = DiskImages::default();
        for edit in &transfer.edits {
            if !matches!(edit.target, Target::Archive(_))
                && let Some(before) = &edit.before
            {
                disk.values.insert(edit.target.clone(), before.clone());
            }
        }
        let _ = super::commit_transfer(&root.join("data.nbt"), &transfer, &mut disk);
        panic!("crash injection did not terminate the process");
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn startup_replays_only_committed_crash_boundary() -> std::io::Result<()> {
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
        ] {
            let root =
                std::env::temp_dir().join(format!("mmc-transfer-crash-{}", uuid::Uuid::new_v4()));
            let path = root.join("data.nbt");
            let (transfer, mut disk) = transfer_fixture();
            std::fs::create_dir_all(&root)?;
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::transfer_crash_child",
                    "--nocapture",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(
                result.status.code(),
                Some(101),
                "child panicked instead of aborting: {result:?}"
            );
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                values.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            assert_eq!(values.contains_key("fixture:backpack"), committed);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, if committed { 3 } else { 0 });
            for edit in &transfer.edits[..3] {
                assert_eq!(
                    disk.read(&edit.target),
                    Ok(if committed {
                        edit.after.clone()
                    } else {
                        edit.before.clone()
                    })
                );
            }
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, if committed { 3 } else { 0 });
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn capture_crash_recovers_either_the_villager_or_the_capsule() -> std::io::Result<()> {
        let player = Uuid::new_v4();
        let villager = Uuid::new_v4();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", villager);
        record.put_string("id", "minecraft:villager".into());
        record.put_int("Xp", 32);
        let (_, nbt) = fixture_journal(player, "fixture:capture", b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        let before = image.encode().unwrap();
        let mut capsule = ItemStack::new(1, &Item::PAPER);
        capsule.set_data_component(pumpkin_data::data_component_impl::CustomDataImpl::new(
            record.clone(),
        ));
        image.slots[3] = capsule;
        image.revision += 1;
        let after = image.encode().unwrap();
        let transfer = crate::player_transactions::capture_transfer(
            &record,
            "world",
            crate::menu_checkpoint::transfer::block::player_participant(player, before, after),
        )
        .unwrap();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-capture-crash-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::transfer_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(
                !result.status.success() && result.status.code() != Some(101),
                "{result:?}"
            );
            let mut disk = DiskImages {
                values: transfer
                    .edits
                    .iter()
                    .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                    .collect(),
                ..DiskImages::default()
            };
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                for edit in &transfer.edits {
                    let expected = if committed { &edit.after } else { &edit.before };
                    assert_eq!(disk.values.get(&edit.target), expected.as_ref());
                }
                assert_eq!(disk.writes, if committed { 2 } else { 0 });
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn transfer_rejects_stale_preimage_before_durable_commit() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("mmc-transfer-before-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (transfer, mut disk) = transfer_fixture();
        persist(&path, &HashMap::new())?;
        disk.values
            .insert(transfer.edits[1].target.clone(), vec![99]);
        let original = disk.values.clone();
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        assert_eq!(disk.values, original);
        assert_eq!(disk.writes, 0);
        assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn transfer_replays_partially_applied_commit_once_after_restart() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("mmc-transfer-after-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (transfer, mut disk) = transfer_fixture();
        let key = super::transfer_key(transfer.id);
        disk.fail_after = Some(1);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(disk.writes, 1);
        let values = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &values[&key]),
            Some(transfer.clone())
        );
        assert_eq!(values["fixture:backpack"], vec![2]);
        assert!(!participant_available(&values, "fixture:backpack"));
        for edit in &transfer.edits {
            assert!(!super::target_available(&values, &edit.target));
        }
        // Simulate process restart: discard the in-memory archive, preserve disk images.
        saves().remove(&path);
        disk.fail_after = None;
        let original = disk.values.clone();
        disk.values
            .insert(transfer.edits[1].target.clone(), vec![99]);
        assert_eq!(
            super::recover_transfers(&path, &mut disk),
            Err(ReplayError::Stale)
        );
        assert_eq!(disk.writes, 1);
        assert_eq!(decode(&std::fs::read(&path)?).unwrap(), values);
        disk.values = original;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 3);
        for edit in &transfer.edits[..3] {
            assert_eq!(disk.read(&edit.target), Ok(edit.after.clone()));
        }
        let retired = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            retired,
            HashMap::from([("fixture:backpack".into(), vec![2])])
        );
        saves().remove(&path);
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 3);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn food_archive_replays_debit_and_player_food_once() -> std::io::Result<()> {
        use crate::menu_checkpoint::{fixture_journal, transfer::player::food_image};
        use pumpkin_core::data::player_server::PENDING_FOOD_EFFECTS;
        use pumpkin_data::{item::Item, item_stack::ItemStack};

        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }
        let root = std::env::temp_dir().join(format!("mmc-food-transfer-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player_path = root.join("players").join("data");
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
        let (journal, mut before) = fixture_journal(player, "fixture:food", b"new");
        before.put_int("Unrelated", 42);
        before.put_int("foodLevel", 12);
        before.put_float("foodSaturationLevel", 2.0);
        let mut after = before.clone();
        Image::decode(player, &journal.pending.after)
            .unwrap()
            .write_nbt(&mut after)
            .unwrap();
        after.put_int("foodLevel", 17);
        after.put_float("foodSaturationLevel", 8.0);
        let consumed = ItemStack::new(1, &Item::GOLDEN_APPLE).to_nbt().unwrap();
        after.put_compound(PENDING_FOOD_EFFECTS, consumed.clone());
        storage
            .save_menu_snapshot(&player, None, before.clone())
            .unwrap();
        let target = Target::PlayerFood(player);
        let mut stale = before.clone();
        stale.put_int("foodLevel", 11);
        let mut transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Archive("fixture:food".into()),
                    before: None,
                    after: Some(vec![1]),
                },
                TransferEdit {
                    target: target.clone(),
                    before: food_image(player, &stale),
                    after: food_image(player, &after),
                },
            ],
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut PlayerStorage(&storage)),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        transfer.edits[1].before = food_image(player, &before);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert!(!super::target_available(
            &decode(&std::fs::read(&path)?).unwrap(),
            &Target::Player(player)
        ));
        saves().remove(&path);
        drop(storage);
        let storage = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
        let mut adapter = PlayerStorage(&storage);
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.read(&target), Ok(transfer.edits[1].after.clone()));
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(values.get("fixture:food"), transfer.edits[0].after.as_ref());
            assert!(!values.contains_key(&super::transfer_key(transfer.id)));
            saves().remove(&path);
        }
        let saved = storage.load_persisted_data(&player).unwrap().unwrap();
        assert_eq!(saved.get_int("Unrelated"), Some(42));
        assert_eq!(saved.get_int("foodLevel"), Some(17));
        assert_eq!(saved.get_float("foodSaturationLevel"), Some(8.0));
        assert_eq!(saved.get_compound(PENDING_FOOD_EFFECTS), Some(&consumed));
        assert_eq!(
            Image::from_nbt(player, &saved).unwrap().encode().unwrap(),
            journal.pending.after
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn meal_archive_replays_dismount_destination_and_vitals_once() -> std::io::Result<()> {
        use crate::menu_checkpoint::{fixture_journal, transfer::player::meal_image};

        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }

        let root = std::env::temp_dir().join(format!("mmc-meal-transfer-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player_path = root.join("players").join("data");
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
        let (journal, mut before) = fixture_journal(player, "fixture:meal", b"new");
        before.put_int("foodLevel", 12);
        before.put_float("foodSaturationLevel", 2.0);
        before.put_float("Health", 20.0);
        before.put_string("Dimension", "minecraft:overworld".into());
        before.put_double("fall_distance", 1.0);
        before.put_list("Pos", vec![NbtTag::Double(0.0); 3]);
        let mut vehicle = NbtCompound::new();
        vehicle.put_uuid("Attach", Uuid::new_v4());
        before.put_compound("RootVehicle", vehicle);
        let mut after = before.clone();
        Image::decode(player, &journal.pending.after)
            .unwrap()
            .write_nbt(&mut after)
            .unwrap();
        after.put_int("foodLevel", 17);
        after.put_float("Health", 14.0);
        after.put_int("invulnerable_time", 20);
        after.put_double("fall_distance", 0.0);
        after.put_list("Pos", vec![NbtTag::Double(5.0); 3]);
        after.child_tags.remove("RootVehicle");
        storage
            .save_menu_snapshot(&player, None, before.clone())
            .unwrap();
        let target = Target::PlayerMeal(player);
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Archive("fixture:meal".into()),
                    before: None,
                    after: Some(vec![1]),
                },
                TransferEdit {
                    target: target.clone(),
                    before: meal_image(player, &before),
                    after: meal_image(player, &after),
                },
            ],
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        saves().remove(&path);
        drop(storage);

        let storage = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
        let mut adapter = PlayerStorage(&storage);
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.read(&target), Ok(transfer.edits[1].after.clone()));
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(values.get("fixture:meal"), transfer.edits[0].after.as_ref());
            assert!(!values.contains_key(&super::transfer_key(transfer.id)));
            saves().remove(&path);
        }
        let saved = storage.load_persisted_data(&player).unwrap().unwrap();
        assert!(saved.get("RootVehicle").is_none());
        assert_eq!(saved.get_float("Health"), Some(14.0));
        assert_eq!(saved.get_int("invulnerable_time"), Some(20));
        assert_eq!(saved.get_list("Pos"), after.get_list("Pos"));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn experience_archive_replays_once_after_restart() -> std::io::Result<()> {
        use crate::menu_checkpoint::transfer::player::write_experience;
        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }
        let root = std::env::temp_dir().join(format!("mmc-xp-transfer-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player_path = root.join("players").join("data");
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
        let mut nbt = NbtCompound::new();
        nbt.put_int("Unrelated", 42);
        write_experience(&mut nbt, 17).unwrap();
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let target = Target::PlayerExperience(player);
        let mut transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Archive("fixture:xp".into()),
                    before: None,
                    after: Some(10i32.to_le_bytes().to_vec()),
                },
                TransferEdit {
                    target: target.clone(),
                    before: Some(18i32.to_le_bytes().to_vec()),
                    after: Some(7i32.to_le_bytes().to_vec()),
                },
            ],
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut PlayerStorage(&storage)),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        transfer.edits[1].before = Some(17i32.to_le_bytes().to_vec());
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert!(!super::target_available(
            &decode(&std::fs::read(&path)?).unwrap(),
            &Target::Player(player)
        ));
        saves().remove(&path);
        drop(storage);
        let storage = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
        let mut adapter = PlayerStorage(&storage);
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.read(&target), Ok(transfer.edits[1].after.clone()));
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(values.get("fixture:xp"), transfer.edits[0].after.as_ref());
            assert!(!values.contains_key(&super::transfer_key(transfer.id)));
            saves().remove(&path);
        }
        assert_eq!(
            storage
                .load_persisted_data(&player)
                .unwrap()
                .unwrap()
                .get_int("Unrelated"),
            Some(42)
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn potion_archive_recovers_player_health_and_effects_with_the_bottle() -> std::io::Result<()> {
        consumption_replays(false)?;
        consumption_replays(true)
    }

    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn consumption_replays(food: bool) -> std::io::Result<()> {
        use crate::menu_checkpoint::transfer::player::consumption_image;
        let root = std::env::temp_dir().join(format!("mmc-potion-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let players = root.join("players");
        let player = Uuid::new_v4();
        let storage = ServerPlayerData::new(players.clone(), Duration::from_secs(60), true);
        let key = "fixture:potion";
        persist(
            &path,
            &HashMap::from([(key.to_owned(), b"potion".to_vec())]),
        )?;
        let mut before = NbtCompound::new();
        before.put_float("Health", 11.0);
        before.put_int("foodLevel", 11);
        before.put_float("foodSaturationLevel", 1.0);
        before.put_int("Unrelated", 42);
        storage
            .save_menu_snapshot(&player, None, before.clone())
            .unwrap();
        let mut after = before.clone();
        after.put_float("Health", 15.0);
        if food {
            after.put_int("foodLevel", 16);
            after.put_float("foodSaturationLevel", 5.0);
        }
        let mut effect = NbtCompound::new();
        effect.put_string("id", "minecraft:speed".to_owned());
        effect.put_int("duration", 600);
        after.put_list("active_effects", vec![NbtTag::Compound(effect)]);
        let image = |nbt| {
            Nbt::from(consumption_image(nbt, food).unwrap())
                .write_canonical()
                .to_vec()
        };
        let target = if food {
            Target::PlayerConsumption(player)
        } else {
            Target::PlayerLiving(player)
        };
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), image(&before))]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Archive(key.into()),
                    before: Some(b"potion".to_vec()),
                    after: Some(b"bottle".to_vec()),
                },
                TransferEdit {
                    target: target.clone(),
                    before: Some(image(&before)),
                    after: Some(image(&after)),
                },
            ],
        };
        assert_eq!(
            super::commit_persisted_archive_transfer(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        saves().remove(&path);
        drop(storage);
        let storage = ServerPlayerData::new(players, Duration::from_secs(60), true);
        for _ in 0..2 {
            let mut adapter = PlayerStorage(&storage);
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.read(&target), Ok(Some(image(&after))));
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                values.get(key).map(Vec::as_slice),
                Some(b"bottle".as_slice())
            );
            assert!(!values.contains_key(&super::transfer_key(transfer.id)));
            saves().remove(&path);
        }
        assert_eq!(
            storage
                .load_persisted_data(&player)
                .unwrap()
                .unwrap()
                .get_int("Unrelated"),
            Some(42)
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn mod_container_extract_replays_once_after_restart() -> std::io::Result<()> {
        let stack = |count| {
            Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                .write_canonical()
                .to_vec()
        };
        for (initial, credited) in [(Vec::new(), stack(1)), (stack(2), stack(3))] {
            let root =
                std::env::temp_dir().join(format!("mmc-container-extract-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:container_destination";
            let target = Target::Cell {
                dimension: "world".into(),
                pos: [1, 64, 2],
            };
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), stack(7))]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            persist(&path, &HashMap::from([(owner.into(), initial.clone())]))?;
            let edit = || TransferEdit {
                target: target.clone(),
                before: Some(stack(7)),
                after: Some(stack(6)),
            };
            assert_eq!(
                crate::containers::commit_journal_extract(
                    &path,
                    owner.into(),
                    &initial,
                    &stack(1),
                    edit(),
                    &mut disk,
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], credited);
            assert_eq!(disk.read(&target), Ok(Some(stack(7))));
            saves().remove(&path);
            disk.fail_after = None;
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&target), Ok(Some(stack(6))));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), credited)])
            );
            assert_eq!(disk.writes, 1);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(
                crate::containers::commit_journal_extract(
                    &path,
                    owner.into(),
                    &initial,
                    &stack(1),
                    edit(),
                    &mut disk,
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(disk.writes, 1);
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn ground_take_replays_once_after_restart() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-ground-take-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:ground_destination";
        let id = Uuid::new_v4();
        let target = Target::Entity(id);
        let stack = ItemStack::new(1, &Item::DIAMOND).to_nbt().unwrap();
        let single = Nbt::from(stack.clone()).write_canonical().to_vec();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".into());
        record.put_short("PickupDelay", 0);
        record.put_compound("Item", stack);
        let image = crate::menu_checkpoint::transfer::entity::encode("", id, &record).unwrap();
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), image)]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        persist(&path, &HashMap::from([(owner.into(), Vec::new())]))?;
        let (transfer, remaining) =
            crate::stacks::ground_take_transfer("", id, &record, owner.into(), &single, &[])
                .unwrap();
        assert!(remaining.is_empty());
        assert_eq!(
            crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(disk.writes, 0);
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.read(&target), Ok(None));
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([(owner.into(), single)])
        );
        saves().remove(&path);
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 1);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn ground_archive_debit_replays_partial_stack_and_opaque_credit() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-ground-archive-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:backpack";
        let id = Uuid::new_v4();
        let target = Target::Entity(id);
        let stack = ItemStack::new(5, &Item::DIAMOND).to_nbt().unwrap();
        let image = Nbt::from(stack.clone()).write_canonical().to_vec();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:item".into());
        record.put_short("PickupDelay", 10);
        record.put_compound("Item", stack);
        let entity_image =
            crate::menu_checkpoint::transfer::entity::encode("", id, &record).unwrap();
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), entity_image)]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        let before = b"inventory:0";
        let after = b"inventory:3";
        persist(&path, &HashMap::from([(owner.into(), before.to_vec())]))?;
        let plan = |count| {
            crate::stacks::ground_archive_transfer(
                "",
                id,
                &record,
                owner.into(),
                &image,
                count,
                (before, after),
                None,
            )
        };
        assert!(plan(0).is_none());
        assert!(plan(6).is_none());
        let (transfer, remaining) = plan(3).unwrap();
        assert_eq!(remaining.item_count, 2);
        let expected_entity = transfer.edits[0].after.clone();
        assert_eq!(
            crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.read(&target), Ok(expected_entity));
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([(owner.into(), after.to_vec())])
        );
        saves().remove(&path);
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 1);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn mod_container_insert_replays_once_after_restart() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-container-insert-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:container_source";
        let target = Target::Cell {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let stack = |count| {
            Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                .write_canonical()
                .to_vec()
        };
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), stack(2))]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        persist(&path, &HashMap::from([(owner.into(), stack(7))]))?;
        let edit = TransferEdit {
            target: target.clone(),
            before: Some(stack(2)),
            after: Some(stack(3)),
        };
        assert_eq!(
            crate::containers::commit_journal_insert(
                &path,
                owner.into(),
                &stack(7),
                edit,
                &mut disk
            ),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(disk.writes, 0);
        assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], stack(6));
        assert_eq!(disk.read(&target), Ok(Some(stack(2))));
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.read(&target), Ok(Some(stack(3))));
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([(owner.into(), stack(6))])
        );
        assert_eq!(disk.writes, 1);
        saves().remove(&path);
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 1);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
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

    struct ActorPublicationDisk {
        source: ActorPayloadDisk,
        outputs: Vec<Uuid>,
    }

    impl Storage for ActorPublicationDisk {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if matches!(target, Target::Entity(id) if self.outputs.contains(id)) {
                Ok(None)
            } else {
                self.source.read(target)
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            self.source.apply(edit)
        }
    }

    #[test]
    #[ignore = "subprocess for actor payload crash injection"]
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn actor_payload_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let mut disk = ActorPublicationDisk {
            source: ActorPayloadDisk {
                path: root.join("actor.nbt"),
                target: transfer.edits[0].target.clone(),
                writes: 0,
            },
            outputs: transfer
                .edits
                .iter()
                .filter_map(|edit| match edit.target {
                    Target::Publication(id) => Some(id),
                    _ => None,
                })
                .collect(),
        };
        let _ = crate::player_transactions::commit_actor_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut disk,
        );
        panic!("crash injection did not terminate the process");
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::too_many_lines)]
    fn journal_actor_payload_set_restart_conserves_inventory() -> std::io::Result<()> {
        let stack = |count| {
            Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                .write_canonical()
                .to_vec()
        };
        let owner = "fixture:actor_inventory";
        for (archive_before, archive_after, actor_before, actor_after) in
            [(7, 6, 2, 3), (6, 7, 3, 2)]
        {
            let actor_id = Uuid::new_v4();
            let target = Target::Entity(actor_id);
            let actor_image = |count| {
                let mut namespace = NbtCompound::new();
                namespace.put_string("native_actor", "fixture:actor".into());
                namespace.put(
                    "native_actor_data",
                    NbtTag::ByteArray(stack(count).into_iter().map(u8::cast_signed).collect()),
                );
                let mut data = NbtCompound::new();
                data.put_compound("moddedmc", namespace);
                let mut record = NbtCompound::new();
                record.put_uuid("UUID", actor_id);
                record.put_string("id", "minecraft:interaction".into());
                record.put_compound("data", data);
                crate::menu_checkpoint::transfer::entity::encode("world", actor_id, &record)
                    .unwrap()
            };
            for (boundary, committed, applied) in [
                ("host_before_transfer_commit", false, false),
                ("host_after_transfer_commit", true, false),
                ("host_before_transfer_retirement", true, true),
            ] {
                let root =
                    std::env::temp_dir().join(format!("mmc-actor-payload-{}", Uuid::new_v4()));
                let path = root.join("data.nbt");
                let mut disk = ActorPayloadDisk {
                    path: root.join("actor.nbt"),
                    target: target.clone(),
                    writes: 0,
                };
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits: vec![
                        TransferEdit {
                            target: target.clone(),
                            before: Some(actor_image(actor_before)),
                            after: Some(actor_image(actor_after)),
                        },
                        TransferEdit {
                            target: Target::Archive(owner.into()),
                            before: Some(stack(archive_before)),
                            after: Some(stack(archive_after)),
                        },
                    ],
                };
                persist(
                    &path,
                    &HashMap::from([(owner.into(), stack(archive_before))]),
                )?;
                std::fs::write(&disk.path, actor_image(actor_before))?;
                std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
                let result = std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "saved_data::tests::actor_payload_crash_child",
                    ])
                    .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                    .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                    .env("MODDEDMC_CRASH_AT", boundary)
                    .current_dir(&root)
                    .output()?;
                assert!(!result.status.success(), "{result:?}");
                assert_ne!(result.status.code(), Some(101), "{result:?}");
                let values = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    values.contains_key(&super::transfer_key(transfer.id)),
                    committed
                );
                assert_eq!(
                    values[owner],
                    stack(if committed {
                        archive_after
                    } else {
                        archive_before
                    })
                );
                assert_eq!(
                    disk.read(&target),
                    Ok(Some(actor_image(if applied {
                        actor_after
                    } else {
                        actor_before
                    })))
                );
                for _ in 0..2 {
                    saves().remove(&path);
                    assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                    assert_eq!(
                        decode(&std::fs::read(&path)?).unwrap(),
                        HashMap::from([(
                            owner.into(),
                            stack(if committed {
                                archive_after
                            } else {
                                archive_before
                            })
                        )])
                    );
                    assert_eq!(
                        disk.read(&target),
                        Ok(Some(actor_image(if committed {
                            actor_after
                        } else {
                            actor_before
                        })))
                    );
                    assert_eq!(disk.writes, usize::from(committed && !applied));
                }
                if committed {
                    assert_eq!(
                        crate::player_transactions::commit_actor_transfer(
                            &path, &transfer, &mut disk
                        ),
                        TransferOutcome::Rejected(ReplayError::Stale)
                    );
                }
                saves().remove(&path);
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn raw_entity_write_archive_recovers_both_directions() -> std::io::Result<()> {
        let owner = "fixture:raw_entity_write";
        let target = Target::Cell {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let inventory = |count| {
            Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                .write_canonical()
                .to_vec()
        };
        let cell = |count| {
            let mut entity = NbtCompound::new();
            entity.put_string("id", "fixture:container".into());
            entity.put_int("x", 1);
            entity.put_int("y", 64);
            entity.put_int("z", 2);
            entity.put_compound(
                "stack",
                ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap(),
            );
            let mut state = NbtCompound::new();
            state.put_string("Name", "fixture:container".into());
            let mut image = NbtCompound::new();
            image.put_compound("state", state);
            image.put_compound("entity", entity);
            Nbt::from(image).write_canonical().to_vec()
        };
        for (archive_before, cell_before, archive_after, cell_after) in [(7, 2, 4, 5), (2, 7, 5, 4)]
        {
            let root =
                std::env::temp_dir().join(format!("mmc-raw-entity-write-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            persist(
                &path,
                &HashMap::from([(owner.into(), inventory(archive_before))]),
            )?;
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), cell(cell_before))]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            let archive_edit = || TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(inventory(archive_before)),
                after: Some(inventory(archive_after)),
            };
            let cell_edit = || TransferEdit {
                target: target.clone(),
                before: Some(cell(cell_before)),
                after: Some(cell(cell_after)),
            };
            assert_eq!(
                crate::content::commit_entity_write_archive(
                    &path,
                    archive_edit(),
                    cell_edit(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap()[owner],
                inventory(archive_after)
            );
            assert_eq!(disk.read(&target), Ok(Some(cell(cell_before))));
            // Restart with the committed archive and the old durable cell.
            for _ in 0..2 {
                saves().remove(&path);
                disk.fail_after = None;
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                assert_eq!(disk.read(&target), Ok(Some(cell(cell_after))));
                assert_eq!(
                    decode(&std::fs::read(&path)?).unwrap(),
                    HashMap::from([(owner.into(), inventory(archive_after))])
                );
                assert_eq!(archive_before + cell_before, archive_after + cell_after);
                assert_eq!(disk.writes, 1);
            }
            assert_eq!(
                crate::content::commit_entity_write_archive(
                    &path,
                    archive_edit(),
                    cell_edit(),
                    &mut disk
                ),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(disk.writes, 1);
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn custom_entity_data_recovers_both_transfer_directions_once() -> std::io::Result<()> {
        for (archive_before, entity_before, archive_after, entity_after) in
            [(7, 2, 4, 5), (4, 5, 7, 2), (9, 0, 4, 5), (4, 5, 9, 0)]
        {
            let root = std::env::temp_dir().join(format!("mmc-entity-data-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:inventory";
            let id = Uuid::new_v4();
            let target = Target::Entity(id);
            let stack = |count| ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
            let archive = |count| Nbt::from(stack(count)).write_canonical().to_vec();
            let entity = |count| {
                let mut record = NbtCompound::new();
                record.put_uuid("UUID", id);
                record.put_string("id", "minecraft:armor_stand".to_owned());
                if count != 0 {
                    let mut custom = NbtCompound::new();
                    custom.put_compound("fixture:inventory", stack(count));
                    record.put_compound("data", custom);
                }
                crate::menu_checkpoint::transfer::entity::encode("world", id, &record).unwrap()
            };
            persist(
                &path,
                &HashMap::from([(owner.into(), archive(archive_before))]),
            )?;
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), entity(entity_before))]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            let archive_edit = TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(archive(archive_before)),
                after: Some(archive(archive_after)),
            };
            let entity_edit = TransferEdit {
                target: target.clone(),
                before: Some(entity(entity_before)),
                after: Some(entity(entity_after)),
            };
            assert_eq!(
                crate::entities::commit_journal_data(
                    &path,
                    archive_edit.clone(),
                    entity_edit.clone(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap()[owner],
                archive(archive_after)
            );
            assert_eq!(disk.read(&target), Ok(Some(entity(entity_before))));
            saves().remove(&path);
            disk.fail_after = None;
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&target), Ok(Some(entity(entity_after))));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), archive(archive_after))])
            );
            assert_eq!(archive_before + entity_before, archive_after + entity_after);
            assert_eq!(disk.writes, 1);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, 1);
            assert_eq!(
                crate::entities::commit_journal_data(&path, archive_edit, entity_edit, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn mod_mob_state_recovers_both_transfer_directions_once() -> std::io::Result<()> {
        struct MobDisk<'a> {
            path: &'a Path,
            fail: bool,
            writes: usize,
        }

        impl Storage for MobDisk<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                if !matches!(target, Target::Entity(_)) {
                    return Err(ReplayError::Unavailable);
                }
                std::fs::read(self.path)
                    .map(Some)
                    .map_err(|_| ReplayError::Unavailable)
            }

            fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
                if self.fail {
                    return Err(ReplayError::Unavailable);
                }
                if self.read(&edit.target)? != edit.before {
                    return Err(ReplayError::Stale);
                }
                let bytes = edit.after.as_ref().ok_or(ReplayError::Stale)?;
                std::fs::write(self.path, bytes).map_err(|_| ReplayError::Unavailable)?;
                self.writes += 1;
                Ok(())
            }
        }

        for (archive_before, mob_before, archive_after, mob_after) in
            [(7, 2, 4, 5), (4, 5, 7, 2), (9, 0, 4, 5), (4, 5, 9, 0)]
        {
            let root = std::env::temp_dir().join(format!("mmc-mob-state-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:inventory";
            let id = Uuid::new_v4();
            let target = Target::Entity(id);
            let archive = |count| vec![count];
            let mob = |count| {
                let mut record = NbtCompound::new();
                record.put_uuid("UUID", id);
                record.put_string("id", "minecraft:ravager".to_owned());
                let mut namespace = NbtCompound::new();
                namespace.put_string("mob", "fixture:pack_mob".to_owned());
                namespace.child_tags.insert(
                    "state".into(),
                    NbtTag::ByteArray(vec![count as i8].into_boxed_slice()),
                );
                let mut custom = NbtCompound::new();
                custom.put_compound("moddedmc", namespace);
                record.put_compound("data", custom);
                crate::menu_checkpoint::transfer::entity::encode("world", id, &record).unwrap()
            };
            persist(
                &path,
                &HashMap::from([(owner.into(), archive(archive_before))]),
            )?;
            let mob_path = root.join("mob.nbt");
            std::fs::write(&mob_path, mob(mob_before))?;
            let mut disk = MobDisk {
                path: &mob_path,
                fail: true,
                writes: 0,
            };
            let archive_edit = TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(archive(archive_before)),
                after: Some(archive(archive_after)),
            };
            let mob_edit = TransferEdit {
                target: target.clone(),
                before: Some(mob(mob_before)),
                after: Some(mob(mob_after)),
            };
            assert_eq!(
                crate::mobs::commit_journal_state(
                    &path,
                    archive_edit.clone(),
                    mob_edit.clone(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap()[owner],
                archive(archive_after)
            );
            assert_eq!(disk.read(&target), Ok(Some(mob(mob_before))));
            saves().remove(&path);
            let mut restarted = MobDisk {
                path: &mob_path,
                fail: false,
                writes: 0,
            };
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(restarted.read(&target), Ok(Some(mob(mob_after))));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), archive(archive_after))])
            );
            assert_eq!(archive_before + mob_before, archive_after + mob_after);
            assert_eq!(restarted.writes, 1);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut restarted), Ok(()));
            assert_eq!(restarted.writes, 1);
            assert_eq!(
                crate::mobs::commit_journal_state(&path, archive_edit, mob_edit, &mut restarted),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn plain_compare_archive_recovers_both_owners_once() -> std::io::Result<()> {
        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }
        let root = std::env::temp_dir().join(format!("mmc-plain-compare-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player = Uuid::new_v4();
        let owner = "fixture:plain_compare";
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut before = Image::from_nbt(player, &nbt).unwrap();
        before.slots[0] = ItemStack::new(7, &Item::DIAMOND);
        before.revision = 1;
        before.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let revision = before.revision + 1;
        let old = Nbt::from(before.slots[0].to_nbt().unwrap()).write_canonical();
        let new = Nbt::from(ItemStack::new(2, &Item::DIAMOND).to_nbt().unwrap()).write_canonical();
        let edit = moddedmc_api::abi::PlayerSlotEdit {
            slot: 0,
            expected: moddedmc_api::abi::Str::new(&old),
            replacement: moddedmc_api::abi::Str::new(&new),
        };
        let transfer = crate::player_transactions::fixture_plain_compare_transfer(
            before,
            owner,
            &[edit],
            vec![0],
            vec![5],
        )
        .unwrap();
        persist(&path, &HashMap::from([(owner.into(), vec![0])]))?;
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], vec![5]);
        assert_eq!(
            PlayerStorage(&storage)
                .read(&Target::Player(player))
                .unwrap(),
            transfer.edits[1].before
        );
        saves().remove(&path);
        drop(storage);
        let restarted = death_player_storage(&root);
        let mut adapter = PlayerStorage(&restarted);
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            let image = Image::decode(
                player,
                &adapter.read(&Target::Player(player)).unwrap().unwrap(),
            )
            .unwrap();
            let disk = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(image.slots[0].item_count + disk[owner][0], 7);
            assert_eq!(image.slots[0].item_count, 2);
            assert_eq!(image.revision, revision);
            assert_eq!(disk.len(), 1);
        }
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn journaled_block_pick_recovers_archive_debit_and_selected_slot_credit_once()
    -> std::io::Result<()> {
        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }
        let root = std::env::temp_dir().join(format!("mmc-block-pick-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player = Uuid::new_v4();
        let owner = "fixture:block_pick";
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut before = Image::from_nbt(player, &nbt).unwrap();
        before.selected = 4;
        before.revision = 1;
        before.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let picked =
            Nbt::from(ItemStack::new(2, &Item::DIAMOND).to_nbt().unwrap()).write_canonical();
        let edit = moddedmc_api::abi::PlayerSlotEdit {
            slot: 4,
            expected: moddedmc_api::abi::Str::new(&[]),
            replacement: moddedmc_api::abi::Str::new(&picked),
        };
        let transfer = crate::player_transactions::fixture_plain_compare_transfer(
            before,
            owner,
            &[edit],
            vec![5],
            vec![3],
        )
        .unwrap();
        persist(&path, &HashMap::from([(owner.into(), vec![5])]))?;
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], vec![3]);
        assert_eq!(
            PlayerStorage(&storage)
                .read(&Target::Player(player))
                .unwrap(),
            transfer.edits[1].before
        );
        saves().remove(&path);
        drop(storage);
        let restarted = death_player_storage(&root);
        let mut adapter = PlayerStorage(&restarted);
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            let image = Image::decode(
                player,
                &adapter.read(&Target::Player(player)).unwrap().unwrap(),
            )
            .unwrap();
            let disk = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(image.selected, 4);
            assert_eq!(image.slots[4].item_count, 2);
            assert_eq!(image.slots[4].item_count + disk[owner][0], 5);
            assert_eq!(image.revision, 2);
            assert_eq!(disk.len(), 1);
        }
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn atomic_give_journals_debit_and_recovers_player_credit_once() -> std::io::Result<()> {
        use crate::menu_checkpoint::{Image, transfer::player::PlayerStorage};
        use pumpkin_core::data::player_server::ServerPlayerData;
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use std::time::Duration;
        use uuid::Uuid;

        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }

            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }

        for interrupted in [false, true] {
            let root = std::env::temp_dir().join(format!("mmc-atomic-give-{}", Uuid::new_v4()));
            let path = root.join("moddedmc").join("saved_data.nbt");
            let player_path = root.join("players").join("data");
            let player = Uuid::new_v4();
            let owner = "fixture:atomic_give";
            let (_, nbt) = fixture_journal(player, owner, b"");
            let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
            storage
                .save_menu_snapshot(&player, None, nbt.clone())
                .unwrap();
            let image = Image::from_nbt(player, &nbt).unwrap();
            let stack = ItemStack::new(7, &Item::DIAMOND);
            let transfer =
                crate::player_transactions::fixture_give_transfer(image, owner, &stack).unwrap();
            let journal_key = super::transfer_key(transfer.id);
            persist(
                &path,
                &HashMap::from([(owner.to_owned(), transfer.edits[0].before.clone().unwrap())]),
            )?;
            let outcome = if interrupted {
                super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage)))
            } else {
                super::commit_transfer(&path, &transfer, &mut PlayerStorage(&storage))
            };
            let disk = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(disk.get(owner), Some(&Vec::new()));
            if interrupted {
                assert_eq!(
                    outcome,
                    TransferOutcome::CommittedPending(ReplayError::Unavailable)
                );
                assert_eq!(
                    Transfer::decode(transfer.id, &disk[&journal_key]),
                    Some(transfer.clone())
                );
                assert_eq!(
                    PlayerStorage(&storage)
                        .read(&Target::Player(player))
                        .unwrap(),
                    transfer.edits[1].before
                );
            } else {
                assert_eq!(outcome, TransferOutcome::Applied);
                assert!(!disk.contains_key(&journal_key));
            }
            // Discard the in-memory archive and player storage, just as on restart.
            saves().remove(&path);
            drop(storage);
            let restarted = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
            let mut adapter = PlayerStorage(&restarted);
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            let after = adapter.read(&Target::Player(player)).unwrap().unwrap();
            assert_eq!(Some(&after), transfer.edits[1].after.as_ref());
            let image = Image::decode(player, &after).unwrap();
            assert_eq!(
                image
                    .slots
                    .iter()
                    .filter(|slot| slot.are_items_and_components_equal(&stack))
                    .map(|slot| u32::from(slot.item_count))
                    .sum::<u32>(),
                7
            );
            assert_eq!(image.revision, 1);
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.to_owned(), Vec::new())])
            );
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            drop(restarted);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn equipped_compare_recovers_armor_swap_once() -> std::io::Result<()> {
        use crate::menu_checkpoint::transfer::player::PlayerStorage;
        use moddedmc_api::abi::{PlayerSlotEdit, Str};

        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }

        let root = std::env::temp_dir().join(format!("mmc-equipped-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player = Uuid::new_v4();
        let owner = "fixture:equipped";
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut before = Image::from_nbt(player, &nbt).unwrap();
        let iron = ItemStack::new(1, &Item::IRON_CHESTPLATE);
        let diamond = ItemStack::new(1, &Item::DIAMOND_CHESTPLATE);
        let gold = ItemStack::new(2, &Item::GOLD_INGOT);
        let hand = ItemStack::new(3, &Item::DIAMOND);
        before.slots[38] = iron.clone();
        before.slots[0] = gold.clone();
        before.revision = 1;
        before.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let bytes = |item: &ItemStack| Nbt::from(item.to_nbt().unwrap()).write_canonical().to_vec();
        let expected = bytes(&iron);
        let replacement = bytes(&diamond);
        let expected_hand = bytes(&gold);
        let replacement_hand = bytes(&hand);
        let archive = |armor: &[u8], held: &[u8]| {
            let mut image = Vec::new();
            image.extend_from_slice(&armor.len().to_le_bytes());
            image.extend_from_slice(armor);
            image.extend_from_slice(held);
            image
        };
        let owner_before = archive(&replacement, &replacement_hand);
        let owner_after = archive(&expected, &expected_hand);
        let transfer = crate::player_transactions::fixture_equipped_compare_transfer(
            before,
            owner,
            &[
                PlayerSlotEdit {
                    slot: 38,
                    expected: Str::new(&expected),
                    replacement: Str::new(&replacement),
                },
                PlayerSlotEdit {
                    slot: 0,
                    expected: Str::new(&expected_hand),
                    replacement: Str::new(&replacement_hand),
                },
            ],
            owner_before.clone(),
            owner_after.clone(),
        )
        .unwrap();
        persist(&path, &HashMap::from([(owner.to_owned(), owner_before)]))?;
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        let disk = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(disk[owner], owner_after);
        assert_eq!(
            Transfer::decode(transfer.id, &disk[&super::transfer_key(transfer.id)]),
            Some(transfer.clone())
        );
        assert_eq!(
            PlayerStorage(&storage)
                .read(&Target::Player(player))
                .unwrap(),
            transfer.edits[1].before
        );
        saves().remove(&path);
        drop(storage);

        let restarted = death_player_storage(&root);
        let mut adapter = PlayerStorage(&restarted);
        assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
        assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
        let image = Image::decode(
            player,
            &adapter.read(&Target::Player(player)).unwrap().unwrap(),
        )
        .unwrap();
        assert_eq!(bytes(&image.slots[38]), replacement);
        assert_eq!(bytes(&image.slots[0]), replacement_hand);
        assert_eq!(image.revision, 2);
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([(owner.to_owned(), owner_after)])
        );
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        saves().remove(&path);
        drop(restarted);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn item_use_archive_recovers_both_hands_without_duplication() -> std::io::Result<()> {
        use crate::menu_checkpoint::transfer::player::PlayerStorage;
        use moddedmc_api::abi::{PlayerSlotEdit, Str};

        struct Interrupted<'a>(PlayerStorage<'a>);
        impl Storage for Interrupted<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                self.0.read(target)
            }
            fn apply(&mut self, _: &TransferEdit) -> Result<(), ReplayError> {
                Err(ReplayError::Unavailable)
            }
        }

        for phased in [false, true] {
            let root = std::env::temp_dir().join(format!("mmc-item-use-{}", Uuid::new_v4()));
            let path = root.join("moddedmc").join("saved_data.nbt");
            let player = Uuid::new_v4();
            let owner = "fixture:item_use";
            let (_, mut nbt) = fixture_journal(player, owner, b"");
            let mut before = Image::from_nbt(player, &nbt).unwrap();
            before.selected = 4;
            before.slots[4] = ItemStack::new(7, &Item::DIAMOND);
            before.slots[40] = ItemStack::new(3, &Item::DIAMOND);
            before.revision = 1;
            before.write_nbt(&mut nbt).unwrap();
            let storage = death_player_storage(&root);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            let bytes = |count| {
                Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap()).write_canonical()
            };
            let (seven, two, three, six) = (bytes(7), bytes(2), bytes(3), bytes(6));
            let mut edits = vec![PlayerSlotEdit {
                slot: 4,
                expected: Str::new(&seven),
                replacement: Str::new(&two),
            }];
            if phased {
                edits.push(PlayerSlotEdit {
                    slot: 40,
                    expected: Str::new(&three),
                    replacement: Str::new(&six),
                });
            }
            let offhand = if phased { 6 } else { 3 };
            let archive_after = if phased { 10 } else { 13 };
            let transfer = crate::player_transactions::fixture_item_use_compare_transfer(
                before,
                owner,
                &edits,
                vec![8],
                vec![archive_after],
                phased,
            )
            .unwrap();
            persist(&path, &HashMap::from([(owner.to_owned(), vec![8])]))?;
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut Interrupted(PlayerStorage(&storage))),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            let disk = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(disk[owner], vec![archive_after]);
            assert_eq!(
                Transfer::decode(transfer.id, &disk[&super::transfer_key(transfer.id)]),
                Some(transfer.clone())
            );
            assert_eq!(
                PlayerStorage(&storage)
                    .read(&Target::Player(player))
                    .unwrap(),
                transfer.edits[1].before
            );
            saves().remove(&path);
            drop(storage);

            let restarted = death_player_storage(&root);
            let mut adapter = PlayerStorage(&restarted);
            for _ in 0..2 {
                assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
                let image = Image::decode(
                    player,
                    &adapter.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                let disk = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(image.slots[4].item_count, 2);
                assert_eq!(image.slots[40].item_count, offhand);
                assert_eq!(
                    image.slots[4].item_count + image.slots[40].item_count + disk[owner][0],
                    18
                );
                assert_eq!(image.selected, 4);
                assert_eq!(image.revision, 2);
                assert_eq!(
                    disk,
                    HashMap::from([(owner.to_owned(), vec![archive_after])])
                );
            }
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            drop(restarted);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "subprocess for borrowed stack journal crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn borrowed_stack_archive_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let storage = death_player_storage(&root);
        let _ = super::commit_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut PlayerStorage(&storage),
        );
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn borrowed_stack_archive_conserves_contents_across_crash() -> std::io::Result<()> {
        use moddedmc_api::abi::Str;
        use pumpkin_data::data_component_impl::CustomDataImpl;

        let owner = "fixture:borrowed_stack";
        let stack = |count: i8| {
            let mut stack = ItemStack::new(1, &Item::DIAMOND);
            let mut data = NbtCompound::new();
            data.put(
                "moddedmc:data",
                NbtTag::ByteArray(vec![count].into_boxed_slice()),
            );
            stack.set_data_component(CustomDataImpl::new(data));
            stack
        };
        let bytes = |stack: &ItemStack| Nbt::from(stack.to_nbt().unwrap()).write_canonical();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            for (slot, held_before, held_after, archive_before, archive_after) in
                [(4, 7, 2, 3, 8), (40, 2, 7, 8, 3)]
            {
                let root =
                    std::env::temp_dir().join(format!("mmc-borrowed-stack-{}", Uuid::new_v4()));
                let path = root.join("data.nbt");
                let player = Uuid::new_v4();
                let (_, mut nbt) = fixture_journal(player, owner, b"");
                let mut image = Image::from_nbt(player, &nbt).unwrap();
                image.selected = 4;
                image.slots[slot] = stack(held_before);
                image.revision = 1;
                image.write_nbt(&mut nbt).unwrap();
                let storage = death_player_storage(&root);
                storage.save_menu_snapshot(&player, None, nbt).unwrap();
                drop(storage);
                let before = bytes(&stack(held_before));
                let after = bytes(&stack(held_after));
                let transfer = crate::player_transactions::fixture_borrowed_stack_archive_transfer(
                    image,
                    owner,
                    slot,
                    (Str::new(&before), Str::new(&after)),
                    vec![archive_before],
                    vec![archive_after],
                )
                .unwrap();
                persist(
                    &path,
                    &HashMap::from([(owner.to_owned(), vec![archive_before])]),
                )?;
                std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
                let result = std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "saved_data::tests::borrowed_stack_archive_crash_child",
                    ])
                    .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                    .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                    .env("MODDEDMC_CRASH_AT", boundary)
                    .current_dir(&root)
                    .output()?;
                assert!(!result.status.success(), "{result:?}");
                assert_ne!(result.status.code(), Some(101), "{result:?}");
                let restarted = death_player_storage(&root);
                let mut adapter = PlayerStorage(&restarted);
                for _ in 0..2 {
                    saves().remove(&path);
                    assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
                    let image = Image::decode(
                        player,
                        &adapter.read(&Target::Player(player)).unwrap().unwrap(),
                    )
                    .unwrap();
                    let disk = decode(&std::fs::read(&path)?).unwrap();
                    let held = &image.slots[slot];
                    let data = held.get_data_component::<CustomDataImpl>().unwrap();
                    let contents = data.data.get_byte_array("moddedmc:data").unwrap();
                    assert_eq!(held.item_count, 1);
                    assert_eq!(
                        contents[0],
                        if committed { held_after } else { held_before }
                    );
                    assert_eq!(
                        disk[owner],
                        vec![if committed {
                            archive_after
                        } else {
                            archive_before
                        }]
                    );
                    assert_eq!(i32::from(contents[0]) + i32::from(disk[owner][0]), 10);
                    assert_eq!(image.revision, if committed { 2 } else { 1 });
                    assert!(!disk.contains_key(&super::transfer_key(transfer.id)));
                }
                saves().remove(&path);
                drop(restarted);
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn overflow_give_recovers_player_credit_and_one_ground_publication() -> std::io::Result<()> {
        use crate::menu_checkpoint::{Image, transfer::player::PlayerStorage};
        use pumpkin_core::data::player_server::ServerPlayerData;
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use std::time::Duration;
        use uuid::Uuid;

        struct StorageWithOutput<'a> {
            player: PlayerStorage<'a>,
            output: Uuid,
            interrupted: bool,
        }
        impl Storage for StorageWithOutput<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                if target == &Target::Entity(self.output) {
                    Ok(None)
                } else {
                    self.player.read(target)
                }
            }

            fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
                if self.interrupted {
                    Err(ReplayError::Unavailable)
                } else {
                    self.player.apply(edit)
                }
            }
        }

        for interrupted in [false, true] {
            let root = std::env::temp_dir().join(format!("mmc-overflow-give-{}", Uuid::new_v4()));
            let path = root.join("moddedmc").join("saved_data.nbt");
            let player_path = root.join("players").join("data");
            let player = Uuid::new_v4();
            let owner = "fixture:overflow_give";
            let (_, mut nbt) = fixture_journal(player, owner, b"");
            let mut image = Image::from_nbt(player, &nbt).unwrap();
            image.slots[..36].fill(ItemStack::new(64, &Item::STONE));
            image.slots[0] = ItemStack::new(61, &Item::DIAMOND);
            image.revision = 1;
            image.write_nbt(&mut nbt).unwrap();
            let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            let stack = ItemStack::new(7, &Item::DIAMOND);
            let transfer =
                crate::player_transactions::fixture_give_overflow_transfer(image, owner, &stack)
                    .unwrap();
            let Target::Publication(output) = transfer.edits[2].target else {
                return Err(std::io::Error::other("missing overflow publication"));
            };
            let journal_key = super::transfer_key(transfer.id);
            let output_key = super::drop_key(output);
            persist(
                &path,
                &HashMap::from([(owner.to_owned(), transfer.edits[0].before.clone().unwrap())]),
            )?;
            let mut adapter = StorageWithOutput {
                player: PlayerStorage(&storage),
                output,
                interrupted,
            };
            let outcome = super::commit_transfer(&path, &transfer, &mut adapter);
            let disk = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(disk.get(owner), Some(&Vec::new()));
            if interrupted {
                assert_eq!(
                    outcome,
                    TransferOutcome::CommittedPending(ReplayError::Unavailable)
                );
                assert!(disk.contains_key(&journal_key));
                assert!(!disk.contains_key(&output_key));
                assert_eq!(
                    adapter.read(&Target::Player(player)).unwrap(),
                    transfer.edits[1].before
                );
            } else {
                assert_eq!(outcome, TransferOutcome::Applied);
                assert!(!disk.contains_key(&journal_key));
                assert!(disk.contains_key(&output_key));
            }
            saves().remove(&path);
            drop(storage);
            let restarted = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
            let mut adapter = StorageWithOutput {
                player: PlayerStorage(&restarted),
                output,
                interrupted: false,
            };
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            let after = adapter.read(&Target::Player(player)).unwrap().unwrap();
            let image = Image::decode(player, &after).unwrap();
            assert_eq!(image.slots[0].item_count, 64);
            assert_eq!(image.revision, 2);
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled.len(), 2);
            assert_eq!(settled.get(owner), Some(&Vec::new()));
            let pending = &settled[&output_key];
            let plan = super::DropPlan::decode(output, pending).unwrap();
            let item = plan.record.get_compound("Item").unwrap();
            let item_bytes = pumpkin_nbt::Nbt::from(item.clone()).write_canonical();
            let ground =
                crate::stacks::read_stack(moddedmc_api::abi::Str::new(&item_bytes)).unwrap();
            assert!(ground.are_items_and_components_equal(&stack));
            assert_eq!(ground.item_count, 4);
            assert_eq!(
                u16::from(image.slots[0].item_count - 61) + u16::from(ground.item_count),
                7
            );
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert!(super::acknowledge_drop(&path, &output_key, pending));
            assert!(!super::acknowledge_drop(&path, &output_key, pending));
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.to_owned(), Vec::new())])
            );
            saves().remove(&path);
            drop(restarted);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    // Persist the real player file while simulating a durable source whose
    // write can fail after the player write succeeds.
    struct CursorStorage<'a> {
        player: crate::menu_checkpoint::transfer::player::PlayerStorage<'a>,
        source: DiskImages,
    }

    impl Storage for CursorStorage<'_> {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if matches!(target, Target::Player(_)) {
                self.player.read(target)
            } else {
                self.source.read(target)
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if matches!(edit.target, Target::Player(_)) {
                self.player.apply(edit)
            } else {
                self.source.apply(edit)
            }
        }
    }

    struct HandEntityDisk<'a> {
        player: PlayerStorage<'a>,
        actor: ActorPayloadDisk,
    }

    impl Storage for HandEntityDisk<'_> {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if matches!(target, Target::Player(_)) {
                self.player.read(target)
            } else {
                self.actor.read(target)
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if matches!(edit.target, Target::Player(_)) {
                self.player.apply(edit)?;
                super::crash_at("host_after_guarded_xp_player");
            } else {
                self.actor.apply(edit)?;
            }
            super::crash_at("host_after_hand_entity_participant");
            Ok(())
        }
    }

    #[test]
    #[ignore = "subprocess for held item and entity crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn hand_entity_crash_child() -> std::io::Result<()> {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
        let storage = death_player_storage(&root);
        let mut disk = HandEntityDisk {
            player: PlayerStorage(&storage),
            actor: ActorPayloadDisk {
                path: root.join("actor.nbt"),
                target: transfer.edits[0].target.clone(),
                writes: 0,
            },
        };
        if transfer
            .edits
            .iter()
            .any(|edit| matches!(edit.target, Target::Archive(_)))
        {
            let _ = crate::stacks::commit_ground_take(&root.join("data.nbt"), &transfer, &mut disk);
        } else {
            let _ = crate::player_transactions::commit_actor_transfer(
                &root.join("data.nbt"),
                &transfer,
                &mut disk,
            );
        }
        Err(std::io::Error::other(
            "crash injection did not terminate the process",
        ))
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn hand_entity_compare_crash_restart_conserves_inventory() -> std::io::Result<()> {
        use moddedmc_api::abi::{ActorPayloadEdit, ManagedMobStateEdit, Str, Vec3};

        let stack_bytes = |count| {
            if count == 0 {
                Vec::new()
            } else {
                Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                    .write_canonical()
                    .to_vec()
            }
        };
        for (mob, managed) in [(false, false), (true, false), (true, true)] {
            for (slot, hand_old, actor_old, hand_new, actor_new) in
                [(0, 7, 2, 0, 9), (40, 0, 9, 7, 2)]
            {
                for (boundary, committed, applied) in [
                    ("host_before_transfer_commit", false, 0),
                    ("host_after_transfer_commit", true, 0),
                    ("host_after_hand_entity_participant", true, 1),
                    ("host_before_transfer_retirement", true, 2),
                ] {
                    let root =
                        std::env::temp_dir().join(format!("mmc-hand-entity-{}", Uuid::new_v4()));
                    let path = root.join("data.nbt");
                    let player = Uuid::new_v4();
                    let actor = Uuid::new_v4();
                    let target = Target::Entity(actor);
                    let player_target = Target::Player(player);
                    let (_, mut nbt) = fixture_journal(player, "fixture:hand_entity", b"");
                    let mut image = Image::from_nbt(player, &nbt).unwrap();
                    image.slots[slot] = if hand_old == 0 {
                        ItemStack::EMPTY.clone()
                    } else {
                        ItemStack::new(hand_old, &Item::DIAMOND)
                    };
                    image.revision = 1;
                    image.write_nbt(&mut nbt).unwrap();
                    let storage = death_player_storage(&root);
                    storage.save_menu_snapshot(&player, None, nbt).unwrap();
                    let (marker, key, carrier) = if mob {
                        ("mob", "state", "minecraft:pig")
                    } else {
                        ("native_actor", "native_actor_data", "minecraft:interaction")
                    };
                    let mut namespace = NbtCompound::new();
                    namespace.put_string(marker, "fixture:inventory".into());
                    namespace.put(
                        key,
                        NbtTag::ByteArray(
                            stack_bytes(actor_old)
                                .into_iter()
                                .map(u8::cast_signed)
                                .collect(),
                        ),
                    );
                    let mut data = NbtCompound::new();
                    data.put_compound("moddedmc", namespace);
                    let mut record = NbtCompound::new();
                    record.put_uuid("UUID", actor);
                    record.put_string("id", carrier.into());
                    record.put_compound("data", data);
                    let actor_before =
                        crate::menu_checkpoint::transfer::entity::encode("world", actor, &record)
                            .unwrap();
                    let hand_before = stack_bytes(hand_old);
                    let hand_after = stack_bytes(hand_new);
                    let payload_before = stack_bytes(actor_old);
                    let payload_after = stack_bytes(actor_new);
                    let payload = ActorPayloadEdit {
                        expected: Str::new(&payload_before),
                        replacement: Str::new(&payload_after),
                    };
                    let transfer = if managed {
                        let mut after = Image::decode(player, &image.encode().unwrap()).unwrap();
                        after.slots[slot] = if hand_new == 0 {
                            ItemStack::EMPTY.clone()
                        } else {
                            ItemStack::new(hand_new, &Item::DIAMOND)
                        };
                        after.revision += 1;
                        crate::player_transactions::fixture_managed_mob_transfer(
                            &image,
                            &after,
                            &record,
                            &ManagedMobStateEdit {
                                uuid: *actor.as_bytes(),
                                position: Vec3([0.0; 3]),
                                expected: payload.expected,
                                replacement: payload.replacement,
                            },
                            "fixture:inventory",
                        )
                    } else {
                        crate::player_transactions::fixture_hand_entity_transfer(
                            image,
                            slot,
                            Str::new(&hand_before),
                            Str::new(&hand_after),
                            &payload,
                            &record,
                            mob,
                        )
                    }
                    .unwrap();
                    persist(&path, &HashMap::new())?;
                    std::fs::write(root.join("actor.nbt"), &actor_before)?;
                    std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
                    drop(storage);
                    let result = std::process::Command::new(std::env::current_exe()?)
                        .args([
                            "--ignored",
                            "--exact",
                            "saved_data::tests::hand_entity_crash_child",
                        ])
                        .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                        .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                        .env("MODDEDMC_CRASH_AT", boundary)
                        .current_dir(&root)
                        .output()?;
                    assert!(!result.status.success(), "{result:?}");
                    assert_ne!(result.status.code(), Some(101), "{result:?}");
                    let journal = decode(&std::fs::read(&path)?).unwrap();
                    assert_eq!(
                        journal.contains_key(&super::transfer_key(transfer.id)),
                        committed
                    );
                    let restarted = death_player_storage(&root);
                    let mut disk = HandEntityDisk {
                        player: PlayerStorage(&restarted),
                        actor: ActorPayloadDisk {
                            path: root.join("actor.nbt"),
                            target: target.clone(),
                            writes: 0,
                        },
                    };
                    let mut applied_count = 0;
                    for edit in &transfer.edits {
                        let actual = disk.read(&edit.target).unwrap();
                        if actual == edit.after {
                            applied_count += 1;
                        } else {
                            assert_eq!(actual, edit.before);
                        }
                    }
                    assert_eq!(applied_count, applied);
                    for _ in 0..2 {
                        saves().remove(&path);
                        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                        assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
                        let recovered =
                            Image::decode(player, &disk.read(&player_target).unwrap().unwrap())
                                .unwrap();
                        let entity = disk.read(&target).unwrap().unwrap();
                        let wrapper = crate::content::read_nbt(&entity).unwrap();
                        let namespace = wrapper
                            .get_compound("record")
                            .unwrap()
                            .get_compound("data")
                            .unwrap()
                            .get_compound("moddedmc")
                            .unwrap();
                        let Some(NbtTag::ByteArray(bytes)) = namespace.get(key) else {
                            return Err(std::io::Error::other("missing recovered payload"));
                        };
                        let payload: Vec<_> =
                            bytes.iter().map(|byte| byte.cast_unsigned()).collect();
                        let held = if recovered.slots[slot].is_empty() {
                            0
                        } else {
                            recovered.slots[slot].item_count
                        };
                        let stored = crate::stacks::read_stack(Str::new(&payload)).unwrap();
                        assert_eq!(held, if committed { hand_new } else { hand_old });
                        assert_eq!(
                            stored.item_count,
                            if committed { actor_new } else { actor_old }
                        );
                        assert_eq!(held + stored.item_count, hand_old + actor_old);
                        for edit in &transfer.edits {
                            assert_eq!(
                                disk.read(&edit.target),
                                Ok(if committed {
                                    edit.after.clone()
                                } else {
                                    edit.before.clone()
                                })
                            );
                        }
                    }
                    if committed {
                        assert_eq!(
                            super::commit_transfer(&path, &transfer, &mut disk),
                            TransferOutcome::Rejected(ReplayError::Stale)
                        );
                    }
                    saves().remove(&path);
                    drop(restarted);
                    std::fs::remove_dir_all(root)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn guarded_xp_custody_crash_restart_conserves_experience() -> std::io::Result<()> {
        let owner = "fixture:backpack";
        for (amount, remainder) in [(5u64, (16u32, 1u32)), (21, (7, 0))] {
            for (boundary, committed, entity_applied, player_applied) in [
                ("host_before_transfer_commit", false, false, false),
                ("host_after_transfer_commit", true, false, false),
                ("host_after_hand_entity_participant", true, true, false),
                ("host_after_guarded_xp_player", true, true, true),
                ("host_before_transfer_retirement", true, true, true),
            ] {
                let root = std::env::temp_dir().join(format!("mmc-xp-custody-{}", Uuid::new_v4()));
                let path = root.join("data.nbt");
                let player = Uuid::new_v4();
                let orb = Uuid::new_v4();
                let player_target = Target::Player(player);
                let orb_target = Target::Entity(orb);
                let (_, mut nbt) = fixture_journal(player, owner, b"");
                let mut image = Image::from_nbt(player, &nbt).unwrap();
                image.slots[38] = ItemStack::new(1, &Item::DIAMOND);
                image.cursor = ItemStack::new(2, &Item::DIAMOND);
                image.revision = 1;
                image.write_nbt(&mut nbt).unwrap();
                let before = image.encode().unwrap();
                let storage = death_player_storage(&root);
                storage
                    .save_menu_snapshot(&player, None, nbt.clone())
                    .unwrap();
                image.revision += 1;
                let after = image.encode().unwrap();
                let mut record = NbtCompound::new();
                record.put_uuid("UUID", orb);
                record.put_string("id", "minecraft:experience_orb".into());
                record.put_short("Value", 7);
                record.put_int("Count", 3);
                let archive_before = 9u64.to_le_bytes();
                let archive_after = (9 + amount).to_le_bytes();
                let (transfer, _) = crate::stacks::experience_transfer(
                    "world",
                    &record,
                    owner.into(),
                    remainder,
                    (&archive_before, &archive_after),
                    Some(TransferEdit {
                        target: player_target.clone(),
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                    }),
                )
                .unwrap();
                let actor_before = transfer.edits[0].before.as_ref().unwrap();
                let actor_after = &transfer.edits[0].after;
                persist(
                    &path,
                    &HashMap::from([(owner.into(), archive_before.to_vec())]),
                )?;
                std::fs::write(root.join("actor.nbt"), actor_before)?;
                std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
                // A stale carrier image must prevent the archive and orb decision.
                let mut stale = Image::decode(player, &before).unwrap();
                stale.cursor = ItemStack::EMPTY.clone();
                let mut stale_nbt = nbt.clone();
                stale.write_nbt(&mut stale_nbt).unwrap();
                storage
                    .save_menu_snapshot(&player, None, stale_nbt)
                    .unwrap();
                let mut disk = HandEntityDisk {
                    player: PlayerStorage(&storage),
                    actor: ActorPayloadDisk {
                        path: root.join("actor.nbt"),
                        target: orb_target.clone(),
                        writes: 0,
                    },
                };
                assert_eq!(
                    crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
                    TransferOutcome::Rejected(ReplayError::Stale)
                );
                assert_eq!(disk.read(&orb_target), Ok(Some(actor_before.clone())));
                assert_eq!(
                    decode(&std::fs::read(&path)?).unwrap(),
                    HashMap::from([(owner.into(), archive_before.to_vec())])
                );
                storage.save_menu_snapshot(&player, None, nbt).unwrap();
                drop(storage);
                saves().remove(&path);
                let result = std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "saved_data::tests::hand_entity_crash_child",
                    ])
                    .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                    .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                    .env("MODDEDMC_CRASH_AT", boundary)
                    .current_dir(&root)
                    .output()?;
                assert!(!result.status.success(), "{result:?}");
                assert_ne!(result.status.code(), Some(101), "{result:?}");
                let journal = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    journal.contains_key(&super::transfer_key(transfer.id)),
                    committed
                );
                let storage = death_player_storage(&root);
                let mut disk = HandEntityDisk {
                    player: PlayerStorage(&storage),
                    actor: ActorPayloadDisk {
                        path: root.join("actor.nbt"),
                        target: orb_target.clone(),
                        writes: 0,
                    },
                };
                assert_eq!(
                    disk.read(&orb_target),
                    Ok(if entity_applied {
                        actor_after.clone()
                    } else {
                        Some(actor_before.clone())
                    })
                );
                assert_eq!(
                    disk.read(&player_target),
                    Ok(Some(if player_applied {
                        after.clone()
                    } else {
                        before.clone()
                    }))
                );
                for _ in 0..2 {
                    saves().remove(&path);
                    assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                    let journal = decode(&std::fs::read(&path)?).unwrap();
                    assert_eq!(journal.len(), 1);
                    let archive = u64::from_le_bytes(journal[owner].as_slice().try_into().unwrap());
                    let orb_bytes = disk.read(&orb_target).unwrap();
                    let remaining = orb_bytes.as_ref().map_or(0, |bytes| {
                        let wrapper = crate::content::read_nbt(bytes).unwrap();
                        let record = wrapper.get_compound("record").unwrap();
                        u64::try_from(record.get_short("Value").unwrap()).unwrap()
                            * u64::try_from(record.get_int("Count").unwrap()).unwrap()
                    });
                    assert_eq!(archive + remaining, 30);
                    assert_eq!(archive, if committed { 9 + amount } else { 9 });
                    assert_eq!(
                        disk.read(&player_target),
                        Ok(Some(if committed {
                            after.clone()
                        } else {
                            before.clone()
                        }))
                    );
                }
                if committed {
                    assert_eq!(
                        crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
                        TransferOutcome::Rejected(ReplayError::Stale)
                    );
                }
                saves().remove(&path);
                drop(storage);
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::too_many_lines)]
    fn guarded_ground_item_recovers_with_exact_player_custody() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-item-custody-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:backpack";
        let player = Uuid::new_v4();
        let item = Uuid::new_v4();
        let player_target = Target::Player(player);
        let item_target = Target::Entity(item);
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        image.cursor = ItemStack::new(2, &Item::DIAMOND);
        image.revision = 1;
        image.write_nbt(&mut nbt).unwrap();
        let before = image.encode().unwrap();
        image.revision += 1;
        let after = image.encode().unwrap();
        let storage = death_player_storage(&root);
        storage
            .save_menu_snapshot(&player, None, nbt.clone())
            .unwrap();
        let stack = ItemStack::new(5, &Item::DIAMOND).to_nbt().unwrap();
        let stack_bytes = Nbt::from(stack.clone()).write_canonical().to_vec();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", item);
        record.put_string("id", "minecraft:item".into());
        record.put_short("PickupDelay", 10);
        record.put_compound("Item", stack);
        let (transfer, remaining) = crate::stacks::ground_archive_transfer(
            "world",
            item,
            &record,
            owner.into(),
            &stack_bytes,
            3,
            (b"0", b"3"),
            Some(TransferEdit {
                target: player_target.clone(),
                before: Some(before.clone()),
                after: Some(after.clone()),
            }),
        )
        .unwrap();
        assert_eq!(remaining.item_count, 2);
        let actor_before = transfer.edits[0].before.as_ref().unwrap();
        let actor_after = transfer.edits[0].after.clone();
        persist(&path, &HashMap::from([(owner.into(), b"0".to_vec())]))?;
        std::fs::write(root.join("actor.nbt"), actor_before)?;
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        let mut stale = Image::decode(player, &before).unwrap();
        stale.cursor = ItemStack::EMPTY.clone();
        let mut stale_nbt = nbt.clone();
        stale.write_nbt(&mut stale_nbt).unwrap();
        storage
            .save_menu_snapshot(&player, None, stale_nbt)
            .unwrap();
        let mut disk = HandEntityDisk {
            player: PlayerStorage(&storage),
            actor: ActorPayloadDisk {
                path: root.join("actor.nbt"),
                target: item_target.clone(),
                writes: 0,
            },
        };
        assert_eq!(
            crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        assert_eq!(disk.read(&item_target), Ok(Some(actor_before.clone())));
        assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], b"0");
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        drop(storage);
        saves().remove(&path);
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::tests::hand_entity_crash_child",
            ])
            .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
            .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_hand_entity_participant")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        let storage = death_player_storage(&root);
        let mut disk = HandEntityDisk {
            player: PlayerStorage(&storage),
            actor: ActorPayloadDisk {
                path: root.join("actor.nbt"),
                target: item_target.clone(),
                writes: 0,
            },
        };
        assert_eq!(disk.read(&item_target), Ok(actor_after.clone()));
        assert_eq!(disk.read(&player_target), Ok(Some(before)));
        for _ in 0..2 {
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&item_target), Ok(actor_after.clone()));
            assert_eq!(disk.read(&player_target), Ok(Some(after.clone())));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), b"3".to_vec())])
            );
        }
        assert_eq!(disk.actor.writes, 0);
        saves().remove(&path);
        drop(storage);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    struct PlacedGroundDisk {
        ground: ActorPayloadDisk,
        cells: Vec<ActorPayloadDisk>,
    }

    impl Storage for PlacedGroundDisk {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if matches!(target, Target::Cell { .. }) {
                self.cells
                    .iter_mut()
                    .find(|cell| cell.target == *target)
                    .ok_or(ReplayError::Unavailable)?
                    .read(target)
            } else {
                self.ground.read(target)
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if matches!(edit.target, Target::Cell { .. }) {
                self.cells
                    .iter_mut()
                    .find(|cell| cell.target == edit.target)
                    .ok_or(ReplayError::Unavailable)?
                    .apply(edit)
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
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
        let mut disk = PlacedGroundDisk {
            ground: ActorPayloadDisk {
                path: root.join("ground"),
                target: transfer.edits[0].target.clone(),
                writes: 0,
            },
            cells: transfer
                .edits
                .iter()
                .filter(|edit| matches!(edit.target, Target::Cell { .. }))
                .enumerate()
                .map(|(index, edit)| ActorPayloadDisk {
                    path: root.join(format!("cell-{index}")),
                    target: edit.target.clone(),
                    writes: 0,
                })
                .collect(),
        };
        let _ = crate::stacks::commit_ground_take(&root.join("data.nbt"), &transfer, &mut disk);
        Err(std::io::Error::other(
            "crash injection did not terminate the process",
        ))
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn placed_ground_collection_recovers_exact_cell_and_archive() -> std::io::Result<()> {
        for (experience, delay, source_count, cell_count) in [
            (false, 10, 5, 1),
            (false, i16::MAX, 5, 1),
            (false, i16::MAX, 7, 1),
            (true, 0, 0, 1),
            (false, 10, 5, 2),
            (false, i16::MAX, 7, 2),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-placed-ground-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:placed_storage";
            let id = Uuid::new_v4();
            let ground = Target::Entity(id);
            let mut record = NbtCompound::new();
            record.put_uuid("UUID", id);
            let mut transfer = if experience {
                record.put_string("id", "minecraft:experience_orb".into());
                record.put_short("Value", 5);
                record.put_int("Count", 2);
                crate::stacks::experience_transfer(
                    "world",
                    &record,
                    owner.into(),
                    (5, 1),
                    (b"0", b"5"),
                    None,
                )
                .unwrap()
                .0
            } else {
                record.put_string("id", "minecraft:item".into());
                record.put_short("PickupDelay", delay);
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
                let (transfer, remainder) = if delay == i16::MAX {
                    assert!(legacy.is_none());
                    crate::stacks::ground_archive_transfer_with_policy(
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
                    .unwrap()
                } else {
                    legacy.unwrap()
                };
                assert_eq!(remainder.item_count, source_count - 5);
                transfer
            };
            let cell_image = |x, revision| {
                let mut state = NbtCompound::new();
                state.put_string("Name", "fixture:placed_storage".into());
                let mut entity = NbtCompound::new();
                entity.put_string("id", "fixture:placed_storage".into());
                entity.put_int("x", x);
                entity.put_int("y", 64);
                entity.put_int("z", 2);
                entity.put_int("revision", revision);
                let mut image = NbtCompound::new();
                image.put_compound("state", state);
                image.put_compound("entity", entity);
                Nbt::from(image).write_canonical().to_vec()
            };
            let cells: Vec<_> = (0..cell_count)
                .map(|index| {
                    let x = 1 + index;
                    let target = Target::Cell {
                        dimension: "world".into(),
                        pos: [x, 64, 2],
                    };
                    let before = cell_image(x, 1);
                    let after = cell_image(x, 2);
                    transfer.edits.push(TransferEdit {
                        target: target.clone(),
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                    });
                    (target, before, after)
                })
                .collect();
            let ground_before = transfer.edits[0].before.clone();
            let ground_after = transfer.edits[0].after.clone();
            persist(&path, &HashMap::from([(owner.into(), b"0".to_vec())]))?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            std::fs::write(root.join("ground"), ground_before.as_ref().unwrap())?;
            for (index, (_, before, _)) in cells.iter().enumerate() {
                std::fs::write(root.join(format!("cell-{index}")), before)?;
            }
            // Make only the last cell stale: every preceding participant must
            // remain unmodified even when its image matches.
            let stale = cell_image(cell_count, 3);
            std::fs::write(root.join(format!("cell-{}", cell_count - 1)), &stale)?;
            let mut disk = PlacedGroundDisk {
                ground: ActorPayloadDisk {
                    path: root.join("ground"),
                    target: ground.clone(),
                    writes: 0,
                },
                cells: cells
                    .iter()
                    .enumerate()
                    .map(|(index, (target, _, _))| ActorPayloadDisk {
                        path: root.join(format!("cell-{index}")),
                        target: target.clone(),
                        writes: 0,
                    })
                    .collect(),
            };
            assert_eq!(
                crate::stacks::commit_ground_take(&path, &transfer, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(disk.read(&ground), Ok(ground_before));
            assert_eq!(disk.ground.writes, 0);
            assert_eq!(decode(&std::fs::read(&path)?).unwrap()[owner], b"0");
            for (index, (target, before, _)) in cells.iter().enumerate() {
                let expected = if index + 1 == cells.len() {
                    &stale
                } else {
                    before
                };
                assert_eq!(disk.read(target), Ok(Some(expected.clone())));
                std::fs::write(root.join(format!("cell-{index}")), before)?;
            }
            assert!(disk.cells.iter().all(|cell| cell.writes == 0));
            saves().remove(&path);
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::placed_ground_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", "host_after_placed_ground_debit")
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            assert_eq!(disk.read(&ground), Ok(ground_after.clone()));
            for (target, before, _) in &cells {
                assert_eq!(disk.read(target), Ok(Some(before.clone())));
            }
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                assert_eq!(disk.read(&ground), Ok(ground_after.clone()));
                for (target, _, after) in &cells {
                    assert_eq!(disk.read(target), Ok(Some(after.clone())));
                }
                assert_eq!(
                    decode(&std::fs::read(&path)?).unwrap(),
                    HashMap::from([(owner.into(), b"5".to_vec())])
                );
            }
            assert_eq!(disk.ground.writes, 0);
            assert!(disk.cells.iter().all(|cell| cell.writes == 1));
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::too_many_lines)]
    fn hand_block_compare_recovers_both_directions_once() -> std::io::Result<()> {
        use moddedmc_api::abi::Str;

        let hand_bytes = |count| {
            if count == 0 {
                Vec::new()
            } else {
                Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                    .write_canonical()
                    .to_vec()
            }
        };
        let cell_bytes = |count| {
            let mut entity = NbtCompound::new();
            entity.put_string("id", "fixture:container".into());
            entity.put_int("x", 1);
            entity.put_int("y", 64);
            entity.put_int("z", 2);
            entity.put_compound(
                "stack",
                ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap(),
            );
            let mut state = NbtCompound::new();
            state.put_string("Name", "fixture:container".into());
            let mut cell = NbtCompound::new();
            cell.put_compound("state", state);
            cell.put_compound("entity", entity);
            Nbt::from(cell).write_canonical().to_vec()
        };
        for (slot, hand_old, cell_old, hand_new, cell_new) in [(0, 7, 2, 0, 9), (40, 0, 9, 7, 2)] {
            let root = std::env::temp_dir().join(format!("mmc-hand-block-{}", Uuid::new_v4()));
            let path = root.join("moddedmc").join("saved_data.nbt");
            let player = Uuid::new_v4();
            let (_, mut nbt) = fixture_journal(player, "fixture:hand_block", b"");
            let mut before = Image::from_nbt(player, &nbt).unwrap();
            if hand_old != 0 {
                before.slots[slot] = ItemStack::new(hand_old, &Item::DIAMOND);
            } else {
                before.slots[slot] = ItemStack::EMPTY.clone();
            }
            before.revision = 1;
            before.write_nbt(&mut nbt).unwrap();
            let storage = death_player_storage(&root);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            let cell = Target::Cell {
                dimension: "world".into(),
                pos: [1, 64, 2],
            };
            let cell_before = cell_bytes(cell_old);
            let cell_after = cell_bytes(cell_new);
            let transfer = crate::player_transactions::fixture_hand_block_transfer(
                before,
                slot,
                Str::new(&hand_bytes(hand_old)),
                Str::new(&hand_bytes(hand_new)),
                TransferEdit {
                    target: cell.clone(),
                    before: Some(cell_before.clone()),
                    after: Some(cell_after.clone()),
                },
            )
            .unwrap();
            persist(&path, &HashMap::new())?;
            let mut adapter = CursorStorage {
                player: PlayerStorage(&storage),
                source: DiskImages {
                    values: HashMap::from([(cell.clone(), cell_before.clone())]),
                    fail_after: Some(0),
                    ..DiskImages::default()
                },
            };
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(
                adapter.read(&Target::Player(player)),
                Ok(transfer.edits[0].after.clone())
            );
            assert_eq!(adapter.read(&cell), Ok(Some(cell_before)));
            let journal = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                Transfer::decode(transfer.id, &journal[&super::transfer_key(transfer.id)]),
                Some(transfer.clone())
            );
            let source_disk = adapter.source.values;
            saves().remove(&path);
            drop(storage);
            let restarted = death_player_storage(&root);
            let mut adapter = CursorStorage {
                player: PlayerStorage(&restarted),
                source: DiskImages {
                    values: source_disk,
                    ..DiskImages::default()
                },
            };
            for _ in 0..2 {
                super::recover_transfers(&path, &mut adapter).unwrap();
                let image = Image::decode(
                    player,
                    &adapter.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                let recovered = adapter.read(&cell).unwrap().unwrap();
                assert_eq!(recovered, cell_after);
                let tag = crate::content::read_nbt(&recovered).unwrap();
                let stack = tag
                    .get_compound("entity")
                    .unwrap()
                    .get_compound("stack")
                    .unwrap();
                let count = if image.slots[slot].is_empty() {
                    0
                } else {
                    image.slots[slot].item_count
                };
                assert_eq!(count, hand_new);
                assert_eq!(
                    i32::from(count) + stack.get_int("count").unwrap(),
                    i32::from(hand_old + cell_old)
                );
                assert_eq!(image.revision, 2);
                assert_eq!(adapter.source.writes, 1);
                assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
            }
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            drop(restarted);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn block_give_overflow_recovers_cell_player_and_publication_once() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-block-give-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player = Uuid::new_v4();
        let (_, mut nbt) = fixture_journal(player, "fixture:block_give", b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        image.slots[..36].fill(ItemStack::new(64, &Item::STONE));
        image.slots[0] = ItemStack::new(61, &Item::DIAMOND);
        image.revision = 1;
        image.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let cell = Target::Cell {
            dimension: String::new(),
            pos: [1, 64, 2],
        };
        let transfer = crate::player_transactions::fixture_block_give_overflow_transfer(
            image,
            TransferEdit {
                target: cell.clone(),
                before: Some(vec![7]),
                after: Some(vec![0]),
            },
            &ItemStack::new(7, &Item::DIAMOND),
        )
        .unwrap();
        let Target::Publication(output) = transfer.edits[2].target else {
            return Err(std::io::Error::other("missing overflow publication"));
        };
        let output_key = super::drop_key(output);
        persist(&path, &HashMap::new())?;
        let mut adapter = CursorStorage {
            player: PlayerStorage(&storage),
            source: DiskImages {
                values: HashMap::from([(cell.clone(), vec![8])]),
                fail_after: Some(0),
                ..DiskImages::default()
            },
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        assert_eq!(
            adapter.read(&Target::Player(player)),
            Ok(transfer.edits[0].before.clone())
        );
        assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
        adapter.source.values.insert(cell.clone(), vec![7]);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert!(
            !decode(&std::fs::read(&path)?)
                .unwrap()
                .contains_key(&output_key)
        );
        let source_disk = adapter.source.values;
        saves().remove(&path);
        drop(storage);
        let restarted = death_player_storage(&root);
        let mut adapter = CursorStorage {
            player: PlayerStorage(&restarted),
            source: DiskImages {
                values: source_disk,
                ..DiskImages::default()
            },
        };
        for _ in 0..2 {
            super::recover_transfers(&path, &mut adapter).unwrap();
            let image = Image::decode(
                player,
                &adapter.read(&Target::Player(player)).unwrap().unwrap(),
            )
            .unwrap();
            assert_eq!(image.slots[0].item_count, 64);
            assert_eq!(image.revision, 2);
            assert_eq!(adapter.read(&cell), Ok(Some(vec![0])));
            assert_eq!(adapter.source.writes, 1);
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(settled.len(), 1);
            let plan = super::DropPlan::decode(output, &settled[&output_key]).unwrap();
            let bytes =
                Nbt::from(plan.record.get_compound("Item").unwrap().clone()).write_canonical();
            let ground = crate::stacks::read_stack(moddedmc_api::abi::Str::new(&bytes)).unwrap();
            assert_eq!(ground.item_count, 4);
            assert!(ground.are_items_and_components_equal(&ItemStack::new(7, &Item::DIAMOND)));
        }
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn block_compare_recovers_player_and_cell_once() -> std::io::Result<()> {
        use moddedmc_api::abi::{PlayerSlotEdit, Str};

        let root = std::env::temp_dir().join(format!("mmc-block-compare-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player = Uuid::new_v4();
        let (_, mut nbt) = fixture_journal(player, "fixture:block_compare", b"");
        let mut before = Image::from_nbt(player, &nbt).unwrap();
        before.slots[0] = ItemStack::new(7, &Item::DIAMOND);
        before.slots[39] = ItemStack::new(1, &Item::DIAMOND_HELMET);
        before.revision = 1;
        before.write_nbt(&mut nbt).unwrap();
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        let old = Nbt::from(before.slots[0].to_nbt().unwrap()).write_canonical();
        let new = Nbt::from(ItemStack::new(2, &Item::DIAMOND).to_nbt().unwrap()).write_canonical();
        let helmet = Nbt::from(before.slots[39].to_nbt().unwrap()).write_canonical();
        let cell = Target::Cell {
            dimension: String::new(),
            pos: [1, 64, 2],
        };
        let transfer = crate::player_transactions::fixture_block_compare_transfer(
            before,
            &[
                PlayerSlotEdit {
                    slot: 0,
                    expected: Str::new(&old),
                    replacement: Str::new(&new),
                },
                PlayerSlotEdit {
                    slot: 39,
                    expected: Str::new(&helmet),
                    replacement: Str::new(&[]),
                },
            ],
            TransferEdit {
                target: cell.clone(),
                before: Some(vec![0, 0]),
                after: Some(vec![5, 1]),
            },
        )
        .unwrap();
        persist(&path, &HashMap::new())?;
        let mut adapter = CursorStorage {
            player: PlayerStorage(&storage),
            source: DiskImages {
                values: HashMap::from([(cell.clone(), vec![0, 0])]),
                fail_after: Some(0),
                ..DiskImages::default()
            },
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(
            adapter.read(&Target::Player(player)),
            Ok(transfer.edits[0].after.clone())
        );
        assert_eq!(adapter.read(&cell), Ok(Some(vec![0, 0])));
        let journal = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &journal[&super::transfer_key(transfer.id)]),
            Some(transfer.clone())
        );
        let source_disk = adapter.source.values;
        saves().remove(&path);
        drop(storage);
        let restarted = death_player_storage(&root);
        let mut adapter = CursorStorage {
            player: PlayerStorage(&restarted),
            source: DiskImages {
                values: source_disk,
                ..DiskImages::default()
            },
        };
        for _ in 0..2 {
            super::recover_transfers(&path, &mut adapter).unwrap();
            let image = Image::decode(
                player,
                &adapter.read(&Target::Player(player)).unwrap().unwrap(),
            )
            .unwrap();
            let block = adapter.read(&cell).unwrap().unwrap();
            assert_eq!(image.slots[0].item_count + block[0], 7);
            assert!(image.slots[39].is_empty());
            assert_eq!(block[1], 1);
            assert_eq!(image.revision, 2);
            assert_eq!(adapter.source.writes, 1);
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
        }
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        saves().remove(&path);
        drop(restarted);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::too_many_lines)]
    fn direct_player_multi_cell_crash_replays_once() -> std::io::Result<()> {
        use moddedmc_api::abi::{PlayerSlotEdit, Str};

        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-player-cells-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let player = Uuid::new_v4();
            let (_, mut nbt) = fixture_journal(player, "fixture:player_cells", b"");
            let mut image = Image::from_nbt(player, &nbt).unwrap();
            image.slots[0] = ItemStack::new(7, &Item::DIAMOND);
            image.revision = 1;
            image.write_nbt(&mut nbt).unwrap();
            let storage = death_player_storage(&root);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            let old = Nbt::from(image.slots[0].to_nbt().unwrap()).write_canonical();
            let new =
                Nbt::from(ItemStack::new(2, &Item::DIAMOND).to_nbt().unwrap()).write_canonical();
            let cells = [1, 2].map(|x| Target::Cell {
                dimension: String::new(),
                pos: [x, 64, 2],
            });
            let edits = vec![
                TransferEdit {
                    target: cells[0].clone(),
                    before: Some(vec![1]),
                    after: Some(vec![3]),
                },
                TransferEdit {
                    target: cells[1].clone(),
                    before: Some(vec![2]),
                    after: Some(vec![5]),
                },
                TransferEdit {
                    target: Target::Archive("fixture:player_cells".into()),
                    before: None,
                    after: Some(b"settled".to_vec()),
                },
            ];
            let transfer = crate::player_transactions::fixture_multi_cell_transfer(
                image,
                &[PlayerSlotEdit {
                    slot: 0,
                    expected: Str::new(&old),
                    replacement: Str::new(&new),
                }],
                edits,
            )
            .unwrap();
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::transfer_crash_child",
                    "--nocapture",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                values.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            let mut adapter = CursorStorage {
                player: PlayerStorage(&storage),
                source: DiskImages {
                    values: HashMap::from([
                        (cells[0].clone(), vec![1]),
                        (cells[1].clone(), vec![2]),
                    ]),
                    ..DiskImages::default()
                },
            };
            for _ in 0..2 {
                super::recover_transfers(&path, &mut adapter).unwrap();
                let actual = Image::decode(
                    player,
                    &adapter.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                let first = adapter.read(&cells[0]).unwrap().unwrap()[0];
                let second = adapter.read(&cells[1]).unwrap().unwrap()[0];
                assert_eq!(actual.slots[0].item_count + first + second, 10);
                assert_eq!(
                    (actual.slots[0].item_count, first, second),
                    if committed { (2, 3, 5) } else { (7, 1, 2) }
                );
                assert_eq!(actual.revision, if committed { 2 } else { 1 });
                assert_eq!(adapter.source.writes, if committed { 2 } else { 0 });
                let values = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    values.get("fixture:player_cells").map(Vec::as_slice),
                    committed.then_some(b"settled".as_slice())
                );
                assert!(!values.contains_key(&super::transfer_key(transfer.id)));
                saves().remove(&path);
            }
            drop(storage);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn cursor_swap_recovers_after_player_write_before_source_debit() -> std::io::Result<()> {
        use crate::menu_checkpoint::{Image, transfer::player::PlayerStorage};
        use pumpkin_core::data::player_server::ServerPlayerData;
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use std::time::Duration;
        use uuid::Uuid;

        let root = std::env::temp_dir().join(format!("mmc-cursor-swap-{}", Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let player_path = root.join("players").join("data");
        let player = Uuid::new_v4();
        let owner = "fixture:cursor_swap";
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        let old_cursor = ItemStack::new(3, &Item::GOLD_INGOT);
        image.cursor = old_cursor.clone();
        image.revision = 1;
        image.write_nbt(&mut nbt).unwrap();
        let transfer = crate::player_transactions::fixture_cursor_transfer(
            image,
            owner,
            ItemStack::new(4, &Item::DIAMOND),
        )
        .unwrap();
        let journal_key = super::transfer_key(transfer.id);
        let source = &transfer.edits[2];
        let player_edit = &transfer.edits[1];
        let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        persist(&path, &HashMap::new())?;
        let mut adapter = CursorStorage {
            player: PlayerStorage(&storage),
            source: DiskImages {
                values: HashMap::from([(source.target.clone(), source.before.clone().unwrap())]),
                fail_after: Some(0),
                ..DiskImages::default()
            },
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut adapter),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        assert_eq!(
            adapter.read(&player_edit.target),
            Ok(player_edit.after.clone())
        );
        assert_eq!(adapter.read(&source.target), Ok(source.before.clone()));
        let committed = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &committed[&journal_key]),
            Some(transfer.clone())
        );

        // Reopen the authoritative player file and journal with fresh storage.
        let source_disk = adapter.source.values;
        saves().remove(&path);
        drop(storage);
        let restarted = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
        let mut adapter = CursorStorage {
            player: PlayerStorage(&restarted),
            source: DiskImages {
                values: source_disk,
                ..DiskImages::default()
            },
        };
        for _ in 0..2 {
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.source.writes, 1);
            assert_eq!(
                adapter.read(&player_edit.target),
                Ok(player_edit.after.clone())
            );
            assert_eq!(adapter.read(&source.target), Ok(source.after.clone()));
            let saved = decode(&std::fs::read(&path)?).unwrap();
            assert!(!saved.contains_key(&journal_key));
            assert_eq!(crate::content::read_nbt(&saved[owner]), old_cursor.to_nbt());
            let recovered =
                Image::decode(player, &adapter.read(&player_edit.target).unwrap().unwrap())
                    .unwrap();
            assert!(
                recovered
                    .cursor
                    .are_equal(&ItemStack::new(4, &Item::DIAMOND))
            );
            assert_eq!(recovered.revision, 2);
            let source_bytes = adapter.read(&source.target).unwrap().unwrap();
            let source_nbt = crate::content::read_nbt(&source_bytes).unwrap();
            let remaining = ItemStack::new(3, &Item::DIAMOND);
            assert_eq!(
                source_nbt
                    .get_compound("record")
                    .unwrap()
                    .get_compound("Item"),
                remaining.to_nbt().as_ref()
            );
            assert_eq!(
                u32::from(recovered.cursor.item_count) + u32::from(remaining.item_count),
                7
            );
        }
        saves().remove(&path);
        drop(restarted);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[ignore = "subprocess for cursor journal crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn cursor_swap_crash_child() -> std::io::Result<()> {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture"))?).unwrap();
        let storage = death_player_storage(&root);
        let mut disk = HandEntityDisk {
            player: PlayerStorage(&storage),
            actor: ActorPayloadDisk {
                path: root.join("entity.nbt"),
                target: transfer.edits[2].target.clone(),
                writes: 0,
            },
        };
        let _ = super::commit_transfer(&root.join("data.nbt"), &transfer, &mut disk);
        Err(std::io::Error::other(
            "cursor crash injection did not terminate the process",
        ))
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn cursor_swap_crash_recovers_exact_components_before_any_apply() -> std::io::Result<()> {
        use pumpkin_data::data_component_impl::CustomDataImpl;

        let root = std::env::temp_dir().join(format!("mmc-cursor-crash-{}", Uuid::new_v4()));
        let path = root.join("data.nbt");
        let player = Uuid::new_v4();
        let owner = "fixture:cursor_crash";
        let (_, mut nbt) = fixture_journal(player, owner, b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        let mut old_cursor = ItemStack::new(3, &Item::GOLD_INGOT);
        let mut credit = ItemStack::new(4, &Item::DIAMOND);
        let mut old_component = NbtCompound::new();
        old_component.put_int("fixture:old_cursor", 17);
        old_cursor.set_data_component(CustomDataImpl::new(old_component));
        let mut new_component = NbtCompound::new();
        new_component.put_int("fixture:new_cursor", 29);
        credit.set_data_component(CustomDataImpl::new(new_component));
        image.cursor = old_cursor.clone();
        image.revision = 1;
        image.write_nbt(&mut nbt).unwrap();
        let transfer =
            crate::player_transactions::fixture_cursor_transfer(image, owner, credit.clone())
                .unwrap();
        let player_edit = &transfer.edits[1];
        let source = &transfer.edits[2];
        let journal_key = super::transfer_key(transfer.id);
        let storage = death_player_storage(&root);
        storage.save_menu_snapshot(&player, None, nbt).unwrap();
        drop(storage);
        persist(&path, &HashMap::new())?;
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        std::fs::write(root.join("entity.nbt"), source.before.as_ref().unwrap())?;

        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::tests::cursor_swap_crash_child",
            ])
            .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
            .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_transfer_commit")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        let committed = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &committed[&journal_key]),
            Some(transfer.clone())
        );
        let storage = death_player_storage(&root);
        let mut disk = HandEntityDisk {
            player: PlayerStorage(&storage),
            actor: ActorPayloadDisk {
                path: root.join("entity.nbt"),
                target: source.target.clone(),
                writes: 0,
            },
        };
        assert_eq!(
            disk.read(&player_edit.target),
            Ok(player_edit.before.clone())
        );
        assert_eq!(disk.read(&source.target), Ok(source.before.clone()));
        for _ in 0..2 {
            saves().remove(&path);
            super::recover_transfers(&path, &mut disk).unwrap();
            assert_eq!(
                disk.read(&player_edit.target),
                Ok(player_edit.after.clone())
            );
            assert_eq!(disk.read(&source.target), Ok(source.after.clone()));
            let recovered = storage.load_persisted_data(&player).unwrap().unwrap();
            let image = Image::from_nbt(player, &recovered).unwrap();
            assert_eq!(image.cursor.to_nbt(), credit.to_nbt());
            let remaining =
                crate::content::read_nbt(&std::fs::read(root.join("entity.nbt"))?).unwrap();
            assert_eq!(
                remaining
                    .get_compound("record")
                    .unwrap()
                    .get_compound("Item"),
                credit.copy_with_count(3).to_nbt().as_ref()
            );
            let saved = decode(&std::fs::read(&path)?).unwrap();
            assert!(!saved.contains_key(&journal_key));
            assert_eq!(crate::content::read_nbt(&saved[owner]), old_cursor.to_nbt());
            assert_eq!(disk.actor.writes, 1);
        }
        saves().remove(&path);
        drop(storage);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[ignore = "subprocess for ground spawn crash injection"]
    #[allow(clippy::unwrap_used, clippy::panic)]
    fn ground_spawn_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let _ = super::commit_persisted_archive_transfer(
            &root.join("data.nbt"),
            &transfer,
            &mut DiskImages::default(),
        );
        panic!("ground spawn crash injection did not terminate the process");
    }

    struct PickupDisk {
        id: Uuid,
        path: std::path::PathBuf,
    }

    impl Storage for PickupDisk {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if *target != Target::Entity(self.id) {
                return Err(ReplayError::Unavailable);
            }
            match std::fs::read(&self.path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(ReplayError::Unavailable),
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            if edit.after.is_some() || self.read(&edit.target)? != edit.before {
                return Err(ReplayError::Stale);
            }
            std::fs::remove_file(&self.path).map_err(|_| ReplayError::Unavailable)
        }
    }

    #[test]
    #[ignore = "subprocess for journal crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn journaled_pickup_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let entity = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_ENTITY_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let mut disk = PickupDisk {
            id: entity,
            path: root.join("entity"),
        };
        let _ =
            super::commit_persisted_archive_transfer(&root.join("data.nbt"), &transfer, &mut disk);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn journaled_pickup_conserves_items_across_restart() -> std::io::Result<()> {
        let owner = "fixture:journaled_pickup";
        let source = ItemStack::new(7, &Item::DIAMOND);
        let offered = Nbt::from(source.to_nbt().unwrap())
            .write_canonical()
            .to_vec();
        let before = Nbt::from(source.copy_with_count(3).to_nbt().unwrap())
            .write_canonical()
            .to_vec();
        let after = Nbt::from(source.copy_with_count(10).to_nbt().unwrap())
            .write_canonical()
            .to_vec();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-jpickup-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let id = Uuid::new_v4();
            let target = Target::Entity(id);
            let mut record = NbtCompound::new();
            record.put_uuid("UUID", id);
            record.put_string("id", "minecraft:item".into());
            record.put_short("PickupDelay", 0);
            record.put_compound("Item", source.to_nbt().unwrap());
            let image = crate::menu_checkpoint::transfer::entity::encode("", id, &record).unwrap();
            let (transfer, _) = crate::player_transactions::journaled_pickup_transfer(
                "",
                id,
                &record,
                owner.into(),
                &offered,
                &before,
            )
            .unwrap();
            persist(&path, &HashMap::from([(owner.into(), before.clone())]))?;
            std::fs::write(root.join("entity"), &image)?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::journaled_pickup_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_TEST_ENTITY_ID", id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            let mut disk = PickupDisk {
                id,
                path: root.join("entity"),
            };
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                let settled = decode(&std::fs::read(&path)?).unwrap();
                assert!(!settled.contains_key(&super::transfer_key(transfer.id)));
                assert_eq!(
                    settled.get(owner),
                    Some(if committed { &after } else { &before })
                );
                assert_eq!(
                    disk.read(&target).unwrap().as_ref(),
                    if committed { None } else { Some(&image) }
                );
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn ground_spawn_crash_after_journal_replays_once() -> std::io::Result<()> {
        use moddedmc_api::abi::Str;

        let owner = "fixture:ground_spawn";
        let stack = ItemStack::new(7, &Item::DIAMOND);
        let before = Nbt::from(stack.to_nbt().unwrap())
            .write_canonical()
            .to_vec();
        let after = Nbt::from(stack.copy_with_count(3).to_nbt().unwrap())
            .write_canonical()
            .to_vec();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-ground-spawn-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let (journal, _, id) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
            let plan = &journal.pending.drops[0];
            let transfer = crate::block_output::archive_drop_transfer(
                TransferEdit {
                    target: Target::Archive(owner.into()),
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                },
                plan,
            )
            .unwrap();
            let target = Target::Entity(id);
            let output_key = super::drop_key(id);
            let decision_key = super::transfer_key(transfer.id);
            persist(&path, &HashMap::from([(owner.into(), before.clone())]))?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::ground_spawn_crash_child",
                    "--nocapture",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{result:?}");
            assert_ne!(result.status.code(), Some(101), "{result:?}");
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(staged.contains_key(&decision_key), committed);
            assert!(!staged.contains_key(&output_key));
            assert_eq!(
                staged.get(owner),
                Some(if committed { &after } else { &before })
            );

            // The process died before the output was visible. Restart must
            // either keep the whole source or retire one pending publication.
            let mut disk = DiskImages::default();
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert!(!settled.contains_key(&decision_key));
            assert_eq!(settled.contains_key(&output_key), committed);
            assert_eq!(disk.writes, 0);
            let source = crate::stacks::read_stack(Str::new(&settled[owner])).unwrap();
            assert!(source.are_items_and_components_equal(&stack));
            if committed {
                let pending = &settled[&output_key];
                let plan = super::DropPlan::decode(id, pending).unwrap();
                let ground_bytes =
                    Nbt::from(plan.record.get_compound("Item").unwrap().clone()).write_canonical();
                let ground = crate::stacks::read_stack(Str::new(&ground_bytes)).unwrap();
                assert!(ground.are_items_and_components_equal(&stack));
                assert_eq!(ground.item_count, 4);
                assert_eq!(source.item_count + ground.item_count, 7);
                assert_eq!(
                    super::commit_persisted_archive_transfer(&path, &transfer, &mut disk),
                    TransferOutcome::Rejected(ReplayError::Stale)
                );
                // Model the publisher's durable UUID record before acknowledging
                // the queued drop. Retirement is idempotent across another restart.
                disk.values.insert(target.clone(), ground_bytes.to_vec());
                assert!(super::acknowledge_drop(&path, &output_key, pending));
                assert!(!super::acknowledge_drop(&path, &output_key, pending));
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                assert_eq!(disk.values.len(), 1);
                assert_eq!(disk.read(&target).unwrap(), Some(ground_bytes.to_vec()));
                assert_eq!(
                    decode(&std::fs::read(&path)?).unwrap(),
                    HashMap::from([(owner.into(), after.clone())])
                );
            } else {
                assert_eq!(source.item_count, 7);
                assert!(disk.values.is_empty());
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn archive_drop_batch_crash_conserves_exact_components_and_empty_claims() -> std::io::Result<()>
    {
        use pumpkin_data::data_component_impl::CustomDataImpl;

        let owner = "fixture:drop_batch";
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            for count in [0u8, 5] {
                let root = std::env::temp_dir().join(format!("mmc-drop-batch-{}", Uuid::new_v4()));
                let path = root.join("data.nbt");
                let (journal, _, _) = crate::menu_checkpoint::fixture_drop_journal(Uuid::new_v4());
                let plans = (1..=count)
                    .map(|count| {
                        let mut record = journal.pending.drops[0].record.clone();
                        record.put_uuid("UUID", Uuid::new_v4());
                        let mut item = ItemStack::new(count, &Item::DIAMOND);
                        let mut component = NbtCompound::new();
                        component.put_int("fixture:decoration", i32::from(count) * 11);
                        item.set_data_component(CustomDataImpl::new(component));
                        record.put_compound("Item", item.to_nbt().unwrap());
                        super::DropPlan {
                            dimension: "world".into(),
                            record,
                        }
                    })
                    .collect::<Vec<_>>();
                let claim = vec![71, count];
                let transfer = crate::block_output::archive_drop_batch_transfer(
                    TransferEdit {
                        target: Target::Archive(owner.into()),
                        before: None,
                        after: Some(claim.clone()),
                    },
                    &plans,
                )
                .unwrap();
                persist(&path, &HashMap::new())?;
                std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
                let child = std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "saved_data::tests::ground_spawn_crash_child",
                    ])
                    .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                    .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                    .env("MODDEDMC_CRASH_AT", boundary)
                    .current_dir(&root)
                    .output()?;
                assert!(!child.status.success(), "{boundary} {child:?}");
                assert_ne!(child.status.code(), Some(101), "{boundary} {child:?}");
                let staged = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    staged.contains_key(&super::transfer_key(transfer.id)),
                    committed
                );
                assert_eq!(staged.get(owner), committed.then_some(&claim));
                assert!(
                    plans
                        .iter()
                        .all(|plan| { !staged.contains_key(&super::drop_key(plan.id().unwrap())) })
                );
                let mut disk = DiskImages::default();
                for _ in 0..2 {
                    saves().remove(&path);
                    assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                    let settled = decode(&std::fs::read(&path)?).unwrap();
                    assert_eq!(settled.len(), if committed { plans.len() + 1 } else { 0 });
                    assert_eq!(settled.get(owner), committed.then_some(&claim));
                    if committed {
                        for plan in &plans {
                            let id = plan.id().unwrap();
                            let recovered =
                                super::DropPlan::decode(id, &settled[&super::drop_key(id)])
                                    .unwrap();
                            assert_eq!(recovered.record, plan.record);
                        }
                        assert_eq!(
                            super::commit_persisted_archive_transfer(&path, &transfer, &mut disk),
                            TransferOutcome::Rejected(ReplayError::Stale)
                        );
                    }
                    assert_eq!(disk.writes, 0);
                }
                saves().remove(&path);
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn native_stacked_insert_crash_after_journal_replays_once() -> std::io::Result<()> {
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};

        let root =
            std::env::temp_dir().join(format!("mmc-native-stacked-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:native_stacked";
        let target = Target::Block {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let image = |counts: &[u8]| {
            let mut tag = NbtCompound::new();
            tag.put_string("id", "minecraft:chest".into());
            tag.put_int("x", 1);
            tag.put_int("y", 64);
            tag.put_int("z", 2);
            let items = counts
                .iter()
                .enumerate()
                .filter_map(|(slot, count)| {
                    let mut stack = ItemStack::new(*count, &Item::DIAMOND).to_nbt()?;
                    stack.put_byte("Slot", slot as i8);
                    Some(NbtTag::Compound(stack))
                })
                .collect();
            tag.put("Items", NbtTag::List(items));
            tag
        };
        let before_tag = image(&[60, 62, 0]);
        let after_tag = image(&[64, 64, 4]);
        let before = Nbt::from(before_tag.clone()).write_canonical().to_vec();
        let after = Nbt::from(after_tag.clone()).write_canonical().to_vec();
        let transfer = crate::containers::native_insert_transfer(
            TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(vec![13]),
                after: Some(vec![3]),
            },
            target.clone(),
            before_tag,
            after_tag,
        );
        persist(&path, &HashMap::from([(owner.into(), vec![13])]))?;
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), before.clone())]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        let staged = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(staged.get(owner), Some(&vec![3]));
        assert_eq!(disk.read(&target).unwrap(), Some(before));
        assert!(staged.contains_key(&super::transfer_key(transfer.id)));
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.read(&target).unwrap(), Some(after));
        assert_eq!(disk.writes, 1);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        let settled = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(settled, HashMap::from([(owner.into(), vec![3])]));
        assert_eq!(13 + 60 + 62, 3 + 64 + 64 + 4);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn entity_discard_crash_after_journal_conserves_inventory() -> std::io::Result<()> {
        for kind in ["minecraft:item", "minecraft:chest_minecart"] {
            let root = std::env::temp_dir().join(format!("mmc-entity-discard-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let owner = "fixture:discard_inventory";
            let id = Uuid::new_v4();
            let target = Target::Entity(id);
            let stack = |count| ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
            let archive = |count| Nbt::from(stack(count)).write_canonical().to_vec();
            let mut record = NbtCompound::new();
            record.put_uuid("UUID", id);
            record.put_string("id", kind.into());
            if kind == "minecraft:item" {
                record.put_compound("Item", stack(5));
            } else {
                let mut slot = stack(5);
                slot.put_byte("Slot", 0);
                record.put("Items", NbtTag::List(vec![NbtTag::Compound(slot)]));
            }
            let before =
                crate::menu_checkpoint::transfer::entity::encode("world", id, &record).unwrap();
            let edit = TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(archive(2)),
                after: Some(archive(7)),
            };
            persist(&path, &HashMap::from([(owner.into(), archive(2))]))?;
            let mut disk = DiskImages {
                values: HashMap::from([(target.clone(), before.clone())]),
                fail_after: Some(0),
                ..DiskImages::default()
            };
            assert_eq!(
                crate::entities::commit_journal_discard(
                    &path,
                    edit.clone(),
                    id,
                    before.clone(),
                    &mut disk
                ),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            assert_eq!(disk.writes, 0);
            assert_eq!(disk.read(&target), Ok(Some(before.clone())));
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(staged.get(owner), Some(&archive(7)));
            assert_eq!(staged.len(), 2);
            saves().remove(&path);
            disk.fail_after = None;
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.read(&target), Ok(None));
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(owner.into(), archive(7))])
            );
            assert_eq!(disk.writes, 1);
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, 1);
            assert_eq!(
                crate::entities::commit_journal_discard(&path, edit, id, before, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn ground_container_debit_survives_restart() -> std::io::Result<()> {
        for custom in [false, true] {
            for amount in [3, 7] {
                for boundary in [0, 1] {
                    let root = std::env::temp_dir()
                        .join(format!("mmc-ground-container-{}", Uuid::new_v4()));
                    let path = root.join("data.nbt");
                    let id = Uuid::new_v4();
                    let stack = ItemStack::new(7, &Item::DIAMOND);
                    let mut record = NbtCompound::new();
                    record.put_uuid("UUID", id);
                    record.put_string("id", "minecraft:item".into());
                    record.put_short("PickupDelay", 0);
                    record.put_compound("Item", stack.to_nbt().unwrap());
                    let expected = Nbt::from(stack.to_nbt().unwrap()).write_canonical();
                    let (source, offered, remaining) =
                        crate::containers::debit("world", id, &record, &expected, amount).unwrap();
                    assert!(crate::containers::debit("world", id, &record, &expected, 8).is_none());
                    assert!(crate::containers::debit("world", id, &record, &[], amount).is_none());
                    assert!(offered.are_items_and_components_equal(&stack));
                    assert_eq!(u32::from(offered.item_count), amount);
                    assert_eq!(u32::from(remaining.item_count) + amount, 7);
                    assert_eq!(source.after.is_none(), amount == 7);
                    let target = if custom {
                        Target::Cell {
                            dimension: "world".into(),
                            pos: [1, 64, 2],
                        }
                    } else {
                        Target::Block {
                            dimension: "world".into(),
                            pos: [1, 64, 2],
                        }
                    };
                    let receiver = |count| {
                        let mut tag = NbtCompound::new();
                        tag.put_string("id", "minecraft:chest".into());
                        tag.put_int("x", 1);
                        tag.put_int("y", 64);
                        tag.put_int("z", 2);
                        let mut item = stack.copy_with_count(count).to_nbt().unwrap();
                        item.put_byte("Slot", 0);
                        tag.put("Items", NbtTag::List(vec![NbtTag::Compound(item)]));
                        tag
                    };
                    let before = receiver(2);
                    let after = receiver(2 + offered.item_count);
                    let transfer = crate::containers::native_insert_transfer(
                        source.clone(),
                        target.clone(),
                        before,
                        after,
                    );
                    let mut disk = DiskImages {
                        values: transfer
                            .edits
                            .iter()
                            .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                            .collect(),
                        fail_after: Some(boundary),
                        ..DiskImages::default()
                    };
                    persist(&path, &HashMap::new())?;
                    assert_eq!(
                        super::commit_transfer(&path, &transfer, &mut disk),
                        TransferOutcome::CommittedPending(ReplayError::Unavailable)
                    );
                    assert!(
                        decode(&std::fs::read(&path)?)
                            .unwrap()
                            .contains_key(&super::transfer_key(transfer.id))
                    );
                    saves().remove(&path);
                    disk.fail_after = None;
                    assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                    assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                    assert_eq!(disk.writes, 2);
                    assert_eq!(disk.read(&source.target), Ok(source.after));
                    let ground = disk.values.get(&Target::Entity(id)).map(|bytes| {
                        let wrapper = crate::content::read_nbt(bytes).unwrap();
                        let record = wrapper.get_compound("record").unwrap();
                        ItemStack::read_item_stack(record.get_compound("Item").unwrap()).unwrap()
                    });
                    let received = crate::content::read_nbt(&disk.values[&target]).unwrap();
                    let item = match &received.get_list("Items").unwrap()[0] {
                        NbtTag::Compound(item) => Some(item),
                        _ => None,
                    }
                    .unwrap();
                    let received = ItemStack::read_item_stack(item).unwrap();
                    assert!(received.are_items_and_components_equal(&stack));
                    assert!(
                        ground
                            .as_ref()
                            .is_none_or(|ground| ground.are_items_and_components_equal(&stack))
                    );
                    assert_eq!(
                        ground.map_or(0, |ground| ground.item_count) + received.item_count,
                        9
                    );
                    assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
                    assert_eq!(
                        super::commit_transfer(&path, &transfer, &mut disk),
                        TransferOutcome::Rejected(ReplayError::Stale)
                    );
                    saves().remove(&path);
                    std::fs::remove_dir_all(root)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn native_to_native_transfer_replays_each_partial_write() -> std::io::Result<()> {
        let source = Target::Block {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let destination = Target::Block {
            dimension: "world".into(),
            pos: [33, 64, 2],
        };
        let image = |x, count| {
            let mut tag = NbtCompound::new();
            tag.put_string("id", "minecraft:chest".into());
            tag.put_int("x", x);
            tag.put_int("y", 64);
            tag.put_int("z", 2);
            let mut stack = ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
            stack.put_byte("Slot", 0);
            tag.put("Items", NbtTag::List(vec![NbtTag::Compound(stack)]));
            tag
        };
        for boundary in 0..2 {
            let root = std::env::temp_dir().join(format!("mmc-native-move-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let transfer = crate::containers::native_move_decision([
                (source.clone(), image(1, 9), image(1, 5)),
                (destination.clone(), image(33, 60), image(33, 64)),
            ]);
            let mut disk = DiskImages {
                values: transfer
                    .edits
                    .iter()
                    .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                    .collect(),
                fail_after: Some(boundary),
                ..DiskImages::default()
            };
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut disk),
                TransferOutcome::CommittedPending(ReplayError::Unavailable)
            );
            saves().remove(&path);
            disk.fail_after = None;
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, 2);
            for edit in &transfer.edits {
                assert_eq!(disk.read(&edit.target).unwrap(), edit.after);
            }
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut disk),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(9 + 60, 5 + 64);
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    fn native_container_insert_crash_after_journal_replays_once() -> std::io::Result<()> {
        check_native_container_insert_recovery("minecraft:chest")?;
        check_native_container_insert_recovery("minecraft:furnace")
    }

    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn check_native_container_insert_recovery(kind: &str) -> std::io::Result<()> {
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};

        let root = std::env::temp_dir().join(format!("mmc-native-insert-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let owner = "fixture:native_insert";
        let target = Target::Block {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let image = |count| {
            let mut tag = NbtCompound::new();
            tag.put_string("id", kind.into());
            if kind == "minecraft:furnace" {
                tag.put_short("lit_time_remaining", 55);
                tag.put_short("cooking_time_spent", 124);
                tag.put_short("cooking_total_time", 200);
                let mut recipes = NbtCompound::new();
                recipes.put_int("minecraft:iron_ingot", 3);
                tag.put("RecipesUsed", NbtTag::Compound(recipes));
            }
            tag.put_int("x", 1);
            tag.put_int("y", 64);
            tag.put_int("z", 2);
            let mut stack = ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap();
            stack.put_byte("Slot", 0);
            tag.put("Items", NbtTag::List(vec![NbtTag::Compound(stack)]));
            tag
        };
        let before_tag = image(60);
        let after_tag = image(64);
        let before = Nbt::from(before_tag.clone()).write_canonical().to_vec();
        let after = Nbt::from(after_tag.clone()).write_canonical().to_vec();
        let transfer = crate::containers::native_insert_transfer(
            TransferEdit {
                target: Target::Archive(owner.into()),
                before: Some(vec![7]),
                after: Some(vec![3]),
            },
            target.clone(),
            before_tag,
            after_tag,
        );
        persist(&path, &HashMap::from([(owner.into(), vec![7])]))?;
        let mut disk = DiskImages {
            values: HashMap::from([(target.clone(), before.clone())]),
            fail_after: Some(0),
            ..DiskImages::default()
        };
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        let staged = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(staged.get(owner), Some(&vec![3]));
        assert_eq!(disk.read(&target).unwrap(), Some(before));
        assert!(staged.contains_key(&super::transfer_key(transfer.id)));
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.read(&target).unwrap(), Some(after));
        assert_eq!(disk.writes, 1);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        let settled = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(settled, HashMap::from([(owner.into(), vec![3])]));
        let received = crate::content::read_nbt(&disk.values[&target]).unwrap();
        let [NbtTag::Compound(item)] = received.get_list("Items").unwrap() else {
            return Err(std::io::Error::other("expected one recovered native stack"));
        };
        let stack = ItemStack::read_item_stack(item).unwrap();
        assert_eq!(stack.item_count + settled[owner][0], 67);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn item_routes_recover_at_each_external_publication_boundary() -> std::io::Result<()> {
        // Each image starts with a resource count; a second player byte
        // represents a checkpoint revision even for pickup-only transfers.
        // Exercise the actual journal with the participant shapes used by
        // refill, pickup (partial/full), and native actor inventory moves.
        let player = Target::Player(uuid::Uuid::new_v4());
        let actor = Target::Entity(uuid::Uuid::new_v4());
        let archive = Target::Archive("fixture:backpack".into());
        let edit = |target: &Target, before: &[u8], after: Option<&[u8]>| TransferEdit {
            target: target.clone(),
            before: Some(before.to_vec()),
            after: after.map(<[u8]>::to_vec),
        };
        let routes = [
            vec![
                edit(&archive, &[10], Some(&[6])),
                edit(&player, &[60, 0], Some(&[64, 1])),
            ],
            vec![
                edit(&archive, &[60], Some(&[64])),
                edit(&player, &[0, 0], Some(&[0, 1])),
                edit(&actor, &[7], Some(&[3])),
            ],
            vec![
                edit(&archive, &[0], Some(&[7])),
                edit(&player, &[0, 0], Some(&[0, 1])),
                edit(&actor, &[7], None),
            ],
            vec![
                edit(&player, &[12, 0], Some(&[5, 1])),
                edit(&actor, &[2], Some(&[9])),
            ],
            vec![
                edit(&player, &[5, 0], Some(&[12, 1])),
                edit(&actor, &[9], Some(&[2])),
            ],
        ];
        for edits in routes {
            let external_count = edits
                .iter()
                .filter(|edit| !matches!(edit.target, Target::Archive(_)))
                .count();
            let total: u32 = edits
                .iter()
                .map(|edit| u32::from(edit.before.as_ref().unwrap()[0]))
                .sum();
            for boundary in 0..external_count {
                let root =
                    std::env::temp_dir().join(format!("mmc-item-route-{}", uuid::Uuid::new_v4()));
                let path = root.join("data.nbt");
                let transfer = Transfer {
                    id: uuid::Uuid::new_v4(),
                    edits: edits.clone(),
                };
                let mut disk = DiskImages {
                    fail_after: Some(boundary),
                    ..DiskImages::default()
                };
                let mut initial = HashMap::new();
                for edit in &edits {
                    let before = edit.before.clone().unwrap();
                    match &edit.target {
                        Target::Archive(key) => {
                            initial.insert(key.clone(), before);
                        }
                        target => {
                            disk.values.insert(target.clone(), before);
                        }
                    }
                }
                persist(&path, &initial)?;
                assert_eq!(
                    super::commit_transfer(&path, &transfer, &mut disk),
                    TransferOutcome::CommittedPending(ReplayError::Unavailable)
                );
                assert_eq!(disk.writes, boundary);
                saves().remove(&path);
                disk.fail_after = None;
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                let retired = decode(&std::fs::read(&path)?).unwrap();
                assert!(!retired.contains_key(&super::transfer_key(transfer.id)));
                let mut recovered_total = 0;
                for edit in &edits {
                    let actual = match &edit.target {
                        Target::Archive(key) => retired.get(key).cloned(),
                        target => disk.read(target).unwrap(),
                    };
                    assert_eq!(actual, edit.after);
                    recovered_total += actual.as_ref().map_or(0, |image| u32::from(image[0]));
                }
                assert_eq!(recovered_total, total);
                assert_eq!(disk.writes, external_count);
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                assert_eq!(disk.writes, external_count);
                saves().remove(&path);
                std::fs::remove_dir_all(root)?;
            }
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn output_is_queued_only_after_all_source_images_are_durable() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("mmc-transfer-output-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (mut transfer, mut disk) = transfer_fixture();
        let (journal, _, output) =
            crate::menu_checkpoint::fixture_drop_journal(uuid::Uuid::new_v4());
        let bytes = journal.pending.drops[0].encode().unwrap();
        transfer.edits.push(TransferEdit {
            target: Target::Publication(output),
            before: None,
            after: Some(bytes.clone()),
        });
        assert!(Target::Entity(output).overlaps(&Target::Publication(output)));
        let decision_key = super::transfer_key(transfer.id);
        let output_key = super::drop_key(output);
        disk.fail_after = Some(1);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::CommittedPending(ReplayError::Unavailable)
        );
        let values = decode(&std::fs::read(&path)?).unwrap();
        assert!(values.contains_key(&decision_key));
        assert!(!values.contains_key(&output_key));
        assert!(!super::target_available(&values, &Target::Entity(output)));
        saves().remove(&path);
        disk.fail_after = None;
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        let retired = decode(&std::fs::read(&path)?).unwrap();
        assert!(!retired.contains_key(&decision_key));
        assert_eq!(retired.get(&output_key), Some(&bytes));
        assert_eq!(disk.writes, 3);
        assert!(!disk.values.contains_key(&Target::Entity(output)));
        saves().remove(&path);
        assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
        assert_eq!(disk.writes, 3);
        assert_eq!(decode(&std::fs::read(&path)?).unwrap(), retired);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn output_uuid_conflict_rejects_before_source_debit() {
        let root = std::env::temp_dir().join(format!(
            "mmc-transfer-output-conflict-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join("data.nbt");
        let (mut transfer, mut disk) = transfer_fixture();
        let (journal, _, output) =
            crate::menu_checkpoint::fixture_drop_journal(uuid::Uuid::new_v4());
        transfer.edits.push(TransferEdit {
            target: Target::Publication(output),
            before: None,
            after: Some(journal.pending.drops[0].encode().unwrap()),
        });
        disk.values.insert(Target::Entity(output), vec![99]);
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::Rejected(ReplayError::Stale)
        );
        assert_eq!(disk.writes, 0);
        saves().remove(&path);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn multi_cell_decision_survives_process_abort() -> std::io::Result<()> {
        use pumpkin_nbt::{Nbt, compound::NbtCompound};

        let root =
            std::env::temp_dir().join(format!("mmc-cell-settlement-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let path = root.join("data.nbt");
        let image = |x, count| {
            let mut tag = NbtCompound::new();
            tag.put_string("id", "fixture:storage".into());
            tag.put_int("x", x);
            tag.put_int("y", 64);
            tag.put_int("z", 2);
            tag.put_int("count", count);
            tag.put_string("component", "keep".into());
            Nbt::from(tag).write_canonical().to_vec()
        };
        let transfer = Transfer {
            id: uuid::Uuid::new_v4(),
            edits: [(1, 9, 3), (2, 2, 4), (17, 1, 5)]
                .into_iter()
                .map(|(x, before, after)| TransferEdit {
                    target: Target::Cell {
                        dimension: "world".into(),
                        pos: [x, 64, 2],
                    },
                    before: Some(image(x, before)),
                    after: Some(image(x, after)),
                })
                .collect(),
        };
        let initial = transfer
            .edits
            .iter()
            .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
            .collect::<HashMap<_, _>>();
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::tests::multi_cell_decision_abort_child",
                "--nocapture",
            ])
            .env("MODDEDMC_TEST_CELL_ROOT", &root)
            .env("MODDEDMC_TEST_CELL_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_transfer_commit")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        let staged = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            Transfer::decode(transfer.id, &staged[&super::transfer_key(transfer.id)]),
            Some(transfer.clone())
        );
        // Replay from each possible durable publication boundary, including
        // a second restart after retirement. Already applied cells are skipped.
        for boundary in 0..=transfer.edits.len() {
            persist(&path, &staged)?;
            saves().remove(&path);
            let mut disk = DiskImages {
                values: initial.clone(),
                ..DiskImages::default()
            };
            for edit in &transfer.edits[..boundary] {
                disk.apply(edit).unwrap();
            }
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
            assert_eq!(disk.writes, 3);
            for edit in &transfer.edits {
                assert_eq!(disk.read(&edit.target).unwrap(), edit.after);
            }
            let total: i32 = disk
                .values
                .values()
                .map(|bytes| {
                    let tag = crate::content::read_nbt(bytes).unwrap();
                    assert_eq!(tag.get_string("component"), Some("keep"));
                    tag.get_int("count").unwrap()
                })
                .sum();
            assert_eq!(total, 12);
            assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
        }
        saves().remove(&path);
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn ticking_furnace_transfer_recovers_exact_items_and_saved_cooking_fields()
    -> std::io::Result<()> {
        use pumpkin_core::block::entities::{
            BlockEntity, furnace::FurnaceBlockEntity,
            furnace_like_block_entity::CookingBlockEntityBase,
        };
        use pumpkin_inventory::Inventory;
        use pumpkin_util::math::position::BlockPos;

        let furnace = FurnaceBlockEntity::new(BlockPos::new(1, 64, 2));
        furnace.set_cooking_time_spent(37);
        furnace.set_lit_time_remaining(152);
        let mut original = ItemStack::new(7, &Item::IRON_INGOT);
        original.set_data_component(pumpkin_data::data_component_impl::CustomNameImpl {
            name: pumpkin_util::text::TextComponent::text("journal fixture"),
        });
        furnace.set_stack(2, original.clone());
        let mut native = None;
        assert!(furnace.try_inventory_checkpoint(
            &mut |_, trial| {
                trial[2].decrement(4);
                true
            },
            &mut |before, after| {
                native = Some(TransferEdit {
                    target: Target::Block {
                        dimension: "world".into(),
                        pos: [1, 64, 2],
                    },
                    before: Some(Nbt::from(before.clone()).write_canonical().to_vec()),
                    after: Some(Nbt::from(after.clone()).write_canonical().to_vec()),
                });
                true
            },
        ));
        let digital_stack = |count| {
            let mut tag = NbtCompound::new();
            tag.put_compound("stack", original.copy_with_count(count).to_nbt().unwrap());
            Nbt::from(tag).write_canonical().to_vec()
        };
        let digital = TransferEdit {
            target: Target::Cell {
                dimension: "world".into(),
                pos: [2, 64, 2],
            },
            before: Some(digital_stack(2)),
            after: Some(digital_stack(6)),
        };
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits: vec![digital.clone(), native.unwrap()],
        };
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root =
                std::env::temp_dir().join(format!("mmc-ticking-inventory-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            persist(&path, &HashMap::new())?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::multi_cell_decision_abort_child",
                ])
                .env("MODDEDMC_TEST_CELL_ROOT", &root)
                .env("MODDEDMC_TEST_CELL_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!child.status.success(), "{boundary}: {child:?}");
            assert_ne!(child.status.code(), Some(101), "{boundary}: {child:?}");
            for applied in 0..=if committed { transfer.edits.len() } else { 0 } {
                let staged = std::fs::read(&path)?;
                let mut disk = DiskImages {
                    values: transfer
                        .edits
                        .iter()
                        .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                        .collect(),
                    ..DiskImages::default()
                };
                for edit in &transfer.edits[..applied] {
                    disk.apply(edit).unwrap();
                }
                for _ in 0..2 {
                    saves().remove(&path);
                    super::recover_transfers(&path, &mut disk).unwrap();
                }
                assert_eq!(disk.writes, if committed { 2 } else { 0 });
                assert!(decode(&std::fs::read(&path)?).unwrap().is_empty());
                let block =
                    crate::content::read_nbt(&disk.values[&transfer.edits[1].target]).unwrap();
                assert_eq!(block.get_short("cooking_time_spent"), Some(37));
                assert_eq!(block.get_short("lit_time_remaining"), Some(152));
                let loaded = FurnaceBlockEntity::from_nbt(&block, BlockPos::new(1, 64, 2));
                let output = loaded.get_stack(2);
                let cell = crate::content::read_nbt(&disk.values[&digital.target]).unwrap();
                let stored =
                    ItemStack::read_item_stack(cell.get_compound("stack").unwrap()).unwrap();
                assert!(output.are_items_and_components_equal(&original));
                assert!(stored.are_items_and_components_equal(&original));
                assert_eq!(output.item_count + stored.item_count, 9);
                assert_eq!(stored.item_count, if committed { 6 } else { 2 });
                std::fs::write(&path, staged)?;
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "subprocess for multi-cell crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn multi_cell_decision_abort_child() {
        let root = std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_CELL_ROOT").unwrap());
        let id = uuid::Uuid::parse_str(&std::env::var("MODDEDMC_TEST_CELL_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let mut disk = DiskImages {
            values: transfer
                .edits
                .iter()
                .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                .collect(),
            ..DiskImages::default()
        };
        let path = root.join("data.nbt");
        let _ = if transfer
            .edits
            .iter()
            .any(|edit| matches!(edit.target, Target::Archive(_)))
        {
            super::commit_persisted_archive_transfer(&path, &transfer, &mut disk)
        } else {
            super::commit_transfer(&path, &transfer, &mut disk)
        };
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn multi_cell_archive_decision_survives_process_abort() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-cell-archive-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let path = root.join("data.nbt");
        let key = "fixture:craft_job";
        let player = uuid::Uuid::new_v4();
        let (journal, _) = crate::menu_checkpoint::fixture_journal(player, key, b"1");
        let transfer = Transfer {
            id: uuid::Uuid::new_v4(),
            edits: vec![
                TransferEdit {
                    target: Target::Cell {
                        dimension: "world".into(),
                        pos: [1, 64, 2],
                    },
                    before: Some(vec![9]),
                    after: Some(vec![3]),
                },
                TransferEdit {
                    target: Target::Cell {
                        dimension: "world".into(),
                        pos: [17, 64, 2],
                    },
                    before: Some(vec![2]),
                    after: Some(vec![3]),
                },
                TransferEdit {
                    target: Target::Player(player),
                    before: Some(journal.pending.before),
                    after: Some(journal.pending.after),
                },
                TransferEdit {
                    target: Target::Archive(key.into()),
                    before: Some(vec![0]),
                    after: Some(vec![1]),
                },
            ],
        };
        persist(&path, &HashMap::from([(key.into(), vec![0])]))?;
        std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "saved_data::tests::multi_cell_decision_abort_child",
                "--nocapture",
            ])
            .env("MODDEDMC_TEST_CELL_ROOT", &root)
            .env("MODDEDMC_TEST_CELL_ID", transfer.id.to_string())
            .env("MODDEDMC_CRASH_AT", "host_after_transfer_commit")
            .current_dir(&root)
            .output()?;
        assert!(!result.status.success(), "{result:?}");
        assert_ne!(result.status.code(), Some(101), "{result:?}");
        let staged = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(staged[key], vec![1]);
        assert_eq!(
            Transfer::decode(transfer.id, &staged[&super::transfer_key(transfer.id)]),
            Some(transfer.clone())
        );
        let external = &transfer.edits[..3];
        for boundary in 0..=external.len() {
            persist(&path, &staged)?;
            saves().remove(&path);
            let mut disk = DiskImages {
                values: external
                    .iter()
                    .map(|edit| (edit.target.clone(), edit.before.clone().unwrap()))
                    .collect(),
                ..DiskImages::default()
            };
            for edit in &external[..boundary] {
                disk.apply(edit).unwrap();
            }
            for _ in 0..2 {
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                saves().remove(&path);
            }
            assert_eq!(disk.writes, 3);
            for edit in external {
                assert_eq!(disk.read(&edit.target).unwrap(), edit.after);
            }
            assert_eq!(
                decode(&std::fs::read(&path)?).unwrap(),
                HashMap::from([(key.into(), vec![1])])
            );
        }
        std::fs::remove_dir_all(root)
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn startup_rejects_overlapping_cell_decisions_before_any_write() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("mmc-transfer-overlap-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let block = Target::Block {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let cell = Target::Cell {
            dimension: "world".into(),
            pos: [1, 64, 2],
        };
        let mut decisions = HashMap::new();
        for target in [block.clone(), cell.clone()] {
            let transfer = Transfer {
                id: uuid::Uuid::new_v4(),
                edits: vec![TransferEdit {
                    target,
                    before: Some(vec![1]),
                    after: Some(vec![2]),
                }],
            };
            decisions.insert(super::transfer_key(transfer.id), transfer.encode().unwrap());
        }
        persist(&path, &decisions)?;
        let mut disk = DiskImages {
            values: HashMap::from([(block, vec![1]), (cell, vec![1])]),
            ..DiskImages::default()
        };
        assert_eq!(
            super::recover_transfers(&path, &mut disk),
            Err(ReplayError::Stale)
        );
        assert_eq!(disk.writes, 0);
        assert_eq!(decode(&std::fs::read(&path)?).unwrap(), decisions);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn transfer_commit_retires_only_after_all_images_acknowledge() -> std::io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("mmc-transfer-complete-{}", uuid::Uuid::new_v4()));
        let path = root.join("data.nbt");
        let (transfer, mut disk) = transfer_fixture();
        assert_eq!(
            super::commit_transfer(&path, &transfer, &mut disk),
            TransferOutcome::Applied
        );
        assert_eq!(disk.writes, 3);
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([("fixture:backpack".into(), vec![2])])
        );
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn menu_preimage_preserves_empty_positions_and_rejects_wrong_count() {
        use super::{Str, Transaction};
        let mut tx = Transaction::new(std::ptr::null(), "fixture")
            .with_before_slots(vec![Some(bytes::Bytes::from_static(b"exact")), None]);
        let ptr = (&raw mut tx).cast();
        let mut output = [Str::EMPTY; 2];
        // SAFETY: the test borrows the transaction and output for the call.
        unsafe {
            assert!(!Transaction::before_slots(ptr, output.as_mut_ptr(), 1));
            assert!(Transaction::before_slots(ptr, output.as_mut_ptr(), 2));
            assert_eq!(output[0].bytes(), b"exact");
            assert!(output[1].bytes().is_empty());
            assert!(!Transaction::before_slots(ptr, std::ptr::null_mut(), 2));
        }
    }

    #[test]
    fn a_required_checkpoint_cannot_fall_back_to_archive_only_commit() {
        use super::{Str, Transaction};
        let mut tx = Transaction::new(std::ptr::null(), "fixture").with_checkpoint(None, true);
        // SAFETY: transaction is live, and a missing required checkpoint must
        // be rejected before either the key or world pointer is inspected.
        assert!(!unsafe { Transaction::commit((&raw mut tx).cast(), 0, Str::EMPTY) });
        assert!(!tx.committed);
    }

    #[test]
    fn keys_are_bounded_and_safe() {
        assert!(valid_name("create_tracks"));
        assert!(valid_name("railway/nether.graph-1"));
        for bad in [
            "",
            "../escape",
            "abc//def",
            "abc/./def",
            "OtherMod",
            "bad:key",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(!valid_name(&"x".repeat(129)));
    }

    #[test]
    fn nbt_round_trip_preserves_binary_and_namespace() {
        let values = HashMap::from([
            ("a:graph".to_owned(), vec![0, 128, 255, 42]),
            ("b:graph".to_owned(), Vec::new()),
        ]);
        let encoded = encode(&values);
        assert_eq!(encoded_size(&values), encoded.len());
        assert_eq!(decode(&encoded).ok(), Some(values));
        let mut trailing = encoded;
        trailing.push(1);
        assert!(decode(&trailing).is_err());
    }

    #[test]
    fn failed_disk_commit_restores_the_previous_value() -> std::io::Result<()> {
        let blocker =
            std::env::temp_dir().join(format!("moddedmc-save-blocker-{}", uuid::Uuid::new_v4()));
        std::fs::File::create_new(&blocker)?;
        let original = HashMap::from([("fixture:claim".to_owned(), vec![1, 2])]);
        let mut values = original.clone();
        let result = replace_committed(
            &mut values,
            &blocker.join("data.nbt"),
            "fixture:claim".to_owned(),
            vec![3],
        );
        std::fs::remove_file(blocker)?;
        assert!(result.is_err());
        assert_eq!(values, original);
        Ok(())
    }

    #[test]
    fn successful_disk_commit_is_visible_to_a_fresh_reader() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("moddedmc-save-{}.nbt", uuid::Uuid::new_v4()));
        let mut values = HashMap::from([("fixture:claim".to_owned(), vec![1, 2])]);
        persist(&path, &values)?;
        replace_committed(&mut values, &path, "fixture:claim".to_owned(), vec![3])?;
        let persisted = std::fs::read(&path)?;
        std::fs::remove_file(path)?;
        assert_eq!(decode(&persisted).ok(), Some(values));
        Ok(())
    }

    #[test]
    #[expect(
        clippy::unwrap_used,
        reason = "unexpected recovery or fixture failure must fail the test"
    )]
    fn shared_archive_is_fenced_until_exact_player_recovery_and_retirement() -> std::io::Result<()>
    {
        let root = std::env::temp_dir().join(format!("mmc-menu-recovery-{}", uuid::Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let storage = pumpkin_core::data::player_server::ServerPlayerData::new(
            root.join("players").join("data"),
            std::time::Duration::from_secs(60),
            true,
        );
        let player = uuid::Uuid::new_v4();
        let witness = uuid::Uuid::new_v4();
        let key = "fixture:shared";
        let (journal, before) = fixture_journal(player, key, b"remaining");
        let values = HashMap::from([
            (key.to_owned(), b"remaining".to_vec()),
            (checkpoint_key(player), journal.encode().unwrap()),
        ]);
        persist(&path, &values)?;
        assert!(!participant_available(&values, key));
        assert!(participant_available(&values, "corpse:records"));
        assert!(
            recover_menu(&storage, &root, &witness, None)
                .unwrap()
                .is_none()
        );
        let mut stale = before.clone();
        stale.put_int("SelectedItemSlot", 1);
        assert!(recover_menu(&storage, &root, &player, Some(stale)).is_err());
        assert_eq!(decode(&std::fs::read(&path)?).unwrap(), values);
        let recovered = recover_menu(&storage, &root, &player, Some(before))
            .unwrap()
            .unwrap();
        assert!(journal.acknowledges(&recovered));
        let final_values = decode(&std::fs::read(&path)?).unwrap();
        assert_eq!(
            final_values,
            HashMap::from([(key.to_owned(), b"remaining".to_vec())])
        );
        assert!(participant_available(&final_values, key));
        let repeated = recover_menu(&storage, &root, &player, Some(recovered.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(recovered, repeated);
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    #[expect(
        clippy::unwrap_used,
        reason = "invalid recovery fixture must fail the test"
    )]
    fn recovering_a_drop_moves_ownership_to_one_durable_publication() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mmc-drop-recovery-{}", uuid::Uuid::new_v4()));
        let path = root.join("moddedmc").join("saved_data.nbt");
        let storage = pumpkin_core::data::player_server::ServerPlayerData::new(
            root.join("players").join("data"),
            std::time::Duration::from_secs(60),
            true,
        );
        let player = uuid::Uuid::new_v4();
        let (journal, before, id) = crate::menu_checkpoint::fixture_drop_journal(player);
        let key = "fixture:shared";
        let values = HashMap::from([
            (key.to_owned(), b"remaining".to_vec()),
            (checkpoint_key(player), journal.encode().unwrap()),
        ]);
        persist(&path, &values)?;
        let recovered = recover_menu(&storage, &root, &player, Some(before))
            .unwrap()
            .unwrap();
        assert!(journal.acknowledges(&recovered));
        let final_values = decode(&std::fs::read(&path)?).unwrap();
        let drop_key = super::drop_key(id);
        let pending = final_values.get(&drop_key).unwrap();
        assert_eq!(final_values.len(), 2);
        assert!(super::DropPlan::decode(id, pending).is_some());
        assert!(participant_available(&final_values, key));
        recover_menu(&storage, &root, &player, Some(recovered)).unwrap();
        assert_eq!(decode(&std::fs::read(&path)?).unwrap(), final_values);
        assert!(!super::acknowledge_drop(&path, &drop_key, b"wrong record"));
        assert!(super::acknowledge_drop(&path, &drop_key, pending));
        assert!(!super::acknowledge_drop(&path, &drop_key, pending));
        assert_eq!(
            decode(&std::fs::read(&path)?).unwrap(),
            HashMap::from([(key.to_owned(), b"remaining".to_vec())])
        );
        saves().remove(&path);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    struct StagedSpawnDisk<'a> {
        player: PlayerStorage<'a>,
        actors: Vec<PickupDisk>,
    }

    fn staged_spawn_disks(root: &std::path::Path, transfer: &Transfer) -> Vec<PickupDisk> {
        transfer
            .edits
            .iter()
            .filter_map(|edit| match edit.target {
                Target::Publication(id) => Some(PickupDisk {
                    id,
                    path: root.join(id.to_string()),
                }),
                _ => None,
            })
            .collect()
    }

    impl Storage for StagedSpawnDisk<'_> {
        fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            if matches!(target, Target::Player(_)) {
                self.player.read(target)
            } else {
                self.actors
                    .iter_mut()
                    .find(|actor| *target == Target::Entity(actor.id))
                    .ok_or(ReplayError::Unavailable)?
                    .read(target)
            }
        }

        fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
            self.player.apply(edit)
        }
    }

    #[test]
    #[ignore = "subprocess for staged actor publication crash injection"]
    #[expect(clippy::unwrap_used, reason = "fixture setup")]
    fn staged_actor_spawn_crash_child() {
        let root =
            std::path::PathBuf::from(std::env::var_os("MODDEDMC_TEST_TRANSFER_ROOT").unwrap());
        let id = Uuid::parse_str(&std::env::var("MODDEDMC_TEST_TRANSFER_ID").unwrap()).unwrap();
        let transfer = Transfer::decode(id, &std::fs::read(root.join("fixture")).unwrap()).unwrap();
        let storage = death_player_storage(&root);
        let mut disk = StagedSpawnDisk {
            player: PlayerStorage(&storage),
            actors: staged_spawn_disks(&root, &transfer),
        };
        let _ = super::commit_transfer(&root.join("data.nbt"), &transfer, &mut disk);
        std::process::exit(17);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn staged_actor_spawn_crash_preserves_exact_stack_and_all_publications() -> std::io::Result<()>
    {
        use crate::player_transactions::fixture_staged_actor_spawn;
        use moddedmc_api::abi::Str;
        use pumpkin_data::data_component_impl::{CustomDataImpl, DamageImpl};

        let mut held = ItemStack::new(1, &Item::DIAMOND_SWORD);
        let mut owner = NbtCompound::new();
        owner.put_string("fixture:serial", "preserve exact ownership".into());
        held.set_data_component(CustomDataImpl::new(owner));
        held.set_data_component(DamageImpl { damage: 7 });
        let mut worn = held.clone();
        worn.set_data_component(DamageImpl { damage: 8 });
        let bytes = |stack: &ItemStack| Nbt::from(stack.to_nbt().unwrap()).write_canonical();
        let before = bytes(&held);
        let after = bytes(&worn);
        for (boundary, committed, slot, pair) in [
            ("host_before_transfer_commit", false, 4, false),
            ("host_after_transfer_commit", true, 40, false),
            ("host_before_transfer_retirement", true, 4, false),
            ("host_before_transfer_commit", false, 4, true),
            ("host_after_transfer_commit", true, 40, true),
            ("host_before_transfer_retirement", true, 4, true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-staged-spawn-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let player = Uuid::new_v4();
            let actor = Uuid::new_v4();
            let plan = actor_publication_fixture(actor, &[7, 2, 6]);
            let (_, mut nbt) = fixture_journal(player, "fixture:staged_spawn", b"");
            let mut image = Image::from_nbt(player, &nbt).unwrap();
            image.selected = 4;
            image.slots[slot] = held.clone();
            image.revision = 1;
            image.write_nbt(&mut nbt).unwrap();
            let storage = death_player_storage(&root);
            storage
                .save_menu_snapshot(&player, None, nbt.clone())
                .unwrap();
            drop(storage);
            persist(&path, &HashMap::new())?;

            let image = || Image::from_nbt(player, &nbt).unwrap();
            let unchanged = (Str::new(&before), Str::new(&before));
            assert!(fixture_staged_actor_spawn(image(), slot, unchanged, false, &plan).is_none());
            assert!(fixture_staged_actor_spawn(image(), slot, unchanged, true, &plan).is_some());
            let stale = (Str::new(&after), Str::new(&before));
            assert!(fixture_staged_actor_spawn(image(), slot, stale, false, &plan).is_none());
            let mut transfer = fixture_staged_actor_spawn(
                image(),
                slot,
                (Str::new(&before), Str::new(&after)),
                false,
                &plan,
            )
            .unwrap();
            let sister = pair.then(|| {
                let mut plan = actor_publication_fixture(Uuid::new_v4(), &[9, 6, 3]);
                plan.dimension = "world_nether".into();
                transfer
                    .edits
                    .push(crate::player_transactions::publication(&plan).unwrap());
                plan
            });
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;

            let result = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::staged_actor_spawn_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!result.status.success(), "{boundary}: {result:?}");
            assert!(
                !matches!(result.status.code(), Some(17 | 101)),
                "{boundary}: {result:?}"
            );
            let values = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                values.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            assert!(!values.contains_key(&super::drop_key(actor)));

            let storage = death_player_storage(&root);
            let mut disk = StagedSpawnDisk {
                player: PlayerStorage(&storage),
                actors: staged_spawn_disks(&root, &transfer),
            };
            for _ in 0..2 {
                saves().remove(&path);
                super::recover_transfers(&path, &mut disk).unwrap();
                let image = Image::decode(
                    player,
                    &disk.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                assert_eq!(
                    &bytes(&image.slots[slot]),
                    if committed { &after } else { &before }
                );
                assert_eq!(image.selected, 4);
                assert_eq!(image.revision, if committed { 2 } else { 1 });
                let values = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    values.len(),
                    usize::from(committed) * (1 + usize::from(pair))
                );
                if committed {
                    for expected in std::iter::once(&plan).chain(sister.as_ref()) {
                        let id = expected.id().unwrap();
                        let recovered =
                            super::DropPlan::decode(id, &values[&super::drop_key(id)]).unwrap();
                        assert_eq!(recovered.dimension, expected.dimension);
                        assert_eq!(recovered.record, expected.record);
                    }
                    assert_eq!(
                        super::commit_transfer(&path, &transfer, &mut disk),
                        TransferOutcome::Rejected(ReplayError::Stale)
                    );
                }
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn staged_controlled_projectile_batch_crash_spends_hand_stack_once() -> std::io::Result<()> {
        use crate::player_transactions::fixture_staged_projectile_launch;
        use moddedmc_api::abi::Str;

        let mut held = ItemStack::new(1, &Item::DIAMOND_SWORD);
        held.set_data_component(pumpkin_data::data_component_impl::DamageImpl { damage: 1560 });
        let mut still_usable = held.clone();
        still_usable
            .set_data_component(pumpkin_data::data_component_impl::DamageImpl { damage: 1559 });
        let player = Uuid::new_v4();
        let (_, nbt) = fixture_journal(player, "fixture:projectile_launch", b"");
        let mut image = Image::from_nbt(player, &nbt).unwrap();
        image.selected = 0;
        image.slots[0] = still_usable.clone();
        let premature = Nbt::from(still_usable.to_nbt().unwrap()).write_canonical();
        assert!(
            fixture_staged_projectile_launch(image, Str::new(&[]), Str::new(&premature), &[])
                .is_none()
        );
        let expected = Nbt::from(held.to_nbt().unwrap()).write_canonical();
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root =
                std::env::temp_dir().join(format!("mmc-projectile-launch-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let player = Uuid::new_v4();
            let (_, mut nbt) = fixture_journal(player, "fixture:projectile_launch", b"");
            let mut image = Image::from_nbt(player, &nbt).unwrap();
            image.slots[0] = held.clone();
            image.selected = 0;
            image.revision = 1;
            image.write_nbt(&mut nbt).unwrap();
            let storage = death_player_storage(&root);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            drop(storage);
            persist(&path, &HashMap::new())?;

            let batch = Uuid::new_v4();
            let plans: Vec<_> = (0..moddedmc_api::abi::MAX_PROJECTILE_BATCH)
                .map(|order| {
                    let mut record = NbtCompound::new();
                    let kind = "minecraft:snowball";
                    record.put_uuid(crate::journaled_projectiles::LAUNCH_BATCH_TAG, batch);
                    record.put_int(crate::journaled_projectiles::LAUNCH_ORDER_TAG, order as i32);
                    record.put_string("id", kind.into());
                    record.put_uuid("UUID", Uuid::new_v4());
                    record.put_uuid("Owner", player);
                    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
                    record.put_bool("PumpkinControlledProjectile", true);
                    record.put_bool("NoGravity", true);
                    record.put_list("Pos", [4.5, 64.0, 4.5].map(NbtTag::Double).to_vec());
                    record.put_list("Motion", [1.0, 0.25, -2.0].map(NbtTag::Double).to_vec());
                    let mut flight = NbtCompound::new();
                    flight.put_string("mod", "fixture".into());
                    flight.put("state", NbtTag::ByteArray(Box::new([5, -8, 12])));
                    let mut namespace = NbtCompound::new();
                    namespace.put_compound("controlled_projectile", flight);
                    let mut data = NbtCompound::new();
                    data.put_compound("moddedmc", namespace);
                    record.put_compound("data", data);
                    super::DropPlan {
                        dimension: "world".into(),
                        record,
                    }
                })
                .collect();
            let transfer =
                fixture_staged_projectile_launch(image, Str::new(&[]), Str::new(&expected), &plans)
                    .unwrap();
            let mut duplicate = transfer.clone();
            duplicate.edits.push(transfer.edits[1].clone());
            assert!(duplicate.encode().is_none());
            for plan in &plans {
                let mut invalid = plan.clone();
                invalid
                    .record
                    .put_bool("PumpkinControlledProjectile", false);
                assert!(
                    super::DropPlan::decode(plan.id().unwrap(), &invalid.encode().unwrap())
                        .is_none()
                );
            }
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::staged_actor_spawn_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!child.status.success(), "{boundary}: {child:?}");
            assert!(
                !matches!(child.status.code(), Some(17 | 101)),
                "{boundary}: {child:?}"
            );
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert_eq!(
                staged.contains_key(&super::transfer_key(transfer.id)),
                committed
            );
            assert!(
                plans
                    .iter()
                    .all(|plan| !staged.contains_key(&super::drop_key(plan.id().unwrap())))
            );

            let storage = death_player_storage(&root);
            let mut disk = StagedSpawnDisk {
                player: PlayerStorage(&storage),
                actors: staged_spawn_disks(&root, &transfer),
            };
            for _ in 0..2 {
                saves().remove(&path);
                super::recover_transfers(&path, &mut disk).unwrap();
                let current = Image::decode(
                    player,
                    &disk.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                assert_eq!(current.revision, if committed { 2 } else { 1 });
                if committed {
                    assert!(current.slots[0].is_empty());
                } else {
                    assert!(crate::player_transactions::same(&current.slots[0], &held));
                }
                let pending = decode(&std::fs::read(&path)?).unwrap();
                let expected_count = if committed { plans.len() } else { 0 };
                assert_eq!(pending.len(), expected_count);
                let (ordinary, shots) = super::pending_drops(&pending, "world");
                assert!(ordinary.is_empty());
                assert_eq!(shots.get(&batch).map_or(0, Vec::len), expected_count);
                if let Some(shots) = shots.get(&batch) {
                    assert!(
                        shots
                            .iter()
                            .zip(&plans)
                            .all(|((_, _, shot), plan)| shot.record == plan.record)
                    );
                }
                for plan in &plans {
                    let id = plan.id().unwrap();
                    if committed {
                        let recovered =
                            super::DropPlan::decode(id, &pending[&super::drop_key(id)]).unwrap();
                        assert_eq!(recovered.record, plan.record);
                    }
                }
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn native_projectile_launch_crash_preserves_hand_and_single_publication() -> std::io::Result<()>
    {
        use crate::player_transactions::fixture_native_projectile_launch;

        let mut held = ItemStack::new(4, &Item::EGG);
        held.set_data_component(pumpkin_data::data_component_impl::CustomNameImpl {
            name: pumpkin_util::text::TextComponent::text("journal egg"),
        });
        for (boundary, committed, creative) in [
            ("host_before_transfer_commit", false, false),
            ("host_after_transfer_commit", true, false),
            ("host_before_transfer_retirement", true, false),
            ("host_after_transfer_commit", true, true),
        ] {
            let root =
                std::env::temp_dir().join(format!("mmc-native-projectile-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let player = Uuid::new_v4();
            let (_, mut nbt) = fixture_journal(player, "fixture:native_projectile", b"");
            let mut image = Image::from_nbt(player, &nbt).unwrap();
            image.selected = 0;
            image.slots[0] = held.clone();
            image.revision = 1;
            image.write_nbt(&mut nbt).unwrap();
            let over_limit = Image::from_nbt(player, &nbt).unwrap();
            let storage = death_player_storage(&root);
            storage.save_menu_snapshot(&player, None, nbt).unwrap();
            drop(storage);
            persist(&path, &HashMap::new())?;

            let mut record = NbtCompound::new();
            record.put_string("id", "minecraft:egg".into());
            record.put_uuid("UUID", Uuid::new_v4());
            record.put_uuid("Owner", player);
            record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
            record.put_list("Pos", [4.5, 64.0, 4.5].map(NbtTag::Double).to_vec());
            record.put_list("Motion", [0.5, 0.25, -1.0].map(NbtTag::Double).to_vec());
            let plan = super::DropPlan {
                dimension: "world".into(),
                record,
            };
            let id = plan.id().unwrap();
            let mut invalid = plan.clone();
            invalid.record.put_uuid(
                crate::journaled_projectiles::LAUNCH_BATCH_TAG,
                Uuid::new_v4(),
            );
            assert!(super::DropPlan::decode(id, &invalid.encode().unwrap()).is_none());
            assert!(
                fixture_native_projectile_launch(over_limit, held.clone(), 5, creative, &plan)
                    .is_none()
            );
            let transfer =
                fixture_native_projectile_launch(image, held.clone(), 1, creative, &plan).unwrap();
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::staged_actor_spawn_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!child.status.success(), "{boundary}: {child:?}");
            assert!(
                !matches!(child.status.code(), Some(17 | 101)),
                "{boundary}: {child:?}"
            );
            let storage = death_player_storage(&root);
            let mut disk = StagedSpawnDisk {
                player: PlayerStorage(&storage),
                actors: staged_spawn_disks(&root, &transfer),
            };
            for _ in 0..2 {
                saves().remove(&path);
                super::recover_transfers(&path, &mut disk).unwrap();
                let current = Image::decode(
                    player,
                    &disk.read(&Target::Player(player)).unwrap().unwrap(),
                )
                .unwrap();
                assert_eq!(current.revision, if committed { 2 } else { 1 });
                assert!(current.slots[0].are_items_and_components_equal(&held));
                assert_eq!(
                    current.slots[0].item_count,
                    if committed && !creative { 3 } else { 4 }
                );
                let pending = decode(&std::fs::read(&path)?).unwrap();
                let (ordinary, batches) = super::pending_drops(&pending, "world");
                assert!(batches.is_empty());
                assert_eq!(ordinary.len(), usize::from(committed));
                if committed {
                    assert_eq!(ordinary[0].2.record, plan.record);
                    assert!(pending.contains_key(&super::drop_key(id)));
                }
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    fn actor_publication_fixture(actor: Uuid, payload: &[u8]) -> super::DropPlan {
        let mut native = NbtCompound::new();
        native.put_string("native_actor", "fixture".into());
        native.put("native_actor_physics", NbtTag::Byte(0));
        native.put(
            "native_actor_data",
            NbtTag::ByteArray(payload.iter().map(|&byte| byte.cast_signed()).collect()),
        );
        let mut data = NbtCompound::new();
        data.put_compound("moddedmc", native);
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", actor);
        record.put_string("id", "minecraft:interaction".into());
        record.put_float("width", 1.0);
        record.put_float("height", 1.0);
        record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
        record.put(
            "Pos",
            NbtTag::List(vec![
                NbtTag::Double(1.5),
                NbtTag::Double(64.0),
                NbtTag::Double(2.5),
            ]),
        );
        record.put_compound("data", data);
        super::DropPlan {
            dimension: "world".into(),
            record,
        }
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn actor_index_and_projectile_batch_recover_as_one_decision() -> std::io::Result<()> {
        let actor = Uuid::new_v4();
        let target = Target::Entity(actor);
        let owner = "fixture:machine_index";
        let source_image = |payload: &[u8]| {
            let plan = actor_publication_fixture(actor, payload);
            crate::menu_checkpoint::transfer::entity::encode("world", actor, &plan.record).unwrap()
        };
        let before = source_image(b"loaded");
        let after = source_image(b"spent");
        let plans = [
            actor_publication_fixture(Uuid::new_v4(), b"bolt-one"),
            actor_publication_fixture(Uuid::new_v4(), b"bolt-two"),
        ];
        for (boundary, committed) in [
            ("host_before_transfer_commit", false),
            ("host_after_transfer_commit", true),
            ("host_before_transfer_retirement", true),
        ] {
            let root = std::env::temp_dir().join(format!("mmc-actor-batch-{}", Uuid::new_v4()));
            let path = root.join("data.nbt");
            let actor_path = root.join("actor.nbt");
            let mut edits = vec![
                TransferEdit {
                    target: target.clone(),
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                },
                TransferEdit {
                    target: Target::Archive(owner.into()),
                    before: Some(b"loaded".to_vec()),
                    after: Some(b"spent".to_vec()),
                },
            ];
            edits.extend(
                plans
                    .iter()
                    .map(|plan| crate::player_transactions::publication(plan).unwrap()),
            );
            let transfer = Transfer {
                id: Uuid::new_v4(),
                edits,
            };
            persist(&path, &HashMap::from([(owner.into(), b"loaded".to_vec())]))?;
            std::fs::write(&actor_path, &before)?;
            std::fs::write(root.join("fixture"), transfer.encode().unwrap())?;
            let child = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "saved_data::tests::actor_payload_crash_child",
                ])
                .env("MODDEDMC_TEST_TRANSFER_ROOT", &root)
                .env("MODDEDMC_TEST_TRANSFER_ID", transfer.id.to_string())
                .env("MODDEDMC_CRASH_AT", boundary)
                .current_dir(&root)
                .output()?;
            assert!(!child.status.success(), "{child:?}");
            assert_ne!(child.status.code(), Some(101), "{child:?}");
            let staged = decode(&std::fs::read(&path)?).unwrap();
            assert!(
                plans
                    .iter()
                    .all(|plan| !staged.contains_key(&super::drop_key(plan.id().unwrap())))
            );
            let mut disk = ActorPublicationDisk {
                source: ActorPayloadDisk {
                    path: actor_path,
                    target: target.clone(),
                    writes: 0,
                },
                outputs: plans.iter().map(|plan| plan.id().unwrap()).collect(),
            };
            for _ in 0..2 {
                saves().remove(&path);
                assert_eq!(super::recover_transfers(&path, &mut disk), Ok(()));
                assert_eq!(
                    disk.read(&target),
                    Ok(Some(if committed {
                        after.clone()
                    } else {
                        before.clone()
                    }))
                );
                let values = decode(&std::fs::read(&path)?).unwrap();
                assert_eq!(
                    values[owner],
                    if committed {
                        b"spent".to_vec()
                    } else {
                        b"loaded".to_vec()
                    }
                );
                assert_eq!(values.len(), if committed { 3 } else { 1 });
                if committed {
                    for plan in &plans {
                        let id = plan.id().unwrap();
                        assert_eq!(
                            super::DropPlan::decode(id, &values[&super::drop_key(id)])
                                .unwrap()
                                .record,
                            plan.record
                        );
                    }
                }
            }
            saves().remove(&path);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    fn durable_actor_spawn_conserves_items_after_restart() -> std::io::Result<()> {
        struct ActorStorage<'a> {
            player: PlayerStorage<'a>,
            disk: DiskImages,
            interrupted: bool,
        }

        impl Storage for ActorStorage<'_> {
            fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
                if matches!(target, Target::Player(_)) {
                    self.player.read(target)
                } else {
                    self.disk.read(target)
                }
            }

            fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
                if self.interrupted {
                    return Err(ReplayError::Unavailable);
                }
                if matches!(edit.target, Target::Player(_)) {
                    self.player.apply(edit)
                } else {
                    self.disk.apply(edit)
                }
            }
        }

        let stack = |count| {
            Nbt::from(ItemStack::new(count, &Item::DIAMOND).to_nbt().unwrap())
                .write_canonical()
                .to_vec()
        };
        for source_kind in 0..3 {
            let root = std::env::temp_dir().join(format!("mmc-actor-spawn-{}", Uuid::new_v4()));
            let path = root.join("moddedmc").join("saved_data.nbt");
            let player_path = root.join("players").join("data");
            let player = Uuid::new_v4();
            let actor = Uuid::new_v4();
            let owner = "fixture:actor_spawn";
            let output_key = super::drop_key(actor);
            let storage = ServerPlayerData::new(player_path.clone(), Duration::from_secs(60), true);
            let mut disk = DiskImages::default();
            let (source, before, after) = match source_kind {
                0 => {
                    let (_, mut nbt) = fixture_journal(player, owner, b"");
                    let mut image = Image::from_nbt(player, &nbt).unwrap();
                    image.slots[0] = ItemStack::new(7, &Item::DIAMOND);
                    image.revision = 1;
                    image.write_nbt(&mut nbt).unwrap();
                    storage.save_menu_snapshot(&player, None, nbt).unwrap();
                    let before = image.encode().unwrap();
                    image.slots[0] = ItemStack::new(3, &Item::DIAMOND);
                    image.revision += 1;
                    (Target::Player(player), before, image.encode().unwrap())
                }
                1 => (Target::Archive(owner.into()), stack(7), stack(3)),
                _ => {
                    let target = Target::Cell {
                        dimension: "world".into(),
                        pos: [1, 64, 2],
                    };
                    disk.values.insert(target.clone(), stack(7));
                    (target, stack(7), stack(3))
                }
            };
            let initial = if source_kind == 1 {
                HashMap::from([(owner.to_owned(), before.clone())])
            } else {
                HashMap::new()
            };
            persist(&path, &initial)?;
            let payload = stack(4);
            let plan = actor_publication_fixture(actor, &payload);
            let record = plan.record.clone();
            let output = crate::player_transactions::publication(&plan).unwrap();
            let transfer = Transfer {
                id: Uuid::new_v4(),
                edits: vec![
                    TransferEdit {
                        target: source.clone(),
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                    },
                    output,
                ],
            };
            let journal_key = super::transfer_key(transfer.id);
            let entity = Target::Entity(actor);
            let entity_image =
                crate::menu_checkpoint::transfer::entity::encode("world", actor, &record).unwrap();
            let mut adapter = ActorStorage {
                player: PlayerStorage(&storage),
                disk,
                interrupted: true,
            };

            // An existing UUID prevents the decision and leaves every source intact.
            adapter
                .disk
                .values
                .insert(entity.clone(), entity_image.clone());
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );
            assert_eq!(decode(&std::fs::read(&path)?).unwrap(), initial);
            if source_kind != 1 {
                assert_eq!(adapter.read(&source), Ok(Some(before.clone())));
            }
            adapter.disk.values.remove(&entity);
            if source_kind == 1 {
                // Stop immediately after the archive and decision are persisted.
                let _flush = super::FLUSH.lock().unwrap();
                let mut all = saves();
                let super::Loaded::Ready(save) = super::get_or_load(&mut all, &path) else {
                    return Err(std::io::Error::other("archive unavailable"));
                };
                assert_eq!(
                    super::stage_transfer(save, &path, &transfer, &mut adapter),
                    Ok(())
                );
            } else {
                assert_eq!(
                    super::commit_transfer(&path, &transfer, &mut adapter),
                    TransferOutcome::CommittedPending(ReplayError::Unavailable)
                );
                assert_eq!(adapter.read(&source), Ok(Some(before)));
            }
            let committed = decode(&std::fs::read(&path)?).unwrap();
            assert!(committed.contains_key(&journal_key));
            assert!(!committed.contains_key(&output_key));
            assert_eq!(adapter.read(&entity), Ok(None));

            // Restart with only durable images, then retire the exact decision twice.
            let disk = adapter.disk;
            saves().remove(&path);
            drop(storage);
            let storage = ServerPlayerData::new(player_path, Duration::from_secs(60), true);
            let mut adapter = ActorStorage {
                player: PlayerStorage(&storage),
                disk,
                interrupted: false,
            };
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            let settled = decode(&std::fs::read(&path)?).unwrap();
            assert!(!settled.contains_key(&journal_key));
            assert_eq!(settled.len(), if source_kind == 1 { 2 } else { 1 });
            if source_kind == 1 {
                assert_eq!(settled.get(owner), Some(&after));
            } else {
                assert_eq!(adapter.read(&source), Ok(Some(after.clone())));
            }
            let pending = &settled[&output_key];
            let plan = super::DropPlan::decode(actor, pending).unwrap();
            assert_eq!(plan.record, record);
            let actor_data = plan
                .record
                .get_compound("data")
                .unwrap()
                .get_compound("moddedmc")
                .unwrap();
            let Some(NbtTag::ByteArray(bytes)) = actor_data.get("native_actor_data") else {
                return Err(std::io::Error::other("actor payload missing"));
            };
            let bytes: Vec<_> = bytes.iter().map(|byte| byte.cast_unsigned()).collect();
            let received = crate::stacks::read_stack(moddedmc_api::abi::Str::new(&bytes)).unwrap();
            let remaining = if source_kind == 0 {
                Image::decode(player, &after).unwrap().slots[0].clone()
            } else {
                crate::stacks::read_stack(moddedmc_api::abi::Str::new(&after)).unwrap()
            };
            assert!(received.are_items_and_components_equal(&remaining));
            assert_eq!(received.item_count + remaining.item_count, 7);
            assert_eq!(
                super::commit_transfer(&path, &transfer, &mut adapter),
                TransferOutcome::Rejected(ReplayError::Stale)
            );

            // Model the publisher's fenced disk write, then restart before its
            // acknowledgement. The pending record retains exactly this UUID.
            assert_eq!(
                adapter.disk.apply(&TransferEdit {
                    target: entity.clone(),
                    before: None,
                    after: Some(entity_image.clone()),
                }),
                Ok(())
            );
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(adapter.read(&entity), Ok(Some(entity_image)));
            assert_eq!(decode(&std::fs::read(&path)?).unwrap(), settled);
            assert!(super::acknowledge_drop(&path, &output_key, pending));
            assert!(!super::acknowledge_drop(&path, &output_key, pending));
            saves().remove(&path);
            assert_eq!(super::recover_transfers(&path, &mut adapter), Ok(()));
            assert_eq!(
                adapter
                    .disk
                    .values
                    .keys()
                    .filter(|target| matches!(target, Target::Entity(_)))
                    .count(),
                1
            );
            assert!(
                !decode(&std::fs::read(&path)?)
                    .unwrap()
                    .contains_key(&output_key)
            );
            saves().remove(&path);
            drop(storage);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }
}
