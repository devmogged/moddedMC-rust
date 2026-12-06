//! Save-global UUID sections. Each menu transaction writes one registered key.
use crate::state::{Archive, valid_id};
use serde::{Deserialize, Serialize};

pub const PREVIOUS_COUNT: usize = 64;
pub const COUNT: usize = 256;
const SHIFT: u32 = 56;
pub const MAX_ID: i64 = (1_i64 << SHIFT) - 1;
const VERSION: i32 = 3;
const MIGRATED: &[u8] = b"lootr:inventories/v2/migrated";
const MIGRATED_SECTION: &[u8] = b"lootr:inventories/v3/migrated";
const PREVIOUS_MANIFEST: &[u8] = b"lootr:inventories/v2/manifest\0";
const MANIFEST_PREFIX: &[u8] = b"lootr:inventories/v3/manifest\0";

/// Detect accidental replacement or corruption of the immutable legacy
/// source during partial migration. Older manifests lack this extension.
/// A zero length denotes an absent legacy key, never a valid NBT archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LegacyStamp {
    len: u64,
    crc: u32,
}

impl LegacyStamp {
    fn of(bytes: Option<&[u8]>) -> Self {
        let bytes = bytes.unwrap_or_default();
        Self {
            len: bytes.len() as u64,
            crc: crate::journal::checksum(bytes),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Sections([u64; 4]);

impl Sections {
    fn decode(payload: &mut &[u8]) -> Option<Self> {
        let mut words = [0; 4];
        for word in &mut words {
            *word = word_at(payload)?;
        }
        Some(Self(words))
    }

    fn encode(self, out: &mut Vec<u8>) {
        for word in self.0 {
            out.extend(word.to_be_bytes());
        }
    }

    fn contains(self, index: usize) -> bool {
        self.0[index / PREVIOUS_COUNT] & (1 << (index % PREVIOUS_COUNT)) != 0
    }

    fn insert(&mut self, index: usize) {
        self.0[index / PREVIOUS_COUNT] |= 1 << (index % PREVIOUS_COUNT);
    }

    fn contains_all(self, required: Self) -> bool {
        self.0
            .into_iter()
            .zip(required.0)
            .all(|(own, need)| own & need == need)
    }
}

fn word_at(payload: &mut &[u8]) -> Option<u64> {
    let (word, rest) = payload.split_at_checked(8)?;
    *payload = rest;
    Some(u64::from_be_bytes(word.try_into().ok()?))
}

/// A durable directory distinguishes untouched sections from lost initialized
/// sections. Writes are ordered section -> directory -> migration markers.
#[derive(Clone, Copy, Default)]
struct Manifest {
    required: Sections,
    initialized: Sections,
    previous: u64,
    legacy_high_water: i64,
    compacted: bool,
    stamp: Option<LegacyStamp>,
}

impl Manifest {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut payload = bytes.strip_prefix(MANIFEST_PREFIX)?;
        let required = Sections::decode(&mut payload)?;
        let initialized = Sections::decode(&mut payload)?;
        let previous = word_at(&mut payload)?;
        let legacy_high_water = i64::try_from(word_at(&mut payload)?).ok()?;
        if legacy_high_water > MAX_ID {
            return None;
        }
        let (compacted, extension) = payload.split_at_checked(1)?;
        let compacted = match compacted {
            [0] => false,
            [1] if initialized.contains_all(required) => true,
            _ => return None,
        };
        let stamp = if extension.is_empty() {
            None
        } else {
            let (len, crc) = extension.split_at_checked(8)?;
            let len = u64::from_be_bytes(len.try_into().ok()?);
            let crc = u32::from_be_bytes(crc.try_into().ok()?);
            if len > moddedmc_api::abi::MAX_SAVED_DATA_BYTES as u64
                || (len == 0 && (crc != 0 || (previous == 0 && legacy_high_water != 0)))
            {
                return None;
            }
            Some(LegacyStamp { len, crc })
        };
        Some(Self {
            required,
            initialized,
            previous,
            legacy_high_water,
            compacted,
            stamp,
        })
    }

    fn encode(self) -> Vec<u8> {
        let mut bytes = MANIFEST_PREFIX.to_vec();
        self.required.encode(&mut bytes);
        self.initialized.encode(&mut bytes);
        bytes.extend(self.previous.to_be_bytes());
        bytes.extend(self.legacy_high_water.to_be_bytes());
        bytes.push(u8::from(self.compacted));
        if let Some(stamp) = self.stamp {
            bytes.extend(stamp.len.to_be_bytes());
            bytes.extend(stamp.crc.to_be_bytes());
        }
        bytes
    }

    fn contains(self, index: usize) -> bool {
        self.initialized.contains(index)
    }

    fn requires_legacy(self, index: usize) -> bool {
        self.required.contains(index)
    }

    fn previous_bank(self, index: usize) -> bool {
        self.previous & (1 << (index % PREVIOUS_COUNT)) != 0
    }

    fn ready_to_compact(self) -> bool {
        self.initialized.contains_all(self.required)
    }

    fn bank_ready(self, store: &dyn Store, bank: usize) -> bool {
        (bank..COUNT).step_by(PREVIOUS_COUNT).all(|index| {
            !self.requires_legacy(index)
                || (self.contains(index) && self.read_shard(store, index).is_some())
        })
    }

    fn from_legacy(legacy: &Archive) -> Option<Self> {
        Self::from_sources(legacy, 0, [])
    }

    fn from_sources(
        legacy: &Archive,
        previous: u64,
        banks: impl IntoIterator<Item = Shard>,
    ) -> Option<Self> {
        let mut manifest = Self {
            previous,
            legacy_high_water: legacy.high_water(),
            ..Self::default()
        };
        for id in legacy.container_ids() {
            let index = shard_for(id)?;
            if !manifest.previous_bank(index) {
                manifest.required.insert(index);
            }
        }
        for old in banks {
            manifest.legacy_high_water = manifest.legacy_high_water.max(old.archive.high_water());
            for id in old.archive.container_ids() {
                manifest.required.insert(shard_for(id)?);
            }
            if !old.progression.is_empty() {
                manifest.required.insert(usize::try_from(old.index).ok()?);
            }
        }
        Some(manifest)
    }

    fn matches_legacy(self, bytes: Option<&[u8]>, legacy: &Archive) -> bool {
        self.stamp.map_or_else(
            || {
                Self::from_legacy(legacy).is_some_and(|expected| {
                    expected.required == self.required
                        && expected.legacy_high_water == self.legacy_high_water
                })
            },
            |expected| expected == LegacyStamp::of(bytes),
        )
    }

    fn read_shard(self, store: &dyn Store, index: usize) -> Option<Shard> {
        let shard = Shard::decode(index, &store.read(index)?)?;
        (shard.archive.high_water() >= self.legacy_high_water).then_some(shard)
    }
}

fn previous_directory(store: &dyn Store) -> Option<u64> {
    let Some(bytes) = store.previous_manifest() else {
        return Some(0);
    };
    let mut payload = bytes.strip_prefix(PREVIOUS_MANIFEST)?;
    let required = word_at(&mut payload)?;
    let initialized = word_at(&mut payload)?;
    let high_water = word_at(&mut payload)?;
    let (compacted, remainder) = payload.split_at_checked(1)?;
    if high_water > MAX_ID as u64
        || !matches!(compacted, [0] | [1])
        || (compacted == [1] && initialized & required != required)
        || !matches!(remainder.len(), 0 | 12)
    {
        return None;
    }
    Some(initialized)
}

pub fn shard_for(container: &str) -> Option<usize> {
    if !valid_id(container) {
        return None;
    }
    let prefix = usize::from(u8::from_str_radix(&container[..2], 16).ok()?);
    Some((prefix >> 2) + (prefix & 3) * PREVIOUS_COUNT)
}

pub(crate) fn section_prefix(index: usize) -> usize {
    (index % PREVIOUS_COUNT) * 4 + index / PREVIOUS_COUNT
}

pub fn menu_id(shard: usize, local: i64) -> Option<u64> {
    if shard >= COUNT || !(1..=MAX_ID).contains(&local) {
        return None;
    }
    Some(((shard as u64) << SHIFT) | local as u64)
}

pub fn split_menu(id: u64) -> Option<(usize, i64)> {
    let shard = (id >> SHIFT) as usize;
    let local = (id & MAX_ID as u64) as i64;
    menu_id(shard, local).map(|_| (shard, local))
}

#[derive(Deserialize, Serialize)]
pub struct Shard {
    version: i32,
    index: i32,
    pub archive: Archive,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub progression: std::collections::BTreeMap<String, crate::progression::Credit>,
}

impl Shard {
    pub(crate) fn new(index: usize, archive: Archive) -> Self {
        Self {
            version: VERSION,
            index: index as i32,
            archive,
            progression: std::collections::BTreeMap::new(),
        }
    }

    fn valid(&self, index: usize, version: i32) -> bool {
        index < COUNT
            && self.version == version
            && self.index == index as i32
            && self.archive.validate()
            && self
                .progression
                .iter()
                .all(|(player, credit)| valid_id(player) && credit.valid())
            && self.archive.fits_id_space(MAX_ID)
            && self.archive.all_containers_match(|id| {
                let section = shard_for(id);
                if version == VERSION {
                    section == Some(index)
                } else {
                    section.map(|section| section % PREVIOUS_COUNT) == Some(index)
                }
            })
    }

    pub fn decode(index: usize, bytes: &[u8]) -> Option<Self> {
        let shard: Self = fastnbt::from_bytes(bytes).ok()?;
        shard.valid(index, VERSION).then_some(shard)
    }

    fn decode_previous(index: usize, bytes: &[u8]) -> Option<Self> {
        let shard: Self = fastnbt::from_bytes(bytes).ok()?;
        shard.valid(index, 2).then_some(shard)
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

/// The storage contract deliberately uses only the existing saved-data ABI.
/// Runtime callers serialize the migration and all transactions under LOCK.
pub trait Store {
    fn legacy(&self) -> Option<Vec<u8>>;
    fn manifest(&self) -> Option<Vec<u8>>;
    fn write_manifest(&mut self, bytes: &[u8]) -> bool;
    fn read(&self, index: usize) -> Option<Vec<u8>>;
    fn write(&mut self, index: usize, bytes: &[u8]) -> bool;
    fn mark_migrated(&mut self, bytes: &[u8]) -> bool;
    fn previous_manifest(&self) -> Option<Vec<u8>> {
        None
    }
    fn read_previous(&self, _index: usize) -> Option<Vec<u8>> {
        None
    }
    fn retire_previous(&mut self, _index: usize, _bytes: &[u8]) -> bool {
        false
    }
}

pub(crate) fn previous_credits(
    store: &impl Store,
    owner: &str,
) -> Option<Vec<crate::progression::Credit>> {
    let previous = previous_directory(store)?;
    let mut credits = Vec::new();
    for index in (0..PREVIOUS_COUNT).filter(|i| previous & (1 << i) != 0) {
        let bytes = store.read_previous(index)?;
        if bytes.as_slice() == MIGRATED_SECTION {
            continue;
        }
        let shard = Shard::decode_previous(index, &bytes)?;
        credits.extend(shard.progression.get(owner).copied());
    }
    Some(credits)
}

/// Clear only published or legacy-bearing shards. The callback commits each
/// changed shard and retires its live views; a failure reports the number
/// already committed so a retry cannot silently claim global success.
pub(crate) fn clear_player(
    store: &mut impl Store,
    owner: [u8; 16],
    mut commit: impl FnMut(&mut dyn Store, usize, &[u8], &[crate::state::Site]) -> bool,
) -> Result<usize, usize> {
    // Initialize the directory if needed, including legacy-only saves. This
    // also checks that a missing directory is not hiding orphan shards.
    if store.manifest().is_none() && load_or_init(store, 0).is_none() {
        return Err(0);
    }
    let manifest = store
        .manifest()
        .and_then(|bytes| Manifest::decode(&bytes))
        .ok_or(0_usize)?;
    let mut cleared = 0;
    for index in 0..COUNT {
        if !manifest.contains(index) && !manifest.requires_legacy(index) {
            continue;
        }
        let Some(mut shard) = load_or_init(store, index) else {
            return Err(cleared);
        };
        let (count, sites) = shard.archive.clear_player_sites(owner);
        if count == 0 {
            continue;
        }
        let Some(bytes) = shard.encode() else {
            return Err(cleared);
        };
        if !commit(store, index, &bytes, &sites) {
            return Err(cleared);
        }
        cleared += count;
    }
    Ok(cleared)
}

/// Read only a published shard. A tick or live menu must never adopt an
/// orphan, or create a new archive after an initialization failure.
pub fn read_initialized(store: &impl Store, index: usize) -> Option<Shard> {
    if index >= COUNT {
        return None;
    }
    let manifest = Manifest::decode(&store.manifest()?)?;
    if !manifest.contains(index) {
        return None;
    }
    manifest.read_shard(store, index)
}

/// Native claims only exist in published shards. An absent uninitialized shard
/// is unclaimed; a corrupt directory or orphan must fail closed for viewers.
pub(crate) fn native_claimed(
    store: &impl Store,
    index: usize,
    container: &str,
    owner: [u8; 16],
) -> Option<bool> {
    if index >= COUNT || shard_for(container) != Some(index) {
        return None;
    }
    if let Some(bytes) = store.manifest() {
        let manifest = Manifest::decode(&bytes)?;
        if manifest.contains(index) {
            return Some(
                manifest
                    .read_shard(store, index)?
                    .archive
                    .has_owner_claim(container, owner),
            );
        }
        store.read(index).is_none().then_some(())?;
        if !manifest.requires_legacy(index) {
            return Some(false);
        }
    } else {
        store.read(index).is_none().then_some(())?;
    }
    let bank = index % PREVIOUS_COUNT;
    let previous = previous_directory(store)?;
    if previous & (1 << bank) != 0 {
        let bytes = store.read_previous(bank)?;
        return Some(
            Shard::decode_previous(bank, &bytes)?
                .archive
                .has_owner_claim(container, owner),
        );
    }
    match store.legacy() {
        Some(bytes) if bytes.as_slice() != MIGRATED => {
            Some(decode_legacy(&bytes)?.has_owner_claim(container, owner))
        }
        _ => Some(false),
    }
}

/// Existing initialized shards are authoritative, even when empty. A missing
/// shard is initialized from a valid legacy archive only before compaction.
/// Persist initialization before returning anything that could roll loot.
pub fn load_or_init(store: &mut impl Store, index: usize) -> Option<Shard> {
    if index >= COUNT {
        return None;
    }
    // The first directory write records which shards actually contain legacy
    // claims. Empty/unvisited shards need not keep a duplicate legacy blob alive.
    let mut initial_legacy = None;
    let mut manifest = match store.manifest() {
        Some(bytes) => Manifest::decode(&bytes)?,
        None => {
            // A shard cannot be written before the initial manifest. A missing
            // manifest beside any shard means recovery evidence is incomplete;
            // do not adopt it or initialize a new empty archive.
            if (0..COUNT).any(|i| store.read(i).is_some()) {
                return None;
            }
            let bytes = store.legacy();
            let previous = previous_directory(store)?;
            let mut sources = Vec::new();
            for bank in (0..PREVIOUS_COUNT).filter(|i| previous & (1 << i) != 0) {
                sources.push(Shard::decode_previous(bank, &store.read_previous(bank)?)?);
            }
            let legacy = match bytes.as_deref() {
                Some(bytes) if bytes != MIGRATED => decode_legacy(bytes)?,
                _ => Archive::default(),
            };
            let mut manifest = Manifest::from_sources(&legacy, previous, sources)?;
            let retained = bytes.as_deref().filter(|bytes| *bytes != MIGRATED);
            manifest.stamp = Some(LegacyStamp::of(retained));
            if !store.write_manifest(&manifest.encode()) {
                return None;
            }
            initial_legacy = Some(legacy);
            manifest
        }
    };
    // Pin an older manifest's source only when it actually needs the
    // legacy archive. It cannot retroactively authenticate historical bytes.
    // Persist the pin before adopting or creating an unpublished shard.
    if !manifest.contains(index)
        && manifest.requires_legacy(index)
        && !manifest.previous_bank(index)
        && initial_legacy.is_none()
    {
        let bytes = store.legacy()?;
        let legacy = decode_legacy(&bytes)?;
        if !manifest.matches_legacy(Some(&bytes), &legacy) {
            return None;
        }
        if manifest.stamp.is_none() {
            manifest.stamp = Some(LegacyStamp::of(Some(&bytes)));
            if !store.write_manifest(&manifest.encode()) {
                return None;
            }
        }
        initial_legacy = Some(legacy);
    }
    let expected_initial = |store: &dyn Store| -> Option<Shard> {
        if !manifest.requires_legacy(index) {
            return Some(Shard::new(
                index,
                Archive::empty_at(manifest.legacy_high_water),
            ));
        }
        let accepts = |id: &str| shard_for(id) == Some(index);
        let mut shard = if manifest.previous_bank(index) {
            let bank = index % PREVIOUS_COUNT;
            let old = Shard::decode_previous(bank, &store.read_previous(bank)?)?;
            let mut shard = Shard::new(index, old.archive.partition(accepts));
            if index == bank {
                shard.progression = old.progression;
            }
            shard
        } else {
            Shard::new(index, initial_legacy.as_ref()?.partition(accepts))
        };
        shard.archive.raise_high_water(manifest.legacy_high_water);
        Some(shard)
    };
    let shard = match store.read(index) {
        Some(bytes) => {
            let shard = Shard::decode(index, &bytes)?;
            if shard.archive.high_water() < manifest.legacy_high_water {
                return None;
            }
            // A shard written before a failed manifest update was never
            // exposed to a menu. Its normalized payload must match the
            // exact initial partition before adoption.
            if !manifest.contains(index) && shard.encode()? != expected_initial(store)?.encode()? {
                return None;
            }
            shard
        }
        None if manifest.contains(index) => return None,
        None => {
            let shard = expected_initial(store)?;
            if !store.write(index, &shard.encode()?) {
                return None;
            }
            shard
        }
    };
    // A failed directory write may leave an initialized but unused shard.
    // Retry the directory write before exposing any claim or new loot.
    let published = !manifest.contains(index);
    if published {
        manifest.initialized.insert(index);
        if !store.write_manifest(&manifest.encode()) {
            return None;
        }
    }
    // Release each previous bank once every section it supplies is published.
    // Holding every bank until the last visited section would duplicate most
    // of a large existing archive against the host's total save budget.
    let bank = index % PREVIOUS_COUNT;
    if published
        && !manifest.compacted
        && manifest.previous_bank(bank)
        && manifest.bank_ready(store, bank)
    {
        let _ = retire_bank(store, bank);
    }
    // Compact the old global source as soon as all inherited sections exist.
    if manifest.ready_to_compact()
        && !manifest.compacted
        && (0..COUNT)
            .filter(|&i| manifest.contains(i))
            .all(|i| manifest.read_shard(store, i).is_some())
        && retire_legacy(store, manifest)
        && (0..PREVIOUS_COUNT)
            .filter(|&bank| manifest.previous_bank(bank))
            .all(|bank| retire_bank(store, bank))
    {
        // A missing unrelated shard prevents retirement of the legacy backup,
        // not use of this healthy shard. Never regenerate an initialized shard.
        manifest.compacted = true;
        let _ = store.write_manifest(&manifest.encode());
    }
    Some(shard)
}

fn retire_bank(store: &mut impl Store, bank: usize) -> bool {
    store.read_previous(bank).is_some_and(|bytes| {
        bytes.as_slice() == MIGRATED_SECTION || store.retire_previous(bank, MIGRATED_SECTION)
    })
}

/// The marker may already be durable if the following manifest write failed.
/// Otherwise verify the old source before discarding it. Corruption in an
/// unrelated source does not prevent use of an already published shard.
fn retire_legacy(store: &mut impl Store, manifest: Manifest) -> bool {
    let bytes = store.legacy();
    if bytes.as_deref() == Some(MIGRATED) {
        return true;
    }
    let legacy = match bytes.as_deref() {
        Some(bytes) => match decode_legacy(bytes) {
            Some(legacy) => legacy,
            None => return false,
        },
        None => Archive::default(),
    };
    manifest.matches_legacy(bytes.as_deref(), &legacy) && store.mark_migrated(MIGRATED)
}

fn decode_legacy(bytes: &[u8]) -> Option<Archive> {
    if bytes == MIGRATED {
        return None;
    }
    let archive: Archive = fastnbt::from_bytes(bytes).ok()?;
    (archive.validate() && archive.fits_id_space(MAX_ID)).then_some(archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Clone, Default)]
    struct Memory {
        legacy: Option<Vec<u8>>,
        manifest: Option<Vec<u8>>,
        shards: HashMap<usize, Vec<u8>>,
        reject_write: bool,
        reject_manifest: bool,
        reject_marker: bool,
        previous_manifest: Option<Vec<u8>>,
        previous_sections: HashMap<usize, Vec<u8>>,
    }

    impl Store for Memory {
        fn previous_manifest(&self) -> Option<Vec<u8>> {
            self.previous_manifest.clone()
        }
        fn read_previous(&self, index: usize) -> Option<Vec<u8>> {
            self.previous_sections.get(&index).cloned()
        }
        fn retire_previous(&mut self, index: usize, bytes: &[u8]) -> bool {
            self.previous_sections.insert(index, bytes.to_vec());
            true
        }
        fn legacy(&self) -> Option<Vec<u8>> {
            self.legacy.clone()
        }
        fn manifest(&self) -> Option<Vec<u8>> {
            self.manifest.clone()
        }
        fn write_manifest(&mut self, bytes: &[u8]) -> bool {
            if self.reject_manifest {
                return false;
            }
            self.manifest = Some(bytes.to_vec());
            true
        }
        fn read(&self, index: usize) -> Option<Vec<u8>> {
            self.shards.get(&index).cloned()
        }
        fn write(&mut self, index: usize, bytes: &[u8]) -> bool {
            if self.reject_write {
                return false;
            }
            self.shards.insert(index, bytes.to_vec());
            true
        }
        fn mark_migrated(&mut self, bytes: &[u8]) -> bool {
            if self.reject_marker {
                return false;
            }
            self.legacy = Some(bytes.to_vec());
            true
        }
    }

    const A: &str = "00000000000000000000000000000001";
    const B: &str = "fc000000000000000000000000000001";

    #[test]
    fn native_frame_claim_visibility_survives_reload_and_missing_shards_fail_closed() {
        let mut store = Memory::default();
        let native = crate::state::NativeSite {
            uuid: A.into(),
            family: "frame".into(),
        };
        let container = native.container();
        let index = shard_for(&container).unwrap();
        assert_eq!(
            native_claimed(&store, index, &container, [1; 16]),
            Some(false)
        );
        let mut shard = load_or_init(&mut store, index).unwrap();
        let stack = fastnbt::to_bytes(&std::collections::HashMap::from([
            ("id", fastnbt::Value::String("minecraft:diamond".into())),
            ("count", fastnbt::Value::Int(1)),
        ]))
        .unwrap();
        let id = shard
            .archive
            .open_native(&native, [1; 16], MAX_ID, || Some(vec![Some(stack.clone())]))
            .unwrap();
        let record = shard.archive.get_mut(id, [1; 16]).unwrap();
        assert!(
            record
                .replace_if_matches([Some(&[9][..])].into_iter(), [None].into_iter())
                .is_none()
        );
        record
            .replace_if_matches([Some(stack.as_slice())].into_iter(), [None].into_iter())
            .unwrap();
        assert!(store.write(index, &shard.encode().unwrap()));
        assert_eq!(
            native_claimed(&store, index, &container, [1; 16]),
            Some(true)
        );
        assert_eq!(
            native_claimed(&store, index, &container, [2; 16]),
            Some(false)
        );
        let reloaded = read_initialized(&store, index).unwrap();
        assert_eq!(reloaded.archive.get(id, [1; 16]).unwrap().slots(), [None]);
        store.shards.remove(&index);
        assert_eq!(native_claimed(&store, index, &container, [1; 16]), None);
    }

    fn fixture() -> (Memory, i64, i64, i64) {
        let mut legacy = Archive::default();
        let a = legacy
            .open(A, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        let b = legacy
            .open(A, [2; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(vec![1, 2, 3]);
                Some(slots)
            })
            .unwrap();
        let c = legacy
            .open(B, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        legacy.get_mut(a, [1; 16]).unwrap().site = Some(crate::state::Site {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
        });
        // Serialize the actual v1 schema, not the current struct with its
        // additional binding field, to test serde backward compatibility.
        #[derive(Serialize)]
        struct Legacy<'a> {
            next_id: i64,
            records: &'a [crate::state::Record],
        }
        (
            Memory {
                legacy: Some(
                    fastnbt::to_bytes(&Legacy {
                        next_id: c,
                        records: &legacy.records,
                    })
                    .unwrap(),
                ),
                ..Memory::default()
            },
            a,
            b,
            c,
        )
    }

    #[test]
    fn administrative_clear_migrates_legacy_and_preserves_other_owners() {
        let (mut store, a, b, c) = fixture();
        let mut sites = Vec::new();
        assert_eq!(
            clear_player(&mut store, [1; 16], |store, index, bytes, changed| {
                sites.extend_from_slice(changed);
                store.write(index, bytes)
            }),
            Ok(2)
        );
        assert_eq!(sites.len(), 1);
        let first = read_initialized(&store, shard_for(A).unwrap()).unwrap();
        let last = read_initialized(&store, shard_for(B).unwrap()).unwrap();
        assert!(first.archive.get(a, [1; 16]).is_none());
        assert!(first.archive.get(b, [2; 16]).is_some());
        assert!(last.archive.get(c, [1; 16]).is_none());
        assert!(first.archive.site_available(A, &sites[0]));
        assert_eq!(store.shards.len(), 2);
        assert_eq!(
            clear_player(&mut store, [1; 16], |_, _, _, _| panic!("unchanged shard")),
            Ok(0)
        );
    }

    #[test]
    fn administrative_clear_reports_partial_commit_and_retries_only_remaining_claims() {
        let (mut store, a, b, c) = fixture();
        assert_eq!(
            clear_player(&mut store, [1; 16], |store, index, bytes, _| {
                index == shard_for(A).unwrap() && store.write(index, bytes)
            }),
            Err(1)
        );
        assert!(
            read_initialized(&store, shard_for(A).unwrap())
                .unwrap()
                .archive
                .get(a, [1; 16])
                .is_none()
        );
        assert!(
            read_initialized(&store, shard_for(B).unwrap())
                .unwrap()
                .archive
                .get(c, [1; 16])
                .is_some()
        );
        assert_eq!(
            clear_player(&mut store, [1; 16], |store, index, bytes, _| store
                .write(index, bytes)),
            Ok(1)
        );
        assert!(
            read_initialized(&store, shard_for(A).unwrap())
                .unwrap()
                .archive
                .get(b, [2; 16])
                .is_some()
        );
    }

    #[test]
    fn previous_bank_splits_into_independent_sections_without_reissuing_claims() {
        let alpha = format!("00{:030x}", 1);
        let beta = format!("01{:030x}", 1);
        let a = shard_for(&alpha).unwrap();
        let b = shard_for(&beta).unwrap();
        assert_eq!((a, b), (0, 64));

        let mut archive = Archive::default();
        let first = archive
            .open(&alpha, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        let second = archive
            .open(&beta, [2; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        let mut bank = Shard::new(0, archive);
        bank.version = 2;
        let mut directory = PREVIOUS_MANIFEST.to_vec();
        directory.extend(0_u64.to_be_bytes());
        directory.extend(1_u64.to_be_bytes());
        directory.extend(0_i64.to_be_bytes());
        directory.push(1);
        let mut store = Memory {
            legacy: Some(MIGRATED.to_vec()),
            previous_manifest: Some(directory),
            previous_sections: HashMap::from([(0, bank.encode().unwrap())]),
            ..Memory::default()
        };
        assert_eq!(native_claimed(&store, b, &beta, [2; 16]), Some(true));
        let alpha = load_or_init(&mut store, a).unwrap();
        assert!(alpha.archive.get(first, [1; 16]).is_some());
        assert!(alpha.archive.get(second, [2; 16]).is_none());
        assert_ne!(store.read_previous(0).as_deref(), Some(MIGRATED_SECTION));
        let mut restarted = store.clone();
        let mut beta_shard = load_or_init(&mut restarted, b).unwrap();
        assert!(beta_shard.archive.get(second, [2; 16]).is_some());
        assert_eq!(
            restarted.read_previous(0).as_deref(),
            Some(MIGRATED_SECTION)
        );
        let next = beta_shard
            .archive
            .open(&beta, [3; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        assert!(next > second);
        let mut missing = restarted;
        missing.shards.remove(&a);
        assert!(load_or_init(&mut missing, a).is_none());
    }

    #[test]
    fn routing_and_id_boundaries() {
        for i in 0..COUNT {
            let chest = format!("{:02x}{:030x}", section_prefix(i), 1);
            assert_eq!(shard_for(&chest), Some(i));
            for local in [1, MAX_ID] {
                assert_eq!(split_menu(menu_id(i, local).unwrap()), Some((i, local)));
            }
        }
        assert_eq!(menu_id(COUNT, 1), None);
        assert_eq!(menu_id(0, 0), None);
        assert_eq!(menu_id(0, MAX_ID + 1), None);
        assert_eq!(split_menu(u64::MAX), Some((COUNT - 1, MAX_ID)));
        assert_eq!(shard_for("invalid"), None);
    }

    #[test]
    fn legacy_claim_with_omitted_components_commits_after_migration_and_restart() {
        use crate::state::Site;
        use fastnbt::Value;

        // Actual v1 wrapper (no manifest, binding map or schedules): the
        // original item has no empty components tag, whereas the new native
        // menu always serializes one. They must compare as the same stack.
        #[derive(Serialize)]
        struct Legacy<'a> {
            next_id: i64,
            records: &'a [crate::state::Record],
        }
        let source = fastnbt::to_bytes(&HashMap::from([
            ("id".to_string(), Value::String("minecraft:diamond".into())),
            ("count".to_string(), Value::Int(7)),
        ]))
        .unwrap();
        let other = fastnbt::to_bytes(&HashMap::from([
            ("id".to_string(), Value::String("minecraft:emerald".into())),
            ("count".to_string(), Value::Int(5)),
        ]))
        .unwrap();
        let mut legacy = Archive::default();
        let alice = legacy
            .open(A, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(source);
                Some(slots)
            })
            .unwrap();
        let bob = legacy
            .open(A, [2; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[1] = Some(other.clone());
                Some(slots)
            })
            .unwrap();
        let site = Site {
            dimension: "minecraft:overworld".into(),
            position: [9, 66, -4],
        };
        legacy.get_mut(alice, [1; 16]).unwrap().site = Some(site.clone());
        legacy.get_mut(bob, [2; 16]).unwrap().site = Some(site.clone());
        let mut store = Memory {
            legacy: Some(
                fastnbt::to_bytes(&Legacy {
                    next_id: bob,
                    records: &legacy.records,
                })
                .unwrap(),
            ),
            ..Memory::default()
        };
        let mut shard = load_or_init(&mut store, 0).unwrap();
        let host_trial = fastnbt::to_bytes(&HashMap::from([
            ("id".to_string(), Value::String("minecraft:diamond".into())),
            ("count".to_string(), Value::Int(7)),
            ("components".to_string(), Value::Compound(HashMap::new())),
        ]))
        .unwrap();
        let mut before = shard.archive.get(alice, [1; 16]).unwrap().slots();
        before[0] = Some(host_trial);
        let claimed = shard.archive.get_mut(alice, [1; 16]).unwrap();
        assert!(
            claimed
                .check_slots(before.iter().map(Option::as_deref))
                .is_ok()
        );
        assert!(
            claimed
                .replace_if_matches(
                    before.iter().map(Option::as_deref),
                    std::iter::repeat_n(None, 27)
                )
                .is_some()
        );
        assert!(store.write(0, &shard.encode().unwrap()));

        // Recreate the store and reload the published v2 shard. The old v1
        // source must never reroll Alice or contaminate Bob's private claim.
        let mut restarted = store.clone();
        let mut recovered = load_or_init(&mut restarted, 0).unwrap();
        assert!(recovered.archive.get(alice, [1; 16]).unwrap().slots()[0].is_none());
        assert_eq!(
            recovered.archive.get(bob, [2; 16]).unwrap().slots()[1],
            Some(other)
        );
        assert_eq!(
            recovered
                .archive
                .open(A, [1; 16], 27, || panic!("rerolled migrated claim")),
            Some(alice)
        );
        assert!(!recovered.archive.site_available(
            A,
            &Site {
                position: [10, 66, -4],
                ..site
            }
        ));
        assert!(recovered.archive.high_water() >= bob);
    }

    #[test]
    fn lazy_migration_preserves_claims_and_high_water_mark() {
        let (mut store, a, b, c) = fixture();
        let mut first = load_or_init(&mut store, 0).unwrap();
        assert_eq!(
            first
                .archive
                .open(A, [1; 16], 27, || panic!("exhausted claim rerolled")),
            Some(a)
        );
        assert!(first.archive.get(a, [2; 16]).is_none());
        assert_eq!(
            first.archive.get(b, [2; 16]).unwrap().slots()[0],
            Some(vec![1, 2, 3])
        );
        assert!(first.archive.get(c, [1; 16]).is_none());
        let new = first
            .archive
            .open_bounded(A, [3; 16], 27, MAX_ID, || Some(vec![None; 27]))
            .unwrap();
        assert!(new > c);
        assert!(store.write(0, &first.encode().unwrap()));
        // Re-open from the persisted shard, not the old archive.
        let mut reopened = load_or_init(&mut store, 0).unwrap();
        assert_eq!(reopened.archive.refresh(A), 3);
        assert!(store.write(0, &reopened.encode().unwrap()));
        assert!(
            load_or_init(&mut store, 0)
                .unwrap()
                .archive
                .records
                .is_empty()
        );
        let mut empty = load_or_init(&mut store, 0).unwrap();
        assert!(!empty.archive.bind_site(
            A,
            &crate::state::Site {
                dimension: "minecraft:overworld".into(),
                position: [1, 2, 4],
            }
        ));
        assert!(
            load_or_init(&mut store, 63)
                .unwrap()
                .archive
                .get(c, [1; 16])
                .is_some()
        );
    }

    #[test]
    fn corrupt_or_failed_initialization_is_closed() {
        let (mut store, _, _, _) = fixture();
        store.reject_write = true;
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(store.shards.is_empty());
        store.reject_write = false;
        store.legacy = Some(vec![1, 2, 3]);
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(store.shards.is_empty());
        store.legacy = None;
        store.manifest = None;
        let first = load_or_init(&mut store, 0).unwrap().encode().unwrap();
        assert!(store.write(1, &first));
        assert!(load_or_init(&mut store, 1).is_none());
        assert!(store.write(0, &[1, 2, 3]));
        assert!(load_or_init(&mut store, 0).is_none());
    }

    #[test]
    fn completion_marker_prevents_legacy_fallback() {
        let (mut store, _, _, _) = fixture();
        let first = shard_for(A).unwrap();
        let last = shard_for(B).unwrap();
        assert!(load_or_init(&mut store, first).is_some());
        assert!(load_or_init(&mut store, COUNT - 1).is_some());
        assert_ne!(store.legacy.as_deref(), Some(MIGRATED));

        store.reject_marker = true;
        assert!(load_or_init(&mut store, last).is_some());
        assert_ne!(store.legacy.as_deref(), Some(MIGRATED));
        // Retry compaction without re-initializing an existing shard.
        store.reject_marker = false;
        assert!(load_or_init(&mut store, last).is_some());
        assert_eq!(store.legacy.as_deref(), Some(MIGRATED));
        assert!(
            load_or_init(&mut store, 17)
                .unwrap()
                .archive
                .records
                .is_empty()
        );
        store.shards.remove(&first);
        assert!(load_or_init(&mut store, first).is_none());
    }

    #[test]
    fn directory_failure_retries_and_lost_initialized_shard_fails_closed() {
        let (mut store, a, _, _) = fixture();
        assert!(load_or_init(&mut store, 1).is_some());
        store.reject_manifest = true;
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(store.shards.contains_key(&0));
        store.reject_manifest = false;
        let mut first = load_or_init(&mut store, 0).unwrap();
        assert_eq!(
            first.archive.open(A, [1; 16], 27, || panic!("reroll")),
            Some(a)
        );
        assert_eq!(first.archive.refresh(A), 2);
        assert!(store.write(0, &first.encode().unwrap()));
        store.shards.remove(&0);
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(load_or_init(&mut store, 63).is_some());
        assert_ne!(store.legacy.as_deref(), Some(MIGRATED));
        store.manifest = Some(vec![1, 2, 3]);
        assert!(load_or_init(&mut store, 63).is_none());
    }

    #[test]
    fn recovery_rejects_orphan_or_modified_unpublished_shard() {
        let (mut store, _, _, _) = fixture();
        assert!(load_or_init(&mut store, 1).is_some());
        store.reject_manifest = true;
        assert!(load_or_init(&mut store, 0).is_none());
        let mut orphan = Shard::decode(0, store.shards.get(&0).unwrap()).unwrap();
        orphan.archive.refresh(A);
        assert!(store.write(0, &orphan.encode().unwrap()));
        store.reject_manifest = false;
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(read_initialized(&store, 0).is_none());
        store.manifest = None;
        assert!(read_initialized(&store, 1).is_none());
        assert!(load_or_init(&mut store, 2).is_none());
        assert!(!store.shards.contains_key(&2));
    }

    #[test]
    fn legacy_source_replacement_with_same_mask_and_counter_is_refused() {
        let (mut store, a, _, c) = fixture();
        let original = store.legacy.clone().unwrap();
        assert!(load_or_init(&mut store, 0).is_some());
        let original_manifest = Manifest::decode(&store.manifest().unwrap()).unwrap();
        assert_eq!(
            original_manifest.stamp,
            Some(LegacyStamp::of(Some(&original)))
        );

        // A different but otherwise valid archive can keep both the required
        // mask and the allocation counter unchanged. It must not silently
        // replace the previously pinned migration source.
        let mut altered = decode_legacy(&original).unwrap();
        let mut slots: [Option<&[u8]>; 27] = [None; 27];
        slots[0] = Some(&[1, 2, 3]);
        altered
            .get_mut(c, [1; 16])
            .unwrap()
            .replace(slots.into_iter())
            .unwrap();
        let modified = fastnbt::to_bytes(&altered).unwrap();
        let structural = Manifest::from_legacy(&altered).unwrap();
        assert_eq!(structural.required, original_manifest.required);
        assert_eq!(
            structural.legacy_high_water,
            original_manifest.legacy_high_water
        );
        store.legacy = Some(modified);
        assert!(load_or_init(&mut store, 63).is_none());
        assert!(!store.shards.contains_key(&63));
        assert!(
            read_initialized(&store, 0)
                .unwrap()
                .archive
                .get(a, [1; 16])
                .is_some()
        );
        assert!(store.legacy.as_deref() != Some(MIGRATED));

        store.legacy = Some(original);
        assert!(load_or_init(&mut store, 63).is_some());
        assert_eq!(store.legacy.as_deref(), Some(MIGRATED));
    }

    #[test]
    fn old_manifest_is_readable_and_pin_write_failure_does_not_publish() {
        let (mut store, _, _, c) = fixture();
        let source = store.legacy.clone().unwrap();
        let old = Manifest::from_legacy(&decode_legacy(&source).unwrap()).unwrap();
        let old_bytes = old.encode();
        assert!(Manifest::decode(&old_bytes).unwrap().stamp.is_none());
        store.manifest = Some(old_bytes.clone());
        store.reject_manifest = true;
        assert!(load_or_init(&mut store, 63).is_none());
        assert_eq!(store.manifest.as_deref(), Some(old_bytes.as_slice()));
        assert!(store.shards.is_empty());
        store.reject_manifest = false;
        assert!(
            load_or_init(&mut store, 63)
                .unwrap()
                .archive
                .get(c, [1; 16])
                .is_some()
        );
        let pinned = Manifest::decode(&store.manifest().unwrap()).unwrap();
        assert_eq!(pinned.stamp, Some(LegacyStamp::of(Some(&source))));
        assert!(pinned.contains(63));
        // An older reader rejects the extension rather than falling back
        // to the old claims. The upgrade is intentionally one-way.
        assert_eq!(pinned.encode().len(), old_bytes.len() + 12);
    }

    #[test]
    fn initialized_shard_cannot_regress_below_legacy_counter() {
        let (mut store, _, _, c) = fixture();
        assert!(load_or_init(&mut store, 0).is_some());
        let original = store.shards.get(&0).unwrap().clone();
        let regressed = Shard::new(0, Archive::empty_at(c - 1)).encode().unwrap();
        assert!(Shard::decode(0, &regressed).is_some());
        store.shards.insert(0, regressed);
        assert!(read_initialized(&store, 0).is_none());
        assert!(load_or_init(&mut store, 0).is_none());
        assert!(load_or_init(&mut store, 63).is_some());
        assert_ne!(store.legacy.as_deref(), Some(MIGRATED));
        store.shards.insert(0, original);
        assert!(load_or_init(&mut store, 0).is_some());
        assert_eq!(store.legacy.as_deref(), Some(MIGRATED));
    }

    #[test]
    fn partial_compaction_never_discards_changed_legacy_source() {
        let (mut store, _, _, _) = fixture();
        let source = store.legacy.clone().unwrap();
        store.reject_marker = true;
        assert!(load_or_init(&mut store, 0).is_some());
        assert!(load_or_init(&mut store, 63).is_some());
        let changed = vec![1, 2, 3];
        store.legacy = Some(changed.clone());
        store.reject_marker = false;
        assert!(load_or_init(&mut store, 0).is_some());
        assert_eq!(store.legacy, Some(changed));
        assert!(
            !Manifest::decode(&store.manifest().unwrap())
                .unwrap()
                .compacted
        );
        store.legacy = Some(source);
        assert!(load_or_init(&mut store, 0).is_some());
        assert_eq!(store.legacy.as_deref(), Some(MIGRATED));
    }

    /// The host flushes one atomic file containing all saved-data keys.
    /// Model a crash after any accepted write in that file's history, rather
    /// than assuming each in-memory write was independently durable.
    struct PrefixHistory {
        current: Memory,
        prefixes: Vec<Memory>,
    }

    impl PrefixHistory {
        fn record(&mut self, written: bool) -> bool {
            if written {
                self.prefixes.push(self.current.clone());
            }
            written
        }
    }

    impl Store for PrefixHistory {
        fn legacy(&self) -> Option<Vec<u8>> {
            self.current.legacy()
        }
        fn manifest(&self) -> Option<Vec<u8>> {
            self.current.manifest()
        }
        fn write_manifest(&mut self, bytes: &[u8]) -> bool {
            let written = self.current.write_manifest(bytes);
            self.record(written)
        }
        fn read(&self, index: usize) -> Option<Vec<u8>> {
            self.current.read(index)
        }
        fn write(&mut self, index: usize, bytes: &[u8]) -> bool {
            let written = self.current.write(index, bytes);
            self.record(written)
        }
        fn mark_migrated(&mut self, bytes: &[u8]) -> bool {
            let written = self.current.mark_migrated(bytes);
            self.record(written)
        }
    }

    #[test]
    fn all_atomic_migration_prefixes_preserve_claims_and_compaction() {
        let (store, a, b, c) = fixture();
        let mut history = PrefixHistory {
            prefixes: vec![store.clone()],
            current: store,
        };
        let mut shard = load_or_init(&mut history, 0).unwrap();
        // Commit a consumed inventory while another legacy shard is still
        // unmigrated. Later recovery must not resurrect the old stack.
        let cut_before_consumption = history.prefixes.len();
        assert!(
            shard
                .archive
                .get_mut(b, [2; 16])
                .unwrap()
                .replace(std::iter::repeat_n(None, 27),)
                .is_some()
        );
        assert!(history.write(0, &shard.encode().unwrap()));
        assert!(load_or_init(&mut history, 63).is_some());
        assert!(load_or_init(&mut history, 17).is_some());
        assert_eq!(history.current.legacy.as_deref(), Some(MIGRATED));
        assert!(history.prefixes.len() > 8);

        for (cut, mut restored) in history.prefixes.into_iter().enumerate() {
            // Exercise the opposite migration order on recovery.
            assert_eq!(
                load_or_init(&mut restored, 63)
                    .unwrap()
                    .archive
                    .open(B, [1; 16], 27, || panic!("legacy claim rerolled"),),
                Some(c),
                "cut {cut}",
            );
            let mut shard = load_or_init(&mut restored, 0).unwrap();
            assert_eq!(
                shard
                    .archive
                    .open(A, [1; 16], 27, || panic!("empty claim rerolled")),
                Some(a)
            );
            assert_eq!(
                shard
                    .archive
                    .open(A, [2; 16], 27, || panic!("consumed claim rerolled")),
                Some(b)
            );
            let slots = shard.archive.get(b, [2; 16]).unwrap().slots();
            let expected = if cut < cut_before_consumption {
                Some(vec![1, 2, 3])
            } else {
                None
            };
            assert_eq!(slots[0], expected, "cut {cut}");
            assert!(slots[1..].iter().all(Option::is_none));
            assert!(!shard.archive.bind_site(
                A,
                &crate::state::Site {
                    dimension: "minecraft:overworld".into(),
                    position: [1, 2, 4],
                }
            ));
            assert!(
                shard
                    .archive
                    .open(A, [3; 16], 27, || Some(vec![None; 27]))
                    .unwrap()
                    > c
            );
            assert!(
                load_or_init(&mut restored, 17)
                    .unwrap()
                    .archive
                    .records
                    .is_empty()
            );
            assert_eq!(restored.legacy.as_deref(), Some(MIGRATED), "cut {cut}");
            assert!(read_initialized(&restored, 0).is_some());
            assert!(read_initialized(&restored, 63).is_some());
        }
    }

    #[test]
    fn per_shard_payload_scales_with_local_records_not_world_records() {
        let mut archive = Archive::default();
        for prefix in 0..COUNT {
            for owner in 0..8u8 {
                let chest = format!("{:02x}{:030x}", section_prefix(prefix), 1);
                archive
                    .open(&chest, [owner; 16], 27, || {
                        let mut slots = vec![None; 27];
                        slots[0] = Some(vec![42; 256]);
                        Some(slots)
                    })
                    .unwrap();
            }
        }
        let all_bytes = fastnbt::to_bytes(&archive).unwrap().len();
        let shard = Shard::new(17, archive.partition(|id| shard_for(id) == Some(17)));
        assert_eq!(shard.archive.records.len(), 8);
        let bytes = shard.encode().unwrap();
        assert!(bytes.len() * 32 < all_bytes);
        assert!(Shard::decode(17, &bytes).is_some());
        assert!(Shard::decode(18, &bytes).is_none());
    }
}
