//! Restart snapshot of the resource pack build. When nothing the build reads has changed, the
//! next boot reuses the stored overlay table and archive instead of rebuilding the pack.

use std::{
    collections::{BTreeSet, HashMap},
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::body::Bytes;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tracing::{
    Dispatch, Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};

use super::{
    ASSET_ROOTS, BlobIndex, BlockAssets, CatalogFiles, FluidAssets, ItemAssets, OverlayModel,
    OverlaySelector, PoisonError, archive::Archive, hex, parse_sha256_hex,
};
use crate::content_walls::WallSelector;

const PREFIX: &str = "resource-pack-snapshot-";
const MAGIC: &[u8; 8] = b"mmcpack4";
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

    fn string_count(&self) -> usize {
        self.string_offsets.len().saturating_sub(1)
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
/// `Debug` output so a new field is covered without touching this function. Mod registries the
/// build queries directly are covered by the executable, the `mods` and `config` listings, and the
/// asset roots, which are named after the hash of the mod they were extracted from.
pub(super) fn key(
    blocks: &[BlockAssets],
    items: &[ItemAssets],
    fluids: &[FluidAssets<'_>],
) -> String {
    use fmt::Write as _;
    let mut digest = DigestWriter(Sha256::new());
    digest.0.update(MAGIC);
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
    let (intact, decoded) = rayon::join(intact, || decode(input));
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
        let mut temp = NamedTempFile::new_in(cache)?;
        temp.write_all(&bytes)?;
        temp.persist(cache.join(&name))
            .map_err(|error| error.error)?;
        Ok(())
    };
    if let Err(error) = write() {
        tracing::warn!("moddedmc: cannot save resource pack snapshot: {error}");
        return;
    }
    for entry in sorted_entries(cache) {
        let stale = entry
            .file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| file.starts_with(PREFIX) && file != name);
        if stale {
            let _ = fs::remove_file(entry);
        }
    }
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

/// Layout: magic, archive index JSON, visibility tag IDs, warnings, then a string table and one fixed-size record per
/// state. Model ids repeat across states (74k distinct of 244k with BUJA), so records index the
/// table instead of storing their text.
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
        Some((manifest, blob_index)) => {
            out.push(1);
            put_bytes(&mut out, manifest)?;
            put_len(&mut out, blob_index.len())?;
            for (digest, path) in blob_index.iter() {
                put_bytes(&mut out, hex(&digest).as_bytes())?;
                put_bytes(&mut out, path.as_bytes())?;
            }
        }
        None => out.push(0),
    }
    put_len(&mut out, warnings.len())?;
    for warning in warnings {
        put_bytes(&mut out, warning.as_bytes())?;
    }
    put_len(&mut out, display_models.string_count())?;
    for pair in display_models.string_offsets.windows(2) {
        put_bytes(
            &mut out,
            display_models.strings[pair[0] as usize..pair[1] as usize].as_bytes(),
        )?;
    }
    put_len(&mut out, display_models.states.len())?;
    out.reserve(display_models.states.len() * RECORD);
    for (&state, &rec) in display_models.states.iter().zip(&display_models.records) {
        let extra = (rec.extra != u32::MAX).then(|| display_models.extras[rec.extra as usize]);
        let selector = extra.map_or(0, |e| e.selector);
        let body_id = extra.map_or(0, |e| e.body_id);
        let body_orientation = extra.map_or([0.0; 4], |e| {
            display_models.orientations[usize::from(e.body_orientation)]
        });
        out.extend_from_slice(&state.to_le_bytes());
        out.extend_from_slice(&rec.flags.to_le_bytes());
        out.extend_from_slice(&rec.id.to_le_bytes());
        put_orientation(
            &mut out,
            display_models.orientations[usize::from(rec.orientation)],
        );
        out.extend_from_slice(&selector.to_le_bytes());
        out.extend_from_slice(&body_id.to_le_bytes());
        put_orientation(&mut out, body_orientation);
    }
    Ok(out)
}

const RECORD: usize = 4 + 2 + 4 + 16 + 8 + 4 + 16;

struct Decoded {
    display_models: Arc<OverlayTable>,
    catalog: Option<CatalogFiles>,
    warnings: Vec<String>,
}

/// Decodes what follows the archive index directly into a compact [`OverlayTable`].
fn decode(mut input: Input<'_>) -> Option<Decoded> {
    let catalog = match input.take(1)?[0] {
        0 => None,
        1 => {
            let manifest = Bytes::from(input.bytes()?.to_vec());
            let blob_count = input.len(8)?;
            let mut paths = String::with_capacity(blob_count.saturating_mul(48).min(input.0.len()));
            let mut entries = Vec::with_capacity(blob_count);
            for _ in 0..blob_count {
                let hash = std::str::from_utf8(input.bytes()?).ok()?;
                let path = std::str::from_utf8(input.bytes()?).ok()?;
                if let Some(digest) = parse_sha256_hex(hash) {
                    let start = u32::try_from(paths.len()).ok()?;
                    let len = u32::try_from(path.len()).ok()?;
                    paths.push_str(path);
                    entries.push((digest, start, len));
                }
            }
            Some((manifest, Arc::new(BlobIndex::from_parts(entries, paths))))
        }
        _ => return None,
    };
    let warnings = (0..input.len(4)?)
        .map(|_| String::from_utf8(input.bytes()?.to_vec()).ok())
        .collect::<Option<Vec<_>>>()?;
    let string_count = input.len(4)?;
    let mut strings = String::with_capacity(string_count.saturating_mul(32).min(input.0.len()));
    let mut string_offsets = Vec::with_capacity(string_count + 1);
    string_offsets.push(0u32);
    for _ in 0..string_count {
        let text = std::str::from_utf8(input.bytes()?).ok()?;
        strings.push_str(text);
        string_offsets.push(u32::try_from(strings.len()).ok()?);
    }
    let count = input.len(RECORD)?;
    let mut states = Vec::with_capacity(count);
    let mut records = Vec::with_capacity(count);
    let mut orientations = Vec::<[f32; 4]>::new();
    let mut extras = Vec::<OverlayExtra>::new();
    for _ in 0..count {
        let state = input.u32()?;
        if states.last().is_some_and(|&prev| state <= prev) {
            return None;
        }
        let flags = u16::from_le_bytes(input.take(2)?.try_into().ok()?);
        let id = input.u32()?;
        if (id as usize) >= string_count {
            return None;
        }
        let orientation = intern_orientation(&mut orientations, input.orientation()?)?;
        let selector = input.u64()?;
        let body_id = input.u32()?;
        let body_orientation_raw = input.orientation()?;
        if flags & WALL != 0 {
            WallSelector::from_bits(u16::try_from(selector).ok()?)?;
        }
        let extra = if flags & (WALL | MULTIPART | BODY) != 0 {
            if flags & BODY != 0 && (body_id as usize) >= string_count {
                return None;
            }
            let body_orientation = intern_orientation(&mut orientations, body_orientation_raw)?;
            let idx = u32::try_from(extras.len()).ok()?;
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
    input.0.is_empty().then_some(Decoded {
        display_models: Arc::new(OverlayTable {
            strings: strings.into_boxed_str(),
            string_offsets: string_offsets.into_boxed_slice(),
            orientations: orientations.into_boxed_slice(),
            states: states.into_boxed_slice(),
            records: records.into_boxed_slice(),
            extras: extras.into_boxed_slice(),
        }),
        catalog,
        warnings,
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
