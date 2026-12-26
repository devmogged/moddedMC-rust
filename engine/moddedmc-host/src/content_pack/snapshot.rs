//! Restart snapshot of the resource pack build. When nothing the build reads has changed, the
//! next boot reuses the stored overlay table and archive instead of rebuilding the pack.

use std::{
    collections::{BTreeSet, HashMap},
    fmt,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use rayon::prelude::*;
use sha2::{Digest, Sha256};
use tracing::{
    Dispatch, Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};

use super::{
    ASSET_ROOTS, BLOB_INDEX_PREFIX, BlockAssets, CatalogFiles, FluidAssets, ItemAssets,
    MANIFEST_PREFIX, OverlayModel, OverlaySelector, PoisonError, archive::Archive,
    blob_index_file_name, hex, manifest_file_name, write_atomic_file,
};
use crate::content_walls::WallSelector;

const PREFIX: &str = "resource-pack-snapshot-";
const MAGIC: &[u8; 8] = b"mmcpack5";
const MAX_SNAPSHOT: u64 = 256 * 1024 * 1024;

/// Borrowed view of a single block state overlay from [`OverlayTable`].
#[derive(Clone, Copy)]
pub struct OverlayModelRef<'a> {
    pub id: &'a str,
    pub orientation: [f32; 4],
    pub bounded: bool,
    pub rescaled: bool,
    pub fixed_context: bool,
    pub static_display: bool,
    pub selector: Option<OverlaySelector>,
    pub body: Option<StaticBodyRef<'a>>,
    pub position_tint: bool,
}

/// Borrowed view of an overlay's optional static body from [`OverlayTable`].
#[derive(Clone, Copy)]
pub struct StaticBodyRef<'a> {
    pub id: &'a str,
    pub orientation: [f32; 4],
    pub rescaled: bool,
}

#[derive(Clone, Copy)]
struct CompactOverlay {
    id: u32,
    flags: u16,
    orientation: u16,
    extra: u32,
}

#[derive(Clone, Copy)]
struct OverlayExtra {
    selector: u64,
    body_id: u32,
    body_orientation: u16,
}

/// Compact read-only table of block state overlays backed by a contiguous string arena,
/// deduplicated orientations, and sorted state IDs for binary search.
#[derive(Default)]
pub struct OverlayTable {
    strings: Box<str>,
    string_offsets: Box<[u32]>,
    orientations: Box<[[f32; 4]]>,
    states: Box<[u32]>,
    records: Box<[CompactOverlay]>,
    extras: Box<[OverlayExtra]>,
}

impl OverlayTable {
    pub fn from_map(display_models: &HashMap<u32, OverlayModel>) -> io::Result<Self> {
        let mut sorted: Vec<_> = display_models.iter().collect();
        sorted.sort_unstable_by_key(|(state, _)| **state);

        let mut strings = String::new();
        let mut string_offsets = vec![0u32];
        let mut string_index = HashMap::<&str, u32>::new();
        let mut orientations = Vec::<[f32; 4]>::new();
        let mut states = Vec::with_capacity(sorted.len());
        let mut records = Vec::with_capacity(sorted.len());
        let mut extras = Vec::<OverlayExtra>::new();

        for (&state, model) in sorted {
            let mut flags = 0u16;
            for (set, flag) in [
                (model.bounded, BOUNDED),
                (model.rescaled, RESCALED),
                (model.fixed_context, FIXED_CONTEXT),
                (model.static_display, STATIC_DISPLAY),
                (model.position_tint, POSITION_TINT),
                (model.body.is_some(), BODY),
                (
                    model.body.as_ref().is_some_and(|body| body.rescaled),
                    BODY_RESCALED,
                ),
            ] {
                if set {
                    flags |= flag;
                }
            }
            let selector = match model.selector {
                Some(OverlaySelector::Wall(wall)) => {
                    flags |= WALL;
                    u64::from(wall.to_bits())
                }
                Some(OverlaySelector::Multipart(bits)) => {
                    flags |= MULTIPART;
                    bits
                }
                None => 0,
            };
            let id = intern_arena(
                &mut strings,
                &mut string_offsets,
                &mut string_index,
                &model.id,
            )?;
            let orientation = intern_orientation(&mut orientations, model.orientation)
                .ok_or_else(|| io::Error::other("too many distinct overlay orientations"))?;
            let extra = if flags & (WALL | MULTIPART | BODY) != 0 {
                let body = model.body.as_ref();
                let body_id = match body {
                    Some(body) => intern_arena(
                        &mut strings,
                        &mut string_offsets,
                        &mut string_index,
                        &body.id,
                    )?,
                    None => 0,
                };
                let body_orientation = intern_orientation(
                    &mut orientations,
                    body.map_or([0.0; 4], |body| body.orientation),
                )
                .ok_or_else(|| io::Error::other("too many distinct overlay orientations"))?;
                let idx = u32::try_from(extras.len()).map_err(io::Error::other)?;
                extras.push(OverlayExtra {
                    selector,
                    body_id,
                    body_orientation,
                });
                idx
            } else {
                u32::MAX
            };
            states.push(state);
            records.push(CompactOverlay {
                id,
                flags,
                orientation,
                extra,
            });
        }

        Ok(Self {
            strings: strings.into_boxed_str(),
            string_offsets: string_offsets.into_boxed_slice(),
            orientations: orientations.into_boxed_slice(),
            states: states.into_boxed_slice(),
            records: records.into_boxed_slice(),
            extras: extras.into_boxed_slice(),
        })
    }

