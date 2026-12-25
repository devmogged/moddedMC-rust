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
static HAS_PENDING_DROPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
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

pub static MENU_CONTENT_EXPERIENCE: abi::InventoryMenuExperienceV2 =
    abi::InventoryMenuExperienceV2 {
        base: abi::InventoryMenuExperienceV1 {
            size: size_of::<abi::InventoryMenuExperienceV2>(),
            commit: Transaction::commit_experience,
        },
        commit_content: Transaction::commit_content_experience,
    };

pub static CHECKED_SAVED_DATA: abi::CheckedSavedDataV1Flush = abi::CheckedSavedDataV1Flush {
    base: abi::CheckedSavedDataV1 {
        size: size_of::<abi::CheckedSavedDataV1Flush>(),
        write: write_checked,
        commit_menu: Transaction::commit_checked,
    },
    flush_funded,
};

#[derive(Clone, Copy)]
pub enum Preimage<'a> {
    Any,
    Exact(Option<&'a [u8]>),
}

impl<'a> Preimage<'a> {
    unsafe fn from_edit(edit: &'a abi::OutputArchiveEdit) -> Option<Self> {
        let valid = |bytes: Str| {
            bytes.len <= abi::MAX_SAVED_DATA_BYTES && (bytes.len == 0 || !bytes.ptr.is_null())
        };
        if !valid(edit.expected)
            || !valid(edit.replacement)
            || (!edit.expected_present && edit.expected.len != 0)
        {
            return None;
        }
        // SAFETY: both bounded byte strings are lent for the life of this edit.
        Some(Self::Exact(
            edit.expected_present
                .then(|| unsafe { edit.expected.bytes() }),
        ))
    }

    fn matches(self, current: Option<&Vec<u8>>) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(expected) => expected == current.map(Vec::as_slice),
        }
    }
}

