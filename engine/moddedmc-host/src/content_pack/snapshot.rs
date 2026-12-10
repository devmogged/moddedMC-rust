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
    ASSET_ROOTS, BlockAssets, FluidAssets, ItemAssets, ModelId, OverlayModel, OverlaySelector,
    PoisonError, StaticBody, archive::Archive, hex,
};
use crate::content_walls::WallSelector;

const PREFIX: &str = "resource-pack-snapshot-";
const MAGIC: &[u8; 8] = b"mmcpack3";
const MAX_SNAPSHOT: u64 = 256 * 1024 * 1024;

/// What a pack build produced besides the archive bytes.
pub(super) struct Restored {
    pub archive: Archive,
    pub display_models: HashMap<u32, OverlayModel>,
    pub visibility_tags: BTreeSet<String>,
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
    // The full pack has about 244k states; hash in parallel chunks to avoid
    // 244k individual Sha256 initializations/finalizations and a 7.8 MB intermediate Vec.
    let entries: Vec<[u8; 32]> = blocks
        .par_chunks(1024)
        .map(chunk_debug_digest)
        .chain(items.par_chunks(1024).map(chunk_debug_digest))
        .chain(fluids.par_chunks(1024).map(chunk_debug_digest))
        .collect();
    let _ = writeln!(digest, "{} {} {}", blocks.len(), items.len(), fluids.len());
    for entry in &entries {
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
        let _ = writeln!(digest, "root {}", root.display());
        let addressed = root
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == ".cache");
        if !addressed {
            tree(&mut digest, root);
        }
    }
    let mut variables: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| name.to_string_lossy().starts_with("MODDEDMC_"))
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

fn chunk_debug_digest<T: fmt::Debug>(values: &[T]) -> [u8; 32] {
    use fmt::Write as _;
    let mut digest = DigestWriter(Sha256::new());
    for value in values {
        let _ = write!(digest, "{value:?}");
    }
    digest.0.finalize().into()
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
    let intact = || {
        let zip = File::open(archive.path(cache)).ok()?;
        (zip.metadata().ok()?.len() == archive.size
            && Archive::hashes(zip).ok()? == (archive.sha1, archive.sha256))
            .then_some(())
    };
    let (intact, decoded) = rayon::join(intact, || decode(input));
    intact?;
    let (display_models, warnings) = decoded?;
    Some(Restored {
        archive,
        display_models,
        visibility_tags,
        warnings,
    })
}

/// Stores the build for `key` and removes snapshots of older inputs.
pub(super) fn save(
    cache: &Path,
    key: &str,
    archive: &Archive,
    display_models: &HashMap<u32, OverlayModel>,
    visibility_tags: &BTreeSet<String>,
    warnings: &[String],
) {
    let name = file_name(key);
    let write = || -> io::Result<()> {
        let bytes = encode(archive, display_models, visibility_tags, warnings)?;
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
    display_models: &HashMap<u32, OverlayModel>,
    visibility_tags: &BTreeSet<String>,
    warnings: &[String],
) -> io::Result<Vec<u8>> {
    let mut out = MAGIC.to_vec();
    put_bytes(&mut out, &serde_json::to_vec(archive)?)?;
    put_bytes(&mut out, &serde_json::to_vec(visibility_tags)?)?;
    put_len(&mut out, warnings.len())?;
    for warning in warnings {
        put_bytes(&mut out, warning.as_bytes())?;
    }
    let mut strings = Vec::<&str>::new();
    let mut indexes = HashMap::<&str, u32>::new();
    let mut states: Vec<_> = display_models.iter().collect();
    states.sort_unstable_by_key(|(state, _)| **state);
    let mut records = Vec::with_capacity(states.len() * RECORD);
    for (state, model) in &states {
        let mut flags = 0;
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
        records.extend_from_slice(&state.to_le_bytes());
        records.extend_from_slice(&flags.to_le_bytes());
        records.extend_from_slice(&intern(&mut strings, &mut indexes, &model.id)?.to_le_bytes());
        put_orientation(&mut records, model.orientation);
        records.extend_from_slice(&selector.to_le_bytes());
        let body = model.body.as_ref();
        let body_id = match body {
            Some(body) => intern(&mut strings, &mut indexes, &body.id)?,
            None => 0,
        };
        records.extend_from_slice(&body_id.to_le_bytes());
        put_orientation(&mut records, body.map_or([0.0; 4], |body| body.orientation));
    }
    put_len(&mut out, strings.len())?;
    for text in &strings {
        put_bytes(&mut out, text.as_bytes())?;
    }
    put_len(&mut out, states.len())?;
    out.extend_from_slice(&records);
    Ok(out)
}

fn intern<'a>(
    strings: &mut Vec<&'a str>,
    indexes: &mut HashMap<&'a str, u32>,
    text: &'a str,
) -> io::Result<u32> {
    if let Some(&index) = indexes.get(text) {
        return Ok(index);
    }
    let index = u32::try_from(strings.len()).map_err(io::Error::other)?;
    strings.push(text);
    indexes.insert(text, index);
    Ok(index)
}

const RECORD: usize = 4 + 2 + 4 + 16 + 8 + 4 + 16;