    pub fn contains_key(&self, state: u32) -> bool {
        self.states.binary_search(&state).is_ok()
    }

    pub fn get(&self, state: u32) -> Option<OverlayModelRef<'_>> {
        let idx = self.states.binary_search(&state).ok()?;
        let rec = self.records[idx];
        let extra = (rec.extra != u32::MAX).then(|| self.extras[rec.extra as usize]);
        let selector = if rec.flags & WALL != 0 {
            extra
                .and_then(|e| {
                    u16::try_from(e.selector)
                        .ok()
                        .and_then(WallSelector::from_bits)
                })
                .map(OverlaySelector::Wall)
        } else if rec.flags & MULTIPART != 0 {
            extra.map(|e| OverlaySelector::Multipart(e.selector))
        } else {
            None
        };
        let body = if rec.flags & BODY != 0 {
            extra.map(|e| StaticBodyRef {
                id: self.string(e.body_id),
                orientation: self.orientations[usize::from(e.body_orientation)],
                rescaled: rec.flags & BODY_RESCALED != 0,
            })
        } else {
            None
        };
        Some(OverlayModelRef {
            id: self.string(rec.id),
            orientation: self.orientations[usize::from(rec.orientation)],
            bounded: rec.flags & BOUNDED != 0,
            rescaled: rec.flags & RESCALED != 0,
            fixed_context: rec.flags & FIXED_CONTEXT != 0,
            static_display: rec.flags & STATIC_DISPLAY != 0,
            selector,
            body,
            position_tint: rec.flags & POSITION_TINT != 0,
        })
    }

    fn string(&self, index: u32) -> &str {
        let i = index as usize;
        let start = self.string_offsets[i] as usize;
        let end = self.string_offsets[i + 1] as usize;
        &self.strings[start..end]
    }
}

fn intern_arena<'a>(
    strings: &mut String,
    offsets: &mut Vec<u32>,
    indexes: &mut HashMap<&'a str, u32>,
    text: &'a str,
) -> io::Result<u32> {
    if let Some(&index) = indexes.get(text) {
        return Ok(index);
    }
    let index = u32::try_from(offsets.len() - 1).map_err(io::Error::other)?;
    strings.push_str(text);
    offsets.push(u32::try_from(strings.len()).map_err(io::Error::other)?);
    indexes.insert(text, index);
    Ok(index)
}

fn intern_orientation(orientations: &mut Vec<[f32; 4]>, orientation: [f32; 4]) -> Option<u16> {
    let bits = orientation.map(f32::to_bits);
    if let Some(pos) = orientations
        .iter()
        .position(|existing| existing.map(f32::to_bits) == bits)
    {
        return u16::try_from(pos).ok();
    }
    let idx = u16::try_from(orientations.len()).ok()?;
    orientations.push(orientation);
    Some(idx)
}

/// What a pack build produced besides the archive bytes.
pub(super) struct Restored {
    pub archive: Archive,
    pub display_models: Arc<OverlayTable>,
    pub visibility_tags: BTreeSet<String>,
    pub catalog: Option<CatalogFiles>,
    pub warnings: Vec<String>,
}

struct DigestWriter(Sha256);