pub struct Transaction {
    world: WorldRef,
    owner: &'static str,
    pub committed: bool,
    return_slot: Option<usize>,
    before_slots: Option<Vec<Option<bytes::Bytes>>>,
    cooking_award: Option<crate::inventory_menu::cooking_awards::Award>,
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
            before: pending.before.to_vec(),
            after: pending.after.to_vec(),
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
            return_slot: None,
            before_slots: None,
            cooking_award: None,
            checkpoint: None,
            checkpoint_required: false,
            checkpoint_committed: false,
        }
    }

    pub const fn with_return_slot(mut self, slot: Option<usize>) -> Self {
        self.return_slot = slot;
        self
    }

    pub unsafe extern "C" fn return_slot(transaction: *mut c_void) -> i32 {
        // SAFETY: callers borrow the same live transaction as before_slots.
        unsafe { transaction.cast::<Self>().as_ref() }
            .and_then(|change| change.return_slot)
            .and_then(|slot| i32::try_from(slot).ok())
            .unwrap_or(-1)
    }

    pub fn with_before_slots(mut self, before_slots: Vec<Option<bytes::Bytes>>) -> Self {
        self.before_slots = Some(before_slots);
        self
    }

    pub fn cooking_before(&self) -> Option<&[Option<bytes::Bytes>]> {
        if !self.committed || self.return_slot.is_some() || self.cooking_award.is_some() {
            return None;
        }
        self.before_slots.as_deref()
    }

    pub fn record_cooking(&mut self, award: crate::inventory_menu::cooking_awards::Award) {
        self.cooking_award = Some(award);
    }

    pub const fn take_cooking(&mut self) -> Option<crate::inventory_menu::cooking_awards::Award> {
        self.cooking_award.take()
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

    unsafe extern "C" fn commit_content_experience(
        raw: *mut c_void,
        edit: *const abi::ManagedContentExperience,
    ) -> bool {
        use crate::menu_checkpoint::transfer::block;
        // SAFETY: the active managed callback lends its transaction and descriptor.
        let (Some(transaction), Some(edit)) =
            (unsafe { (raw.cast::<Self>().as_mut(), edit.as_ref()) })
        else {
            return false;
        };
        if transaction.committed
            || transaction.has_world_drops()
            || edit.cells.is_null()
            || !(1..=2).contains(&edit.cell_count)
            || !(1..=65_535).contains(&edit.amount)
        {
            return false;
        }
        // SAFETY: the bounded participant slice and optional archive are borrowed for this call.
        let (cells, archive) = unsafe {
            (
                std::slice::from_raw_parts(edit.cells, edit.cell_count),
                edit.archive.as_ref(),
            )
        };
        let Some(cells) = cells
            .iter()
            .map(block::decode_participant)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        // SAFETY: the transaction owns this world handle until the callback returns.
        let Some(world) = (unsafe { content::world(transaction.world) }) else {
            return false;
        };
        let Some(pending) = transaction.checkpoint.as_ref() else {
            return false;
        };
        let Some(player) = world.get_player_by_uuid(pending.player) else {
            return false;
        };
        let at = player.living_entity.entity.pos.load();
        if !player.living_entity.is_alive()
            || !cells.iter().all(|cell| {
                let pos = cell.position.0;
                let dx = at.x - f64::from(pos.x) - 0.5;
                let dy = at.y - f64::from(pos.y) - 0.5;
                let dz = at.z - f64::from(pos.z) - 0.5;
                content::block_owner(cell.expected.state.to_block()) == Some(transaction.owner)
                    && dx.mul_add(dx, dy.mul_add(dy, dz * dz)) <= 81.0
            })
        {
            return false;
        }
        let Some(plans) = pending.plan_result_experience(world, edit.amount) else {
            return false;
        };
        let Some(mut outputs) = plans
            .iter()
            .map(crate::player_transactions::publication)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if let Some(archive) = archive {
            let Some(key) = transfer_key_name(archive.key) else {
                return false;
            };
            if !archive.expected_present
                || archive.expected.len == 0
                || key
                    .split_once(':')
                    .is_none_or(|(owner, _)| owner != transaction.owner)
            {
                return false;
            }
            let Some(edit) = crate::block_output::archive_edit(archive) else {
                return false;
            };
            outputs.push(edit);
        } else if cells
            .iter()
            .all(|cell| cell.expected.entity.as_ref() == Some(&cell.replacement))
        {
            return false;
        }
        transaction.persist_journaled_external(|_, _, _| {
            block::settle_managed_menu_experience(world, &cells, outputs)
        })
    }

    pub unsafe extern "C" fn commit(transaction: *mut c_void, key: u64, value: Str) -> bool {
        // SAFETY: forwarded from the current menu callback.
        unsafe { Self::commit_value(transaction, key, value, Preimage::Any) }
    }

    unsafe extern "C" fn commit_checked(
        transaction: *mut c_void,
        edit: *const abi::OutputArchiveEdit,
    ) -> bool {
        // SAFETY: the descriptor, images and transaction are borrowed for this callback.
        unsafe {
            let Some(edit) = edit.as_ref() else {
                return false;
            };
            let Some(expected) = Preimage::from_edit(edit) else {
                return false;
            };
            Self::commit_value(transaction, edit.key, edit.replacement, expected)
        }
    }

    unsafe fn commit_value(
        transaction: *mut c_void,
        key: u64,
        value: Str,
        expected: Preimage<'_>,
    ) -> bool {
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
                Some((key.stored, unsafe { value.bytes() }, expected)),
            );
            transaction.checkpoint_committed = result;
            result
        } else {
            // SAFETY: the transaction borrows the live world and value for this synchronous write.
            unsafe {
                write_value(
                    transaction.world,
                    key,
                    value,
                    Some(transaction.owner),
                    true,
                    expected,
                )
            }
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

/// Resolve a key registered by the owner and its exact available archive preimage.
pub fn owned_archive_image(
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
    all.entry(path.to_owned()).or_insert_with(|| {
        let loaded = load(path);
        if let Loaded::Ready(save) = &loaded
            && save.values.keys().any(|key| key.starts_with(DROP_PREFIX))
        {
            HAS_PENDING_DROPS.store(true, std::sync::atomic::Ordering::Release);
        }
        loaded
    })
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
    unsafe { write_value(raw, handle, value, None, false, Preimage::Any) }
}

unsafe extern "C" fn write_checked(raw: WorldRef, edit: *const abi::OutputArchiveEdit) -> bool {
    // SAFETY: the world, descriptor and images are borrowed for this call.
    unsafe {
        let Some(edit) = edit.as_ref() else {
            return false;
        };
        let Some(expected) = Preimage::from_edit(edit) else {
            return false;
        };
        write_value(raw, edit.key, edit.replacement, None, false, expected)
    }
}

unsafe extern "C" fn flush_funded(raw: WorldRef, handle: u64, expected: Str) -> bool {
    if expected.len == 0 || expected.len > abi::MAX_SAVED_DATA_BYTES || expected.ptr.is_null() {
        return false;
    }
    let (Some(path), Some(key)) = (data_path(raw), transfer_key_name(handle)) else {
        return false;
    };
    // SAFETY: the ABI borrows these bounded bytes through this synchronous call.
    persist_exact_archive(&path, &key, unsafe { expected.bytes() })
}

pub fn persist_exact_archive(path: &Path, key: &str, expected: &[u8]) -> bool {
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return false;
    };
    flush_funded_image(save, path, key, expected)
}
fn flush_funded_image(save: &mut Save, path: &Path, key: &str, expected: &[u8]) -> bool {
    if expected.is_empty()
        || save.values.get(key).map(Vec::as_slice) != Some(expected)
        || !participant_available(&save.values, key)
    {
        return false;
    }
    if !save.dirty {
        return true;
    }
    match read_bounded(path) {
        Ok(bytes) => match decode(&bytes) {
            Ok(on_disk) if on_disk.get(key).map(Vec::as_slice) == Some(expected) => return true,
            Ok(_) => {}
            Err(_) => return false,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    // Persist the current whole save, not a replacement from the caller.
    if persist(path, &save.values).is_err() {
        return false;
    }
    save.dirty = false;
    true
}

/// Commit the same snapshot used by inventory transactions before publishing external effects.
/// The claim survives a process restart even if the normal world save has not run.
/// Chunk entities are independent: callers must never replay a committed claim.
unsafe extern "C" fn commit(raw: WorldRef, handle: u64, value: Str) -> bool {
    // SAFETY: the ABI borrows the value for this call.
    unsafe { write_value(raw, handle, value, None, true, Preimage::Any) }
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
    expected: Preimage<'_>,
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
    if !expected.matches(save.values.get(&key.stored))
        || !participant_available(&save.values, &key.stored)
    {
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
        Target::Block { .. }
        | Target::Cell { .. }
        | Target::FluidCell { .. }
        | Target::MountedCell { .. }
        | Target::BucketCell { .. } => transfer_available(values, target),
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

    fn finish(&mut self) -> Result<(), ReplayError> {
        self.external.finish()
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
    // Scoped fault controls isolate a bucket visit from earlier train motion,
    // receiver deliveries, and every other use of this same journal.
    let bucket_visit = matches!(
        transfer.edits.last().map(|edit| &edit.target),
        Some(Target::BucketCell { .. })
    );
    if bucket_visit {
        crash_at("host_before_archive_bucket_commit");
    }
    crash_at("host_before_transfer_commit");
    if !replace_values(save, path, values) {
        return Err(ReplayError::Unavailable);
    }
    crash_at("host_after_transfer_commit");
    if bucket_visit {
        crash_at("host_after_archive_bucket_commit");
    }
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
    commit_transfer_inner(path, transfer, external, false, None)
}

/// A caller-owned stack must already have a durable archive preimage before
/// offering it to another participant. Check under the same flush fence.
pub fn commit_persisted_archive_transfer(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
) -> TransferOutcome {
    commit_transfer_inner(path, transfer, external, true, None)
}

pub struct ArchiveWitness<'a> {
    pub key: String,
    pub expected: &'a [u8],
}

/// Compare an unchanged owned archive within the native debit's existing save fence.
pub fn commit_archive_witness_transfer(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
    witness: &ArchiveWitness<'_>,
) -> TransferOutcome {
    commit_transfer_inner(path, transfer, external, false, Some(witness))
}

fn commit_transfer_inner(
    path: &Path,
    transfer: &Transfer,
    external: &mut impl Storage,
    require_persisted_archive: bool,
    witness: Option<&ArchiveWitness<'_>>,
) -> TransferOutcome {
    let _flush = FLUSH.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = saves();
    let Loaded::Ready(save) = get_or_load(&mut all, path) else {
        return TransferOutcome::Rejected(ReplayError::Unavailable);
    };
    if let Some(witness) = witness {
        let target = Target::Archive(witness.key.clone());
        if save.values.get(&witness.key).map(Vec::as_slice) != Some(witness.expected)
            || !target_available(&save.values, &target)
            || transfer
                .edits
                .iter()
                .any(|edit| edit.target.overlaps(&target))
        {
            return TransferOutcome::Rejected(ReplayError::Stale);
        }
    }
    if (require_persisted_archive || witness.is_some()) && save.dirty {
        let Some(durable) = read_bounded(path)
            .ok()
            .and_then(|bytes| decode(&bytes).ok())
        else {
            return TransferOutcome::Rejected(ReplayError::Unavailable);
        };
        if witness.is_some_and(|witness| durable.get(&witness.key).map(Vec::as_slice) != Some(witness.expected))
            || (require_persisted_archive && transfer.edits.iter().any(|edit| {
                matches!(&edit.target, Target::Archive(key) if durable.get(key) != edit.before.as_ref())
            }))
        {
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
    if !HAS_PENDING_DROPS.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let mut any_remaining = false;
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
        if !pending.is_empty() || !batches.is_empty() {
            any_remaining = true;
        }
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
    if any_remaining {
        HAS_PENDING_DROPS.store(true, std::sync::atomic::Ordering::Release);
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
    if values.keys().any(|key| key.starts_with(DROP_PREFIX)) {
        HAS_PENDING_DROPS.store(true, std::sync::atomic::Ordering::Release);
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
pub fn commit_menu(
    raw: WorldRef,
    pending: &Pending,
    participant: Option<(String, &[u8], Preimage<'_>)>,
) -> bool {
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
    let participant = if let Some((name, value, expected)) = participant {
        if !expected.matches(values.get(&name)) || !participant_available(&values, &name) {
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
mod contact_tests {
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
}
