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
    decode_previous_directory(&bytes)
}

fn decode_previous_directory(bytes: &[u8]) -> Option<u64> {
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

// The host can audit JSON and NBT for saved item stacks. Keep only the
// validated directories and exact retirement markers in this envelope.
// Live inventories must stay directly readable as NBT.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DirectoryRecord {
    lootr_metadata: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) enum Metadata {
    Manifest,
    PreviousManifest,
    LegacyMarker,
    BankMarker,
}

impl Metadata {
    fn accepts(self, bytes: &[u8]) -> bool {
        match self {
            Self::Manifest => Manifest::decode(bytes).is_some(),
            Self::PreviousManifest => decode_previous_directory(bytes).is_some(),
            Self::LegacyMarker => bytes == MIGRATED,
            Self::BankMarker => bytes == MIGRATED_SECTION,
        }
    }

    pub(super) fn encode(self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.accepts(bytes).then_some(())?;
        serde_json::to_vec(&DirectoryRecord {
            lootr_metadata: bytes.to_vec(),
        })
        .ok()
    }

    pub(super) fn read(self, bytes: Vec<u8>) -> Vec<u8> {
        // Preserve old saves and invalid records verbatim. A missing directory
        // permits initialization, an unreadable one must still block it.
        const MAX_RECORD: usize = 4 * (MANIFEST_PREFIX.len() + 93) + 32;
        if bytes.first() == Some(&b'{')
            && bytes.len() <= MAX_RECORD
            && let Ok(record) = serde_json::from_slice::<DirectoryRecord>(&bytes)
            && self.accepts(&record.lootr_metadata)
        {
            return record.lootr_metadata;
        }
        bytes
    }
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
mod metadata_tests {
    use super::*;

    #[test]
    fn only_known_directories_and_tombstones_are_rewritten() {
        let mut manifest = Manifest::default();
        manifest.required.insert(9);
        manifest.initialized.insert(9);
        manifest.compacted = true;
        manifest.stamp = Some(LegacyStamp::of(None));
        let mut previous = PREVIOUS_MANIFEST.to_vec();
        previous.extend([0; 25]);
        for (kind, old) in [
            (Metadata::Manifest, manifest.encode()),
            (Metadata::PreviousManifest, previous),
            (Metadata::LegacyMarker, MIGRATED.to_vec()),
            (Metadata::BankMarker, MIGRATED_SECTION.to_vec()),
        ] {
            let saved = kind.encode(&old).unwrap();
            assert!(serde_json::from_slice::<serde_json::Value>(&saved).is_ok());
            assert_eq!(kind.read(old.clone()), old);
            assert_eq!(kind.read(saved.clone()), old);
            assert!(kind.encode(&saved).is_none());
            assert!(kind.encode(&old[..old.len() - 1]).is_none());
        }
        let archive = fastnbt::to_bytes(&Archive::default()).unwrap();
        assert!(Metadata::LegacyMarker.encode(&archive).is_none());
        assert_eq!(Metadata::LegacyMarker.read(archive.clone()), archive);
        let bank = Metadata::BankMarker.encode(MIGRATED_SECTION).unwrap();
        assert_eq!(Metadata::LegacyMarker.read(bank.clone()), bank);
        manifest.initialized = Sections::default();
        assert!(Metadata::Manifest.encode(&manifest.encode()).is_none());
    }
}