impl fmt::Write for DigestWriter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.update(text.as_bytes());
        Ok(())
    }
}

/// Digest of everything the pack build reads. The content descriptors are hashed through their
/// `Debug` output so a new field is covered without touching this function. Other mod registries
/// the build queries directly are covered by the executable, the `mods` and `config` listings,
/// and asset roots, which are named after the hash of the mod they were extracted from.
pub(super) fn key(
    blocks: &[BlockAssets],
    items: &[ItemAssets],
    fluids: &[FluidAssets<'_>],
    named_actors: &BTreeSet<String>,
) -> String {
    use fmt::Write as _;
    let mut digest = DigestWriter(Sha256::new());
    digest.0.update(MAGIC);
    // The snapshot binary format is unchanged, but pre-notice client packs must rebuild.
    digest.0.update(b"client-package-notices-v1");
    hash_named_actor_kinds(&mut digest, named_actors);
    // The full pack has about 244k states, so chunks are hashed in parallel directly into a
    // reusable byte buffer via `Hash` instead of formatting every descriptor with `fmt::Debug`.
    let block_chunks = hash_chunk_digests(blocks);
    let item_chunks = hash_chunk_digests(items);
    let fluid_chunks = hash_chunk_digests(fluids);
    let _ = writeln!(digest, "{} {} {}", blocks.len(), items.len(), fluids.len());
    for entry in block_chunks.iter().chain(&item_chunks).chain(&fluid_chunks) {
        digest.0.update(entry);
    }
    if let Ok(exe) = std::env::current_exe() {
        identity(&mut digest, &exe);
    }
    let roots = ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .all
        .clone();
    for root in &roots {
        match root {
            super::AssetRoot::Dir(dir) => {
                let _ = writeln!(digest, "root {}", dir.display());
                let addressed = dir
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == ".cache");
                if !addressed {
                    tree(&mut digest, dir);
                }
            }
            super::AssetRoot::Mmc(archive) => {
                let _ = writeln!(digest, "root-mmc {}", archive.key);
            }
        }
    }
    let mut variables: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| is_pack_env_var(&name.to_string_lossy()))
        .collect();
    variables.sort();
    for (name, value) in &variables {
        let _ = writeln!(digest, "env {}={}", name.display(), value.display());
    }
    if let Some(jars) = std::env::var_os("MODDEDMC_ASSET_JARS") {
        for jar in std::env::split_paths(&jars) {
            identity(&mut digest, &jar);
        }
    }
    // `open_jar` looks for asset jars in every `cache` folder above the working directory.
    if let Ok(dir) = std::env::current_dir() {
        for cache in dir.ancestors().map(|parent| parent.join("cache")) {
            for jar in sorted_entries(&cache) {
                if jar
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
                {
                    identity(&mut digest, &jar);
                }
            }
        }
    }
    for entry in sorted_entries(Path::new("mods")) {
        if entry.is_file() {
            identity(&mut digest, &entry);
        }
    }
    tree(&mut digest, Path::new("config"));
    hex(&digest.0.finalize())
}

// Capture the exact same committed names used by the builder, even if
// registration conditionally changes with otherwise identical package inputs.
// Older snapshots did not include nonliving named actor models at all.
fn hash_named_actor_kinds(digest: &mut DigestWriter, kinds: &BTreeSet<String>) {
    digest.0.update(b"registered-named-actor-models-v1");
    digest.0.update((kinds.len() as u64).to_le_bytes());
    for kind in kinds {
        digest.0.update((kind.len() as u64).to_le_bytes());
        digest.0.update(kind.as_bytes());
    }
}

#[test]
fn named_actor_snapshot_identity_is_order_independent_and_framed() {
    fn hash(names: &[&str]) -> [u8; 32] {
        let kinds = names.iter().map(|name| (*name).to_owned()).collect();
        let mut digest = DigestWriter(Sha256::new());
        hash_named_actor_kinds(&mut digest, &kinds);
        digest.0.finalize().into()
    }
    assert_ne!(hash(&[]), hash(&["neutral:marker"]));
    assert_ne!(hash(&["neutral:marker"]), hash(&["neutral:legacy"]));
    assert_eq!(
        hash(&["neutral:marker", "neutral:legacy"]),
        hash(&["neutral:legacy", "neutral:marker"])
    );
    assert_ne!(hash(&["a:bc", "d:e"]), hash(&["a:b", "cd:e"]));
}