/// Decodes what follows the archive index.
fn decode(mut input: Input<'_>) -> Option<(HashMap<u32, OverlayModel>, Vec<String>)> {
    let warnings = (0..input.len(4)?)
        .map(|_| String::from_utf8(input.bytes()?.to_vec()).ok())
        .collect::<Option<Vec<_>>>()?;
    let strings = (0..input.len(4)?)
        .map(|_| std::str::from_utf8(input.bytes()?).ok().map(ModelId::from))
        .collect::<Option<Vec<_>>>()?;
    let string = |index: u32| strings.get(usize::try_from(index).ok()?).cloned();
    let count = input.len(RECORD)?;
    let mut display_models = HashMap::with_capacity(count);
    for _ in 0..count {
        let state = input.u32()?;
        let flags = u16::from_le_bytes(input.take(2)?.try_into().ok()?);
        let id = string(input.u32()?)?;
        let orientation = input.orientation()?;
        let selector = input.u64()?;
        let body_id = input.u32()?;
        let body_orientation = input.orientation()?;
        let selector = if flags & WALL != 0 {
            Some(OverlaySelector::Wall(WallSelector::from_bits(
                u16::try_from(selector).ok()?,
            )?))
        } else if flags & MULTIPART != 0 {
            Some(OverlaySelector::Multipart(selector))
        } else {
            None
        };
        let body = if flags & BODY != 0 {
            Some(Box::new(StaticBody {
                id: string(body_id)?,
                orientation: body_orientation,
                rescaled: flags & BODY_RESCALED != 0,
            }))
        } else {
            None
        };
        display_models.insert(
            state,
            OverlayModel {
                id,
                orientation,
                bounded: flags & BOUNDED != 0,
                rescaled: flags & RESCALED != 0,
                fixed_context: flags & FIXED_CONTEXT != 0,
                static_display: flags & STATIC_DISPLAY != 0,
                selector,
                body,
                position_tint: flags & POSITION_TINT != 0,
            },
        );
    }
    input.0.is_empty().then_some((display_models, warnings))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_archive_retains_visibility_tags() -> io::Result<()> {
        let cache = tempfile::tempdir()?;
        let mut pack = super::super::Pack::default();
        pack.files.insert("test".into(), b"data".to_vec());
        let (archive, _) = Archive::prepare(&pack, cache.path())?;
        let tags = BTreeSet::from(["railways:phantom_track_revealing".to_owned()]);
        save(cache.path(), "test", &archive, &HashMap::new(), &tags, &[]);
        let restored = load(cache.path(), "test").ok_or_else(|| io::Error::other("restore"))?;
        assert_eq!(restored.visibility_tags, tags);
        assert_eq!(restored.archive.sha256, archive.sha256);
        Ok(())
    }

    #[test]
    fn overlay_table_round_trips() -> io::Result<()> {
        let archive: Archive = serde_json::from_value(serde_json::json!({
            "inputs": vec![7; 32], "sha1": vec![1; 20], "sha256": vec![2; 32], "size": 42,
        }))?;
        let wall = WallSelector::from_bits(0b1_10_01_00_10)
            .ok_or_else(|| io::Error::other("wall bits"))?;
        let models = HashMap::from([
            (
                5,
                OverlayModel {
                    id: "mod:a".into(),
                    orientation: [0.0, -1.0, -0.0, -4.371_139e-8],
                    bounded: true,
                    rescaled: false,
                    fixed_context: true,
                    static_display: true,
                    selector: Some(OverlaySelector::Wall(wall)),
                    body: Some(Box::new(StaticBody {
                        id: "mod:body".into(),
                        orientation: [0.5; 4],
                        rescaled: true,
                    })),
                    position_tint: false,
                },
            ),
            (
                9,
                OverlayModel {
                    id: "mod:a".into(),
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    bounded: false,
                    rescaled: true,
                    fixed_context: false,
                    static_display: false,
                    selector: Some(OverlaySelector::Multipart(u64::MAX - 3)),
                    body: None,
                    position_tint: true,
                },
            ),
        ]);
        let warnings = vec!["missing texture".to_owned()];
        let visibility_tags = BTreeSet::from(["railways:phantom_track_revealing".to_owned()]);
        let bytes = encode(&archive, &models, &visibility_tags, &warnings)?;
        let body = |bytes| -> Option<_> {
            let mut input = Input(bytes);
            input.bytes()?;
            let tags: BTreeSet<String> = serde_json::from_slice(input.bytes()?).ok()?;
            assert_eq!(tags, visibility_tags);
            Some(input)
        };
        let after_magic = bytes
            .strip_prefix(MAGIC)
            .ok_or_else(|| io::Error::other("magic"))?;
        let input = body(after_magic).ok_or_else(|| io::Error::other("archive"))?;
        let (restored, restored_warnings) =
            decode(input).ok_or_else(|| io::Error::other("decode"))?;
        assert_eq!(restored_warnings, warnings);
        assert_eq!(
            encode(&archive, &restored, &visibility_tags, &restored_warnings)?,
            bytes
        );
        for cut in [after_magic.len() / 2, after_magic.len() - 1] {
            assert!(body(&after_magic[..cut]).and_then(decode).is_none());
        }
        Ok(())
    }
}
