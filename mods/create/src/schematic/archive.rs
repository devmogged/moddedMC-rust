//! Save-global named blueprints. The player UUID selects only its own upload
//! namespace; no name ever opens a filesystem path. The existing carried
//! Template remains a placement/preview cache and a legacy read format.
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::World,
    player_transactions,
    saved_data::{self, Key},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    sync::{Mutex, OnceLock},
};

const SHARDS: usize = 16;
const MAX_SHARD_BYTES: usize = 7 * 1024 * 1024;
const MAX_COMPRESSED: usize = 256 * 1024;
const MAX_TEMPLATE: usize = 120 * 1024;
const OWNER: &str = "SourceOwner";
const FILE: &str = "SourceFile";
static KEYS: OnceLock<[Key; SHARDS]> = OnceLock::new();
// Only these three operations publish/consume a named source: Quill, Table,
// and initial printer load. Never wait on a second owner from a callback.
static SOURCE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy)]
pub(super) enum Admission {
    Table,
    Immediate,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Shard {
    sequence: i64,
    entries: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    owner: ByteArray,
    filename: String,
    serial: i64,
    gzip: ByteArray,
}

impl Entry {
    fn by(&self, owner: [u8; 16]) -> bool {
        self.owner
            .iter()
            .copied()
            .eq(owner.into_iter().map(u8::cast_signed))
    }
}

impl Shard {
    fn valid(&self) -> bool {
        let mut names = HashSet::new();
        let mut serials = HashSet::new();
        self.sequence >= 0
            && self.entries.iter().all(|entry| {
                entry.owner.len() == 16
                    && file_name(&entry.filename)
                    && entry.serial > 0
                    && entry.serial <= self.sequence
                    && !entry.gzip.is_empty()
                    && entry.gzip.len() <= MAX_COMPRESSED
                    && serials.insert(entry.serial)
                    && names.insert((
                        entry.owner.iter().copied().collect::<Vec<_>>(),
                        entry.filename.as_str(),
                    ))
            })
    }

    fn add(
        &mut self,
        owner: [u8; 16],
        filename: &str,
        gzip: &[u8],
        cap: usize,
        admission: Admission,
    ) -> Option<()> {
        if !file_name(filename) || gzip.is_empty() || gzip.len() > MAX_COMPRESSED || cap == 0 {
            return None;
        }
        // Table BEGIN removes the same filename first. Immediate export checks
        // the quota before replacing its filename. Publish either final image
        // only after the validated template and actual payment are admitted.
        if matches!(admission, Admission::Table) {
            self.entries
                .retain(|entry| !(entry.by(owner) && entry.filename == filename));
        }
        if self.entries.iter().filter(|entry| entry.by(owner)).count() >= cap {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.by(owner))
                .min_by_key(|(_, entry)| entry.serial)?
                .0;
            self.entries.remove(oldest);
        }
        self.entries
            .retain(|entry| !(entry.by(owner) && entry.filename == filename));
        self.sequence = self.sequence.checked_add(1)?;
        self.entries.push(Entry {
            owner: owner_bytes(owner),
            filename: filename.to_owned(),
            serial: self.sequence,
            gzip: ByteArray::new(gzip.iter().copied().map(u8::cast_signed).collect()),
        });
        Some(())
    }
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let error = |_| RegistrationError::InvalidDefinition;
    let api = saved_data::require().map_err(error)?;
    player_transactions::require_archive_transfers().map_err(error)?;
    let mut keys = Vec::with_capacity(SHARDS);
    for i in 0..SHARDS {
        keys.push(api.register(registry, &format!("schematic_files_{i}"))?);
    }
    KEYS.set(
        keys.try_into()
            .map_err(|_| RegistrationError::InvalidDefinition)?,
    )
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn locked<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    let _guard = SOURCE.try_lock().ok()?;
    f()
}

fn read(world: World<'_>, owner: [u8; 16]) -> Option<(Key, Option<Vec<u8>>, Shard)> {
    let key = KEYS.get()?[usize::from(owner[0]) % SHARDS];
    let raw = player_transactions::require_archive_transfers()
        .ok()?
        .read(world, key)?;
    let shard = match raw.as_deref() {
        Some(bytes) if bytes.len() <= MAX_SHARD_BYTES => fastnbt::from_bytes(bytes).ok()?,
        Some(_) => return None,
        None => Shard::default(),
    };
    shard.valid().then_some((key, raw, shard))
}

pub(super) struct Change {
    key: Key,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

impl Change {
    pub(super) fn edit(&self) -> ArchiveEdit<'_> {
        ArchiveEdit {
            key: self.key,
            expected: self.before.as_deref(),
            replacement: &self.after,
        }
    }
}