fn is_pack_env_var(name: &str) -> bool {
    if !name.starts_with("MODDEDMC_") {
        return false;
    }
    !matches!(
        name,
        "MODDEDMC_PACK_BIND"
            | "MODDEDMC_PACK_URL"
            | "MODDEDMC_PACK_PORT"
            | "MODDEDMC_TICK_STATS"
            | "MODDEDMC_ALLOC_STATS"
            | "MODDEDMC_HOST_STATS"
            | "MODDEDMC_LOG"
    ) && !name.starts_with("MODDEDMC_BOT_")
        && !name.starts_with("MODDEDMC_HARNESS_")
}

struct BufHasher<'a>(&'a mut Vec<u8>);

impl std::hash::Hasher for BufHasher<'_> {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

fn hash_chunk_digests<T: std::hash::Hash + Sync>(values: &[T]) -> Vec<[u8; 32]> {
    values
        .par_chunks(32)
        .map_init(
            || Vec::with_capacity(4096),
            |buf, chunk| {
                let mut sha = Sha256::new();
                for value in chunk {
                    buf.clear();
                    value.hash(&mut BufHasher(buf));
                    sha.update((buf.len() as u64).to_le_bytes());
                    sha.update(buf.as_slice());
                }
                sha.finalize().into()
            },
        )
        .collect()
}

fn identity(digest: &mut DigestWriter, path: &Path) {
    use fmt::Write as _;
    let (len, modified) = fs::metadata(path).map_or((None, None), |meta| {
        (Some(meta.len()), meta.modified().ok())
    });
    let _ = writeln!(digest, "file {} {len:?} {modified:?}", path.display());
}

fn tree(digest: &mut DigestWriter, directory: &Path) {
    for entry in sorted_entries(directory) {
        if entry.is_dir() {
            tree(digest, &entry);
        } else {
            identity(digest, &entry);
        }
    }
}

fn sorted_entries(directory: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

/// Runs `build` and returns the warnings it logged, which still reach the server log.
pub(super) fn record_warnings<T>(build: impl FnOnce() -> T) -> (T, Vec<String>) {
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let recorder = Recorder {
        inner: tracing::dispatcher::get_default(Dispatch::clone),
        warnings: warnings.clone(),
    };
    let result = tracing::dispatcher::with_default(&Dispatch::new(recorder), build);
    let warnings = std::mem::take(&mut *warnings.lock().unwrap_or_else(PoisonError::into_inner));
    (result, warnings)
}

/// Forwards everything to the current subscriber and keeps the text of each warning.
struct Recorder {
    inner: Dispatch,
    warnings: Arc<Mutex<Vec<String>>>,
}

struct Message<'a>(&'a mut String);

impl Visit for Message<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        use fmt::Write as _;
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        } else {
            self.record_debug(field, &value);
        }
    }
}

impl Subscriber for Recorder {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        self.inner.register_callsite(metadata)
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.inner.enabled(metadata)
    }

    fn new_span(&self, span: &span::Attributes<'_>) -> span::Id {
        self.inner.new_span(span)
    }

    fn record(&self, span: &span::Id, values: &span::Record<'_>) {
        self.inner.record(span, values);
    }

    fn record_follows_from(&self, span: &span::Id, follows: &span::Id) {
        self.inner.record_follows_from(span, follows);
    }

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() == Level::WARN {
            let mut text = String::new();
            event.record(&mut Message(&mut text));
            self.warnings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(text);
        }
        self.inner.event(event);
    }

    fn enter(&self, span: &span::Id) {
        self.inner.enter(span);
    }

    fn exit(&self, span: &span::Id) {
        self.inner.exit(span);
    }

    fn clone_span(&self, id: &span::Id) -> span::Id {
        self.inner.clone_span(id)
    }

    fn try_close(&self, id: span::Id) -> bool {
        self.inner.try_close(id)
    }
}

/// The stored build for `key`, if its archive is still intact.
pub(super) fn load(cache: &Path, key: &str) -> Option<Restored> {
    let file = File::open(cache.join(file_name(key))).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_SNAPSHOT).read_to_end(&mut bytes).ok()?;
    let mut input = Input(bytes.strip_prefix(MAGIC)?);
    let archive: Archive = serde_json::from_slice(input.bytes()?).ok()?;
    let visibility_tags = serde_json::from_slice(input.bytes()?).ok()?;
    let intact = || archive.is_intact(cache).then_some(());
    let (intact, decoded) = rayon::join(intact, || decode(input, cache));
    intact?;
    let Decoded {
        display_models,
        catalog,
        warnings,
    } = decoded?;
    Some(Restored {
        archive,
        display_models,
        visibility_tags,
        catalog,
        warnings,
    })
}

/// Stores the build for `key` and removes snapshots of older inputs.
pub(super) fn save(
    cache: &Path,
    key: &str,
    archive: &Archive,
    display_models: &OverlayTable,
    visibility_tags: &BTreeSet<String>,
    catalog: Option<&CatalogFiles>,
    warnings: &[String],
) {
    let name = file_name(key);
    let write = || -> io::Result<()> {
        let bytes = encode(archive, display_models, visibility_tags, catalog, warnings)?;
        write_atomic_file(cache, &cache.join(&name), &bytes)
    };
    if let Err(error) = write() {
        tracing::warn!("moddedmc: cannot save resource pack snapshot: {error}");
        return;
    }
    let keep_manifest = catalog.map(|c| manifest_file_name(&c.manifest_hash));
    let keep_blobs = catalog.map(|c| blob_index_file_name(&c.manifest_hash));
    for entry in sorted_entries(cache) {
        let stale = entry
            .file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| {
                (file.starts_with(PREFIX) && file != name)
                    || (file.starts_with(MANIFEST_PREFIX) && keep_manifest.as_deref() != Some(file))
                    || (file.starts_with(BLOB_INDEX_PREFIX) && keep_blobs.as_deref() != Some(file))
            });
        if stale {
            let _ = fs::remove_file(entry);
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn long_windows_snapshot_saves_and_restores_while_zip_fits() -> io::Result<()> {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    fs::create_dir_all(&target)?;
    let scratch = tempfile::tempdir_in(target)?;
    let parent = fs::canonicalize(scratch.path())?;
    // Set realistic depth: the archive fits in ordinary Win32 path length,
    // while the longer hashed snapshot name does not.
    let ordinary = parent
        .to_str()
        .and_then(|path| path.strip_prefix(r"\\?\"))
        .ok_or_else(|| io::Error::other("expected a local verbatim Windows path"))?;
    let path_length = ordinary.encode_utf16().count();
    let pad = 194usize
        .checked_sub(path_length)
        .filter(|&n| n > 0)
        .ok_or_else(|| io::Error::other("snapshot test parent is too long"))?;
    let cache = Path::new(ordinary).join("s".repeat(pad));
    fs::create_dir_all(&cache)?;
    let (archive, _) = Archive::prepare(&super::Pack::default(), &cache)?;
    let first = key(&[], &[], &[], &BTreeSet::new());
    let second = hex(&[9; 32]);
    let length = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .encode_utf16()
            .count()
    };
    assert!(length(&archive.path(&cache)) < 260);
    assert!(length(&cache.join(file_name(&first))) > 260);
    let overlays = OverlayTable::from_map(&HashMap::from([(
        10,
        OverlayModel {
            id: super::ModelId::from("test:block/snapshot"),
            orientation: [0.0, 0.0, 0.0, 1.0],
            bounded: true,
            rescaled: false,
            fixed_context: true,
            static_display: false,
            selector: None,
            body: None,
            position_tint: false,
        },
    )]))?;
    let tags = BTreeSet::from(["test:kept".to_owned()]);
    save(&cache, &first, &archive, &overlays, &tags, None, &[]);
    assert!(fs::read(cache.join(file_name(&first)))?.starts_with(MAGIC));
    let restored = load(&cache, &first).ok_or_else(|| io::Error::other("missing snapshot"))?;
    assert_eq!(restored.visibility_tags, tags);
    assert!(restored.display_models.get(10).is_some());
    save(&cache, &second, &archive, &overlays, &tags, None, &[]);
    assert!(load(&cache, &second).is_some());
    assert!(!cache.join(file_name(&first)).exists());
    assert!(archive.is_intact(&cache));
    Ok(())
}

fn file_name(key: &str) -> String {
    format!("{PREFIX}{key}.bin")
}

const BOUNDED: u16 = 1;
const RESCALED: u16 = 1 << 1;
const STATIC_DISPLAY: u16 = 1 << 2;
const POSITION_TINT: u16 = 1 << 3;
const WALL: u16 = 1 << 4;
const MULTIPART: u16 = 1 << 5;
const BODY: u16 = 1 << 6;
const BODY_RESCALED: u16 = 1 << 7;
const FIXED_CONTEXT: u16 = 1 << 8;

/// Layout (`mmcpack5`): magic, archive index JSON, visibility tag IDs, disk-backed catalog
/// metadata (49 bytes when present), warnings, then the compact [`OverlayTable`] arrays written
/// directly (single UTF-8 string arena, string offsets, deduplicated orientations, sparse extras,
/// and 12-byte state records).
fn encode(
    archive: &Archive,
    display_models: &OverlayTable,
    visibility_tags: &BTreeSet<String>,
    catalog: Option<&CatalogFiles>,
    warnings: &[String],
) -> io::Result<Vec<u8>> {
    let mut out = MAGIC.to_vec();
    put_bytes(&mut out, &serde_json::to_vec(archive)?)?;
    put_bytes(&mut out, &serde_json::to_vec(visibility_tags)?)?;
    match catalog {
        Some(catalog) => {
            out.push(1);
            out.extend_from_slice(&catalog.manifest_hash);
            out.extend_from_slice(&catalog.manifest_size.to_le_bytes());
            out.extend_from_slice(&catalog.blob_index_size.to_le_bytes());
        }
        None => out.push(0),
    }
    put_len(&mut out, warnings.len())?;
    for warning in warnings {
        put_bytes(&mut out, warning.as_bytes())?;
    }
    put_bytes(&mut out, display_models.strings.as_bytes())?;
    put_len(&mut out, display_models.string_offsets.len())?;
    out.reserve(display_models.string_offsets.len() * 4);
    for &offset in &display_models.string_offsets {
        out.extend_from_slice(&offset.to_le_bytes());
    }
    put_len(&mut out, display_models.orientations.len())?;
    out.reserve(display_models.orientations.len() * 16);
    for &orientation in &display_models.orientations {
        put_orientation(&mut out, orientation);
    }
    put_len(&mut out, display_models.extras.len())?;
    out.reserve(display_models.extras.len() * EXTRA_RECORD);
    for &extra in &display_models.extras {
        out.extend_from_slice(&extra.selector.to_le_bytes());
        out.extend_from_slice(&extra.body_id.to_le_bytes());
        out.extend_from_slice(&extra.body_orientation.to_le_bytes());
    }
    put_len(&mut out, display_models.states.len())?;
    out.reserve(display_models.states.len() * STATE_RECORD);
    for (&state, &rec) in display_models.states.iter().zip(&display_models.records) {
        out.extend_from_slice(&state.to_le_bytes());
        out.extend_from_slice(&rec.id.to_le_bytes());
        out.extend_from_slice(&rec.flags.to_le_bytes());
        out.extend_from_slice(&rec.orientation.to_le_bytes());
    }
    Ok(out)
}

const EXTRA_RECORD: usize = 8 + 4 + 2;
const STATE_RECORD: usize = 4 + 4 + 2 + 2;

struct Decoded {
    display_models: Arc<OverlayTable>,
    catalog: Option<CatalogFiles>,
    warnings: Vec<String>,
}

/// Decodes what follows the archive index directly into a compact [`OverlayTable`].
fn decode(mut input: Input<'_>, cache: &Path) -> Option<Decoded> {
    let catalog = match input.take(1)?[0] {
        0 => None,
        1 => Some(decode_catalog_entry(&mut input, cache)?),
        _ => return None,
    };
    let warnings = (0..input.len(4)?)
        .map(|_| String::from_utf8(input.bytes()?.to_vec()).ok())
        .collect::<Option<Vec<_>>>()?;
    let display_models = Arc::new(decode_overlay_table(&mut input)?);
    input.0.is_empty().then_some(Decoded {
        display_models,
        catalog,
        warnings,
    })
}

fn decode_catalog_entry(input: &mut Input<'_>, cache: &Path) -> Option<CatalogFiles> {
    let manifest_hash: [u8; 32] = input.take(32)?.try_into().ok()?;
    let manifest_size = input.u64()?;
    let blob_index_size = input.u64()?;
    let manifest_path = cache.join(manifest_file_name(&manifest_hash));
    let blob_index_path = cache.join(blob_index_file_name(&manifest_hash));
    if fs::metadata(&manifest_path).ok()?.len() != manifest_size
        || fs::metadata(&blob_index_path).ok()?.len() != blob_index_size
    {
        return None;
    }
    Some(CatalogFiles {
        manifest_hash,
        manifest_size,
        manifest_path,
        blob_index_path,
        blob_index_size,
    })
}

fn decode_overlay_table(input: &mut Input<'_>) -> Option<OverlayTable> {
    let strings = std::str::from_utf8(input.bytes()?).ok()?.to_owned();
    let offset_count = input.len(4)?;
    if offset_count == 0 {
        return None;
    }
    let mut string_offsets = Vec::with_capacity(offset_count);
    let mut prev_offset = 0u32;
    for i in 0..offset_count {
        let offset = input.u32()?;
        if (i == 0 && offset != 0)
            || offset < prev_offset
            || (offset as usize) > strings.len()
            || !strings.is_char_boundary(offset as usize)
        {
            return None;
        }
        prev_offset = offset;
        string_offsets.push(offset);
    }
    if prev_offset as usize != strings.len() {
        return None;
    }
    let string_count = offset_count - 1;

    let orientation_count = input.len(16)?;
    let mut orientations = Vec::with_capacity(orientation_count);
    for _ in 0..orientation_count {
        orientations.push(input.orientation()?);
    }

    let extra_count = input.len(EXTRA_RECORD)?;
    let mut extras = Vec::with_capacity(extra_count);
    for _ in 0..extra_count {
        let selector = input.u64()?;
        let body_id = input.u32()?;
        let body_orientation = input.u16()?;
        if usize::from(body_orientation) >= orientation_count {
            return None;
        }
        extras.push(OverlayExtra {
            selector,
            body_id,
            body_orientation,
        });
    }

    let count = input.len(STATE_RECORD)?;
    let mut states = Vec::with_capacity(count);
    let mut records = Vec::with_capacity(count);
    let mut next_extra = 0usize;
    for _ in 0..count {
        let state = input.u32()?;
        if states.last().is_some_and(|&prev| state <= prev) {
            return None;
        }
        let id = input.u32()?;
        if (id as usize) >= string_count {
            return None;
        }
        let flags = input.u16()?;
        let orientation = input.u16()?;
        if usize::from(orientation) >= orientation_count {
            return None;
        }
        let extra = if flags & (WALL | MULTIPART | BODY) != 0 {
            let entry = *extras.get(next_extra)?;
            if flags & WALL != 0 {
                WallSelector::from_bits(u16::try_from(entry.selector).ok()?)?;
            }
            if flags & BODY != 0 && (entry.body_id as usize) >= string_count {
                return None;
            }
            let idx = u32::try_from(next_extra).ok()?;
            next_extra += 1;
            idx
        } else {
            u32::MAX
        };
        states.push(state);
        records.push(CompactOverlay {
            id,
            flags,
            orientation,
            extra,
        });
    }
    (next_extra == extras.len()).then_some(OverlayTable {
        strings: strings.into_boxed_str(),
        string_offsets: string_offsets.into_boxed_slice(),
        orientations: orientations.into_boxed_slice(),
        states: states.into_boxed_slice(),
        records: records.into_boxed_slice(),
        extras: extras.into_boxed_slice(),
    })
}

fn put_len(out: &mut Vec<u8>, len: usize) -> io::Result<()> {
    out.extend_from_slice(&u32::try_from(len).map_err(io::Error::other)?.to_le_bytes());
    Ok(())
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    put_len(out, bytes.len())?;
    out.extend_from_slice(bytes);
    Ok(())
}

fn put_orientation(out: &mut Vec<u8>, orientation: [f32; 4]) {
    for value in orientation {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn orientation(&mut self) -> Option<[f32; 4]> {
        let mut orientation = [0.0; 4];
        for value in &mut orientation {
            *value = f32::from_bits(self.u32()?);
        }
        Some(orientation)
    }

    /// A count of items at least `min_size` bytes each, rejected when the input is too short to
    /// hold them, so a corrupt count cannot cause a huge allocation.
    fn len(&mut self, min_size: usize) -> Option<usize> {
        let len = usize::try_from(self.u32()?).ok()?;
        (len.checked_mul(min_size)? <= self.0.len()).then_some(len)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.len(1)?;
        self.take(len)
    }
}

#[cfg(test)]
#[test]
fn snapshot_mmcpack5_round_trips_overlays_and_disk_catalog() -> io::Result<()> {
    use super::{ModelId, StaticBody};

    let missing = |msg: &str| io::Error::other(msg);
    let dir = tempfile::tempdir()?;
    let manifest_bytes = br#"{"pack_version":"abc","assets":[]}"#;
    let manifest_hash: [u8; 32] = Sha256::digest(manifest_bytes).into();
    let manifest_path = dir.path().join(manifest_file_name(&manifest_hash));
    let blob_index_path = dir.path().join(blob_index_file_name(&manifest_hash));
    fs::write(&manifest_path, manifest_bytes)?;
    fs::write(&blob_index_path, b"MMBLB01\0\0\0\0\0\0\0\0\0")?;
    let catalog = CatalogFiles {
        manifest_hash,
        manifest_size: manifest_bytes.len() as u64,
        manifest_path: manifest_path.clone(),
        blob_index_path,
        blob_index_size: 16,
    };

    let mut map = HashMap::new();
    map.insert(
        10,
        OverlayModel {
            id: ModelId::from("test:block/simple"),
            orientation: [0.0, 0.0, 0.0, 1.0],
            bounded: true,
            rescaled: false,
            fixed_context: true,
            static_display: false,
            selector: None,
            body: None,
            position_tint: true,
        },
    );
    map.insert(
        25,
        OverlayModel {
            id: ModelId::from("test:block/part"),
            orientation: [0.0, 0.707_106_77, 0.0, 0.707_106_77],
            bounded: false,
            rescaled: true,
            fixed_context: false,
            static_display: true,
            selector: Some(OverlaySelector::Multipart(0x1234_5678)),
            body: Some(Box::new(StaticBody {
                id: ModelId::from("test:block/body"),
                orientation: [0.0, 0.0, 0.0, 1.0],
                rescaled: true,
            })),
            position_tint: false,
        },
    );
    let table = OverlayTable::from_map(&map)?;
    let archive: Archive = serde_json::from_str(
        r#"{"inputs":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"sha1":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"sha256":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"size":0}"#,
    )?;
    let tags = BTreeSet::from(["test:tag".to_owned()]);
    let warnings = vec!["sample warning".to_owned()];

    let encoded = encode(&archive, &table, &tags, Some(&catalog), &warnings)?;
    let mut input = Input(
        encoded
            .strip_prefix(MAGIC)
            .ok_or_else(|| missing("magic"))?,
    );
    let _archive_bytes = input.bytes().ok_or_else(|| missing("archive"))?;
    let _tags_bytes = input.bytes().ok_or_else(|| missing("tags"))?;
    let decoded = decode(input, dir.path()).ok_or_else(|| missing("decode"))?;
    assert_eq!(decoded.warnings, warnings);
    let decoded_cat = decoded.catalog.ok_or_else(|| missing("catalog"))?;
    assert_eq!(decoded_cat.manifest_hash, manifest_hash);
    assert_eq!(decoded_cat.manifest_size, manifest_bytes.len() as u64);
    assert_eq!(decoded_cat.blob_index_size, 16);

    let s10 = decoded
        .display_models
        .get(10)
        .ok_or_else(|| missing("state 10"))?;
    assert_eq!(s10.id, "test:block/simple");
    assert!(s10.bounded && s10.fixed_context && s10.position_tint && !s10.rescaled);
    assert!(s10.body.is_none() && s10.selector.is_none());

    let s25 = decoded
        .display_models
        .get(25)
        .ok_or_else(|| missing("state 25"))?;
    assert_eq!(s25.id, "test:block/part");
    assert!(s25.rescaled && s25.static_display && !s25.bounded);
    assert!(matches!(
        s25.selector,
        Some(OverlaySelector::Multipart(0x1234_5678))
    ));
    let body = s25.body.ok_or_else(|| missing("body"))?;
    assert_eq!(body.id, "test:block/body");
    assert!(body.rescaled);

    fs::remove_file(&manifest_path)?;
    let mut input = Input(
        encoded
            .strip_prefix(MAGIC)
            .ok_or_else(|| missing("magic"))?,
    );
    let _ = input.bytes().ok_or_else(|| missing("archive"))?;
    let _ = input.bytes().ok_or_else(|| missing("tags"))?;
    assert!(decode(input, dir.path()).is_none());
    Ok(())
}