/// The supplied closure must publish this exact image with its actual payer.
/// No file-store edit is visible if the native hand/cell transaction refuses.
pub(super) fn publish(
    world: World<'_>,
    owner: [u8; 16],
    filename: &str,
    gzip: &[u8],
    cap: usize,
    admission: Admission,
    commit: impl FnOnce(ArchiveEdit<'_>) -> bool,
) -> Option<()> {
    locked(|| {
        let (key, before, mut shard) = read(world, owner)?;
        shard.add(owner, filename, gzip, cap, admission)?;
        let after = fastnbt::to_bytes(&shard).ok()?;
        if after.len() > MAX_SHARD_BYTES {
            return None;
        }
        let change = Change { key, before, after };
        commit(change.edit()).then_some(())
    })
}

pub(super) fn file_name(name: &str) -> bool {
    name.len() <= 100
        && !name.starts_with('.')
        && name
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.trim().is_empty() && ext.eq_ignore_ascii_case("nbt"))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
}

/// Match the existing local Quill filename normalization and exact chosen
/// collision suffix. Dialog text remains separate from the source filename.
pub(super) fn quill_file(label: &str, suffix: u32) -> Option<String> {
    if suffix >= 10_000 {
        return None;
    }
    let mut stem = String::new();
    let mut word_break = false;
    for c in label.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            stem.push(c);
            word_break = false;
        } else if !word_break {
            stem.push('_');
            word_break = true;
        }
    }
    if ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        stem.insert(0, '_');
    }
    let filename = if suffix == 0 {
        format!("{stem}.nbt")
    } else {
        format!("{stem}_{suffix}.nbt")
    };
    file_name(&filename).then_some(filename)
}

pub(super) fn owner_bytes(owner: [u8; 16]) -> ByteArray {
    ByteArray::new(owner.into_iter().map(u8::cast_signed).collect())
}

/// Called while SOURCE is pinned, only during initial physical printer load.
/// Legacy carried images are unchanged. A valid named but genuinely absent
/// source returns false (expired), never a cached-template fallback. Unknown
/// or malformed backing state returns None (refusal, no payer change).
pub(super) fn refresh(world: World<'_>, item: &mut Value) -> Option<bool> {
    fn compound(value: &mut Value) -> Option<&mut HashMap<String, Value>> {
        match value {
            Value::Compound(map) => Some(map),
            _ => None,
        }
    }
    let components = compound(compound(item)?.get_mut("components")?)?;
    let custom = compound(components.get_mut("minecraft:custom_data")?)?;
    let settings = compound(custom.get_mut(super::KEY)?)?;
    let (owner, filename) = match (settings.get(OWNER), settings.get(FILE)) {
        (None, None) => return Some(true),
        (Some(Value::ByteArray(owner)), Some(Value::String(filename))) if file_name(filename) => {
            let owner: [u8; 16] = owner
                .iter()
                .copied()
                .map(i8::cast_unsigned)
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
            (owner, filename.clone())
        }
        _ => return None,
    };
    let (_, _, shard) = read(world, owner)?;
    let Some(entry) = shard
        .entries
        .iter()
        .find(|entry| entry.by(owner) && entry.filename == filename)
    else {
        return Some(false);
    };
    let gzip: Vec<u8> = entry.gzip.iter().copied().map(i8::cast_unsigned).collect();
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(gzip.as_slice())
        .take(MAX_TEMPLATE as u64 + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > MAX_TEMPLATE {
        return None;
    }
    super::template::Template::read(&data)?;
    settings.insert(
        "Template".into(),
        Value::ByteArray(ByteArray::new(
            data.into_iter().map(u8::cast_signed).collect(),
        )),
    );
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_quota_keeps_owner_order_and_distinct_release_admission() {
        let mut shard = Shard::default();
        let a = [42; 16];
        let b = [43; 16];
        let put = |s: &mut Shard, owner, name, admission| {
            s.add(owner, name, &[1], 2, admission).unwrap();
        };
        put(&mut shard, a, "a.nbt", Admission::Immediate);
        put(&mut shard, a, "b.nbt", Admission::Immediate);
        put(&mut shard, b, "a.nbt", Admission::Immediate);
        put(&mut shard, a, "a.nbt", Admission::Table);
        assert!(
            shard
                .entries
                .iter()
                .any(|entry| entry.by(a) && entry.filename == "b.nbt")
        );
        put(&mut shard, a, "c.nbt", Admission::Table);
        assert!(
            !shard
                .entries
                .iter()
                .any(|entry| entry.by(a) && entry.filename == "b.nbt")
        );
        assert!(
            shard
                .entries
                .iter()
                .any(|entry| entry.by(b) && entry.filename == "a.nbt")
        );
        put(&mut shard, a, "c.nbt", Admission::Immediate);
        assert_eq!(shard.entries.iter().filter(|entry| entry.by(a)).count(), 1);
        assert!(shard.valid());
        let bytes = fastnbt::to_bytes(&shard).unwrap();
        assert!(fastnbt::from_bytes::<Shard>(&bytes).unwrap().valid());
    }

    #[test]
    fn names_are_logical_game_file_labels_not_paths() {
        assert_eq!(
            quill_file("My Schematic", 0).as_deref(),
            Some("my_schematic.nbt")
        );
        assert_eq!(
            quill_file("My Schematic", 2).as_deref(),
            Some("my_schematic_2.nbt")
        );
        assert_eq!(quill_file("CON", 0).as_deref(), Some("_con.nbt"));
        assert!(!file_name("../outside.nbt"));
        assert!(!file_name("dir/other.nbt"));
        assert!(!file_name(".hidden.nbt"));
    }
}
