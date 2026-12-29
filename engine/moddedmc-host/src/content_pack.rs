use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map::Entry},
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    net::{SocketAddr, TcpListener},
    path::{Path as FilePath, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Body,
    extract::Path,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use bytes::Bytes;
use pumpkin_config::resource_pack::JavaResourcePackConfig;
use pumpkin_data::{
    Block, BlockState, BlockStateId, item::Item, item_stack::ItemStack, packet::CURRENT_MC_VERSION,
};
use pumpkin_protocol::{
    VarInt, codec::item_stack_seralizer::ItemStackSerializer, ser::NetworkWriteExt,
};
use rayon::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio_util::io::ReaderStream;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::content_walls::{self, WallSelector};
use crate::{content_multipart, content_panes};

mod advancements;
mod archive;
mod download;
pub mod game_pack;
mod jukebox;
mod legacy_signs;
mod notices;
mod obj_mesh;
mod opaque_leaves;
mod pack_frames;
mod ponder;
mod snapshot;

pub use snapshot::{OverlayModelRef, OverlayTable};

const EMPTY_MODEL: &str = "moddedmc:block/empty";
const PLACEHOLDER: &str = "moddedmc:block/placeholder";
const CREATIVE_CATALOG: &str = "assets/moddedmc/moddedmc/creative-v1.bin";
const MAX_CREATIVE_BYTES: usize = 512 * 1024;
const MAX_CREATIVE_ENTRIES: usize = 4096;
pub const MAX_ASSET: u64 = 8 * 1024 * 1024;
const MAX_CATALOG_FILES: usize = 120_000;
const MAX_CATALOG_MANIFEST: usize = 24 * 1024 * 1024;

static SNAPSHOT_SAVE: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// Wait for any in-flight resource pack snapshot write to finish before server exit.
pub fn flush_snapshot() {
    let handle = SNAPSHOT_SAVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(handle) = handle {
        let _ = handle.join();
    }
}
const MAX_ITEM_DEFINITION_BYTES: usize = 16 * 1024;
const MAX_ITEM_DEFINITION_DEPTH: usize = 8;
const MAX_ITEM_DEFINITION_NODES: usize = 80;
// A display-part composite can encode a complete material palette. This
// limit bounds asset discovery without applying standalone-item admission
// rules to descriptors already shipped by the mod.
const MAX_DISPLAY_MODEL_NODES: usize = 256;

pub static CATALOG: OnceLock<Catalog> = OnceLock::new();

/// Loaded mod resources, with shipped `assets/` checked before local jars.
static ASSET_ROOTS: Mutex<AssetRoots> = Mutex::new(AssetRoots {
    all: Vec::new(),
    notices: BTreeMap::new(),
    by_namespace: BTreeMap::new(),
});

type ArchiveBatch = (Arc<crate::mmc_archive::MmcArchive>, Vec<(String, usize)>);

#[derive(Clone)]
pub enum AssetRoot {
    Dir(PathBuf),
    Mmc(Arc<crate::mmc_archive::MmcArchive>),
}

#[derive(Clone)]
pub enum ShippedAsset {
    File(PathBuf),
    Archive(Arc<crate::mmc_archive::MmcArchive>, usize, u64),
}

impl ShippedAsset {
    fn len(&self) -> Option<u64> {
        match self {
            Self::File(path) => fs::metadata(path).ok().map(|meta| meta.len()),
            Self::Archive(_, _, size) => Some(*size),
        }
    }
}

#[derive(Default)]
struct AssetRoots {
    all: Vec<AssetRoot>,
    /// Explicit distribution notices from each loaded package, keyed by its validated mod id.
    notices: notices::PackageNotices,
    /// Each namespace's shipped files (`assets/<namespace>/...`) and the first root holding them.
    by_namespace: BTreeMap<String, HashMap<String, usize>>,
}

impl AssetRoots {
    fn push(&mut self, root: AssetRoot) {
        self.all.push(root);
        self.by_namespace.clear();
    }

    /// Shipped files of one namespace whose pack path starts with `prefix`.
    fn shipped_under(&mut self, namespace: &str, prefix: &str) -> Vec<String> {
        self.find(&format!("assets/{namespace}/"));
        self.by_namespace
            .get(namespace)
            .into_iter()
            .flat_map(HashMap::keys)
            .filter(|path| path.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn find(&mut self, path: &str) -> Option<ShippedAsset> {
        let Some((namespace, _)) = path
            .strip_prefix("assets/")
            .and_then(|path| path.split_once('/'))
        else {
            for root in &self.all {
                match root {
                    AssetRoot::Dir(dir) => {
                        let file = dir.join(path);
                        if file.is_file() {
                            return Some(ShippedAsset::File(file));
                        }
                    }
                    AssetRoot::Mmc(archive) => {
                        if let Some((index, size)) = archive.entry_meta(path) {
                            return Some(ShippedAsset::Archive(Arc::clone(archive), index, size));
                        }
                    }
                }
            }
            return None;
        };
        // The pack build looks up about 100k paths, most of them absent. One index per
        // namespace replaces a filesystem probe per lookup.
        let files = self
            .by_namespace
            .entry(namespace.to_owned())
            .or_insert_with(|| {
                let mut files = HashMap::new();
                let ns_prefix = format!("assets/{namespace}/");
                for (index, root) in self.all.iter().enumerate() {
                    match root {
                        AssetRoot::Dir(dir) => {
                            let mut prefix = format!("assets/{namespace}");
                            list_asset_files(&dir.join(&prefix), &mut prefix, &mut |file| {
                                files.entry(file.to_owned()).or_insert(index);
                            });
                        }
                        AssetRoot::Mmc(archive) => {
                            for file in archive.asset_paths() {
                                if file.starts_with(&ns_prefix) {
                                    files.entry(file.to_string()).or_insert(index);
                                }
                            }
                        }
                    }
                }
                files
            });
        let &root_idx = files.get(path)?;
        match &self.all[root_idx] {
            AssetRoot::Dir(dir) => Some(ShippedAsset::File(dir.join(path))),
            AssetRoot::Mmc(archive) => {
                let (index, size) = archive.entry_meta(path)?;
                Some(ShippedAsset::Archive(Arc::clone(archive), index, size))
            }
        }
    }
}

/// Calls `found` with the `/`-separated path of every file below `directory`, whose path is
/// `prefix`.
fn list_asset_files(directory: &FilePath, prefix: &mut String, found: &mut impl FnMut(&str)) {
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        let kind = entry.file_type().and_then(|kind| {
            if kind.is_symlink() {
                fs::metadata(entry.path()).map(|meta| meta.file_type())
            } else {
                Ok(kind)
            }
        });
        let name = entry.file_name();
        let (Ok(kind), Some(name)) = (kind, name.to_str()) else {
            continue;
        };
        let len = prefix.len();
        prefix.push('/');
        prefix.push_str(name);
        if kind.is_dir() {
            list_asset_files(&entry.path(), prefix, found);
        } else if kind.is_file() {
            found(prefix);
        }
        prefix.truncate(len);
    }
}

pub fn add_asset_root(root: PathBuf) {
    crate::text_localization::add_languages(&root);
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(AssetRoot::Dir(root));
}

pub fn add_asset_archive(id: &str, archive: Arc<crate::mmc_archive::MmcArchive>) {
    crate::text_localization::add_languages_from_archive(&archive);
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .register_archive(id, archive);
}

pub fn close_archive_readers() {
    let roots = {
        let mut guard = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
        guard.by_namespace = BTreeMap::new();
        guard.all.clone()
    };
    for root in roots {
        if let AssetRoot::Mmc(archive) = root {
            archive.close_reader();
        }
    }
}

pub struct Catalog {
    pub manifest: Option<[u8; 32]>,
    pub zip_sha1: [u8; 20],
    pub zip_url: String,
    pub logical_block_models: bool,
}

const MANIFEST_PREFIX: &str = "resource-pack-manifest-";
const BLOB_INDEX_PREFIX: &str = "resource-pack-blobs-";
const BLOB_INDEX_MAGIC: &[u8; 8] = b"MMBLB01\0";
const MAX_BLOB_INDEX: u64 = 64 * 1024 * 1024;

#[derive(Clone)]
struct CatalogFiles {
    manifest_hash: [u8; 32],
    manifest_size: u64,
    manifest_path: PathBuf,
    blob_index_path: PathBuf,
    blob_index_size: u64,
}

fn manifest_file_name(manifest_hash: &[u8; 32]) -> String {
    format!("{MANIFEST_PREFIX}{}.json", hex(manifest_hash))
}

fn blob_index_file_name(manifest_hash: &[u8; 32]) -> String {
    format!("{BLOB_INDEX_PREFIX}{}.bin", hex(manifest_hash))
}

fn write_atomic_file(dir: &FilePath, path: &FilePath, bytes: &[u8]) -> io::Result<()> {
    let context = |operation: &str, error: io::Error| {
        io::Error::new(
            error.kind(),
            format!(
                "resource pack file {operation} '{}': {error}",
                path.display()
            ),
        )
    };
    #[cfg(windows)]
    let (directory, destination) = {
        // tempfile's Windows persist calls MoveFileExW with the provided path.
        // Use the existing directory's verbatim path for both ends of the rename.
        let name = path
            .file_name()
            .filter(|_| path.parent() == Some(dir))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "invalid pack cache path")
            })?;
        let directory =
            fs::canonicalize(dir).map_err(|error| context("resolve cache for", error))?;
        let destination = directory.join(name);
        (directory, destination)
    };
    #[cfg(windows)]
    let (dir, destination) = (directory.as_path(), destination.as_path());
    #[cfg(not(windows))]
    let destination = path;

    let mut temp = NamedTempFile::new_in(dir).map_err(|error| context("create temp for", error))?;
    temp.write_all(bytes)
        .map_err(|error| context("write temp for", error))?;
    temp.persist(destination)
        .map_err(|error| context("persist", error.error))?;
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn catalog_atomic_write_handles_long_owned_windows_cache() -> io::Result<()> {
    let target = FilePath::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    fs::create_dir_all(&target)?;
    let scratch = tempfile::tempdir_in(target)?;
    let cache = scratch.path().join("a".repeat(105)).join("b".repeat(65));
    fs::create_dir_all(&cache)?;
    let manifest = cache.join(manifest_file_name(&[7; 32]));
    assert!(
        manifest
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .count()
            > 260
    );
    write_atomic_file(&cache, &manifest, b"first")?;
    write_atomic_file(&cache, &manifest, b"second")?;
    assert_eq!(fs::read(&manifest)?, b"second");
    assert_eq!(fs::read_dir(&cache)?.count(), 1);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct ModelTint {
    pub kind: u8,
    pub rgb: u32,
    pub item_rgb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_noise: Option<ModelTintPositionNoise>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ModelTintPositionNoise {
    pub seed: i64,
    pub octaves: Vec<i8>,
    pub position_scale: f32,
    pub domain_warp: f32,
    pub vertical_phase: f32,
    pub hue_scale: f32,
    pub hue_offset: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub item_fallback: u8,
    pub item_rgb: u32,
}

impl ModelTintPositionNoise {
    fn float_key(&self) -> [u32; 7] {
        [
            self.position_scale,
            self.domain_warp,
            self.vertical_phase,
            self.hue_scale,
            self.hue_offset,
            self.saturation,
            self.brightness,
        ]
        .map(|value| if value == 0.0 { 0 } else { value.to_bits() })
    }
}

impl PartialEq for ModelTintPositionNoise {
    fn eq(&self, other: &Self) -> bool {
        self.seed == other.seed
            && self.octaves == other.octaves
            && self.float_key() == other.float_key()
            && self.item_fallback == other.item_fallback
            && self.item_rgb == other.item_rgb
    }
}

impl Eq for ModelTintPositionNoise {}

impl std::hash::Hash for ModelTintPositionNoise {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.seed.hash(state);
        self.octaves.hash(state);
        self.float_key().hash(state);
        self.item_fallback.hash(state);
        self.item_rgb.hash(state);
    }
}

#[derive(Debug, Hash)]
pub struct BlockAssets {
    pub model_tints: BTreeMap<u8, ModelTint>,
    pub id: String,
    pub item_model: String,
    pub has_item: bool,
    /// Living restitution; only the locally simulated Java player uses this pack value.
    pub player_restitution: Option<u64>,
    pub states: Vec<StateAssets>,
}

#[derive(Debug)]
pub struct ItemAssets {
    pub id: String,
    pub model: String,
    pub gauge: Option<ItemGauge>,
    pub energy_gauge: Option<ItemEnergyGauge>,
    pub hide_from_creative: bool,
}

impl std::hash::Hash for ItemAssets {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Keep the previous cache-key sequence for all legacy items.
        self.id.hash(state);
        self.model.hash(state);
        self.gauge.hash(state);
        self.hide_from_creative.hash(state);
        if let Some(gauge) = &self.energy_gauge {
            "item_energy_gauge_v1".hash(state);
            gauge.hash(state);
        }
    }
}

/// A pack declaration, never an authoritative item component.
#[derive(Debug, Hash, serde::Serialize)]
pub struct ItemGauge {
    pub data_key: String,
    pub capacity: i32,
    pub bar_color: u32,
    pub text_color: u32,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wear: Option<ItemWear>,
}

#[derive(Debug, Hash, serde::Serialize)]
pub struct ItemWear {
    pub prefix: String,
    pub offset: u16,
}

impl ItemGauge {
    pub fn valid(&self) -> bool {
        !self.data_key.is_empty()
            && self.data_key.len() <= 128
            && self
                .data_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
            && self.capacity > 0
            && self.bar_color <= 0xffffff
            && self.text_color <= 0xffffff
            && self.unit.len() <= 16
            && !self.unit.chars().any(char::is_control)
            && self.wear.as_ref().is_none_or(|wear| {
                (1..=32).contains(&wear.prefix.len())
                    && wear.prefix.bytes().all(|b| b.is_ascii_alphanumeric())
                    && usize::from(wear.offset) >= wear.prefix.len()
                    && usize::from(wear.offset) + 2 <= moddedmc_api::abi::MAX_STACK_DATA
            })
    }
}

/// Separate catalog so older clients can keep using the legacy compact/wear gauge catalog.
#[derive(Debug, Hash, serde::Serialize)]
pub struct ItemEnergyGauge {
    pub data_key: String,
    pub capacity: i64,
    pub tooltip_key: String,
}

impl ItemEnergyGauge {
    pub fn valid(&self) -> bool {
        let valid_key = |key: &str| {
            key.len() <= 128
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        };
        !self.data_key.is_empty()
            && valid_key(&self.data_key)
            && valid_key(&self.tooltip_key)
            && self.capacity > 0
    }
}

#[test]
fn absent_energy_profile_keeps_the_previous_item_hash_sequence() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut item = ItemAssets {
        id: "example:old".into(),
        model: "minecraft:item/paper".into(),
        gauge: None,
        energy_gauge: None,
        hide_from_creative: false,
    };
    let mut old = DefaultHasher::new();
    item.id.hash(&mut old);
    item.model.hash(&mut old);
    item.gauge.hash(&mut old);
    item.hide_from_creative.hash(&mut old);
    let before = old.finish();
    let hash = |item: &ItemAssets| {
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        hasher.finish()
    };
    assert_eq!(hash(&item), before);
    item.energy_gauge = Some(ItemEnergyGauge {
        data_key: "example:charge".into(),
        capacity: 6_000_000_000,
        tooltip_key: String::new(),
    });
    assert_ne!(hash(&item), before);
}

#[test]
fn energy_gauge_metadata_retains_long_capacity_and_validates_keys()
-> Result<(), Box<dyn std::error::Error>> {
    let mut gauge = ItemEnergyGauge {
        data_key: "example:energy".into(),
        capacity: i64::MAX,
        tooltip_key: "example.energy.stored".into(),
    };
    assert!(gauge.valid());
    let encoded = serde_json::to_value(&gauge)?;
    assert_eq!(encoded["capacity"].as_i64(), Some(i64::MAX));
    gauge.capacity = 0;
    assert!(!gauge.valid());
    gauge.capacity = 5_000_000_000;
    gauge.tooltip_key.clear();
    assert!(gauge.valid());
    gauge.data_key.push(' ');
    assert!(!gauge.valid());
    gauge.data_key.clear();
    assert!(!gauge.valid());
    Ok(())
}

/// Opt-in client presentation of an item carrying a block-position anchor.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct MeasurementTool {
    version: u8,
    anchor_key: String,
    unset_y: i32,
    max_distance: u16,
    model_prefix: String,
}

#[derive(Debug, Hash)]
pub struct FluidAssets<'a> {
    pub block: &'a str,
    pub still: &'a str,
    pub flow: &'a str,
}

pub fn fluid_model(block: &str, level: usize) -> String {
    format!("moddedmc:block/fluid/{}/{level}", block.replace(':', "/"))
}

#[derive(Debug)]
pub struct StateAssets {
    pub model: String,
    pub rotating_model: String,
    /// Static body displaced from an exhausted carrier, while its shaft keeps spinning.
    pub overflow_body: String,
    pub x: i16,
    pub y: i16,
    pub orientation: [f32; 4],
    /// The carrier allocator moved a complete static model into `rotating_model`.
    pub bounded: bool,
    /// The companion resolves this static state's baked block model by logical state ID instead
    /// of spawning a display entity on a shared overflow carrier.
    pub logical_model: bool,
    pub uvlock: bool,
    pub straight_stair_display: bool,
    pub block_display_carrier: Option<BlockStateId>,
    pub scaffolding: Option<bool>,
    pub trapdoor: bool,
    pub wall: Option<WallSelector>,
    pub pane: bool,
    pub multipart: bool,
    pub beacon_color: Option<u32>,
    pub glass_render: Option<GlassRender>,
    /// Optional exact-state, client-only player movement geometry in bitwise box coordinates.
    pub(crate) player_collision: Option<Box<[[u64; 6]]>>,
}

impl std::hash::Hash for StateAssets {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let Self {
            model,
            rotating_model,
            overflow_body,
            x,
            y,
            orientation,
            bounded,
            logical_model,
            uvlock,
            straight_stair_display,
            block_display_carrier,
            scaffolding,
            trapdoor,
            wall,
            pane,
            multipart,
            beacon_color,
            glass_render,
            player_collision,
        } = self;
        model.hash(state);
        rotating_model.hash(state);
        overflow_body.hash(state);
        x.hash(state);
        y.hash(state);
        orientation.map(f32::to_bits).hash(state);
        bounded.hash(state);
        logical_model.hash(state);
        uvlock.hash(state);
        straight_stair_display.hash(state);
        block_display_carrier.hash(state);
        scaffolding.hash(state);
        trapdoor.hash(state);
        wall.hash(state);
        pane.hash(state);
        multipart.hash(state);
        beacon_color.hash(state);
        glass_render.hash(state);
        if let Some(boxes) = player_collision {
            "player_collision".hash(state);
            boxes.hash(state);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlassRender {
    Cutout,
    Translucent,
    Fluid,
}

/// Shared interned resource identifier used by overlay records to avoid duplicating
/// identical model ID strings across block states.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelId(Arc<str>);

impl std::ops::Deref for ModelId {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<str> for ModelId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ModelId {
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for ModelId {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

impl serde::Serialize for ModelId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

#[derive(Clone)]
pub struct OverlayModel {
    pub id: ModelId,
    pub orientation: [f32; 4],
    pub bounded: bool,
    pub rescaled: bool,
    /// Apply the model's fixed item transform without enlarging its culling box.
    pub fixed_context: bool,
    /// A complete static block model whose visible carrier is empty.
    pub static_display: bool,
    pub selector: Option<OverlaySelector>,
    pub body: Option<Box<StaticBody>>,
    pub position_tint: bool,
}

#[derive(Clone, Copy)]
pub enum OverlaySelector {
    Wall(WallSelector),
    Multipart(u64),
}

#[derive(Clone)]
pub struct StaticBody {
    pub id: ModelId,
    pub orientation: [f32; 4],
    pub rescaled: bool,
}

/// Match the Java blockstate baker's clockwise X rotation followed by Y.
pub fn blockstate_orientation(x: i16, y: i16) -> [f32; 4] {
    let (sx, cx) = (-f32::from(x).to_radians() * 0.5).sin_cos();
    let (sy, cy) = (-f32::from(y).to_radians() * 0.5).sin_cos();
    [cy * sx, sy * cx, -sy * sx, cy * cx]
}

pub fn valid_model(name: &str) -> bool {
    name.is_empty()
        || name.split_once(':').is_some_and(|(namespace, path)| {
            const fn byte(c: u8) -> bool {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
            }
            !matches!(namespace, "" | "." | "..")
                && namespace.bytes().all(byte)
                && path.split('/').all(|piece| {
                    !piece.is_empty() && piece != "." && piece != ".." && piece.bytes().all(byte)
                })
        })
}

fn rig_membrane(id: &str, namespace: &str) -> bool {
    valid_model(id)
        && id.split_once(':').is_some_and(|(source, name)| {
            source == namespace
                && name
                    .strip_prefix("membranes/")
                    .and_then(|file| file.strip_suffix(".json"))
                    .is_some_and(|stem| !stem.is_empty())
        })
}

#[test]
fn rig_membranes_reference_only_their_own_mesh_data() {
    assert!(rig_membrane(
        "example:membranes/entity/sail.json",
        "example"
    ));
    for invalid in [
        "other:membranes/entity/sail.json",
        "example:models/entity/sail.json",
        "example:membranes/../loot.json",
        "example:membranes/entity/sail.png",
        "example:membranes/entity/sail.json/other",
        "membranes/entity/sail.json",
    ] {
        assert!(!rig_membrane(invalid, "example"), "{invalid}");
    }
}

fn mesh_number(value: &Value, limit: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && n.abs() <= limit)
}

fn valid_biome_palette(tint: &serde_json::Map<String, Value>) -> bool {
    let Some(colors) = tint.get("colors").and_then(Value::as_array) else {
        return false;
    };
    let key = |name: &str| {
        tint.get(name)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty() && s.len() <= 128)
    };
    tint.len() == 5
        && key("biome_key")
        && key("rainbow_key")
        && matches!(
            tint.get("period_ms").and_then(Value::as_u64),
            Some(1..=60_000)
        )
        && (1..=64).contains(&colors.len())
        && colors.iter().all(|entry| {
            let Some(pair) = entry.as_object() else {
                return false;
            };
            pair.len() == 2
                && pair
                    .get("biome")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && id.len() <= 256 && valid_model(id))
                && matches!(pair.get("rgb").and_then(Value::as_u64), Some(0..=0xff_ffff))
        })
}

#[test]
fn validate_biome_palette_before_staging_item_definition() {
    let mut item = json!({"model": {
        "type": "minecraft:model", "model": "example:item/chart",
        "tints": [{"type": "moddedmc:biome_palette", "biome_key": "target",
            "rainbow_key": "preview", "period_ms": 4000,
            "colors": [{"biome": "minecraft:plains", "rgb": 0x00ff_ffff}]}]
    }});
    assert_eq!(
        item_definition_models(&item, "example"),
        Some(vec!["example:item/chart"])
    );
    for (key, invalid) in [
        ("period_ms", json!(0)),
        ("colors", json!([])),
        (
            "colors",
            json!([{"biome":"minecraft:plains","rgb":0x0100_0000}]),
        ),
        ("colors", json!([{"biome":"../plains","rgb":0}])),
    ] {
        let value = &mut item["model"]["tints"][0][key];
        let valid = std::mem::replace(value, invalid);
        assert!(item_definition_models(&item, "example").is_none());
        item["model"]["tints"][0][key] = valid;
    }
}

#[test]
fn decoration_tint_requires_an_owned_attachment_id() {
    let mut item = json!({"model": {
        "type": "minecraft:model", "model": "example:item/helmet",
        "tints": [{"type": "moddedmc:decoration", "decoration": "example:plume"}]
    }});
    assert_eq!(
        item_definition_models(&item, "example"),
        Some(vec!["example:item/helmet"])
    );
    for invalid in ["other:plume", "example:../plume", "example:", "plume"] {
        item["model"]["tints"][0]["decoration"] = json!(invalid);
        assert!(item_definition_models(&item, "example").is_none());
    }
    item["model"]["tints"][0]["decoration"] = json!("example:plume");
    item["model"]["tints"][0]["extra"] = json!("ignored");
    assert!(item_definition_models(&item, "example").is_none());
}

/// Validate the bounded item model tree before resolving any asset references.
/// A mod may use its own companion's payload-free boolean properties.
fn item_definition_models<'a>(definition: &'a Value, namespace: &str) -> Option<Vec<&'a str>> {
    let object = definition.as_object()?;
    if object.len() != 1 {
        return None;
    }
    let mut nodes = 0;
    let mut models = Vec::new();
    visit_item_definition(object.get("model")?, namespace, 0, &mut nodes, &mut models)?;
    Some(models)
}

fn validate_item_tints(tints: &Value, namespace: &str) -> Option<()> {
    let tints = tints.as_array()?;
    if tints.is_empty() || tints.len() > 16 {
        return None;
    }
    for tint in tints {
        let tint = tint.as_object()?;
        let color = |key| i32::try_from(tint.get(key)?.as_i64()?).ok();
        match tint.get("type")?.as_str()? {
            "moddedmc:decoration" if tint.len() == 2 => {
                let name = tint.get("decoration")?.as_str()?;
                if name.len() > 256 || !valid_model(name) || name.split_once(':')?.0 != namespace {
                    return None;
                }
            }
            "moddedmc:biome_palette" if valid_biome_palette(tint) => {}
            "minecraft:constant" if tint.len() == 2 => {
                color("value")?;
            }
            "minecraft:dye" if tint.len() == 2 => {
                color("default")?;
            }
            "minecraft:custom_model_data"
                if tint.len() == 3 && tint.get("index")?.as_u64()? < 64 =>
            {
                color("default")?;
            }
            _ => return None,
        }
    }
    Some(())
}

fn visit_item_definition<'a>(
    node: &'a Value,
    namespace: &str,
    depth: usize,
    nodes: &mut usize,
    models: &mut Vec<&'a str>,
) -> Option<()> {
    *nodes += 1;
    if depth > MAX_ITEM_DEFINITION_DEPTH || *nodes > MAX_ITEM_DEFINITION_NODES {
        return None;
    }
    let object = node.as_object()?;
    match object.get("type")?.as_str()? {
        "minecraft:model" if object.len() == 2 || object.len() == 3 => {
            let id = object.get("model")?.as_str()?;
            if id.is_empty() || id.len() > 256 || !valid_model(id) {
                return None;
            }
            if object.len() == 3 {
                validate_item_tints(object.get("tints")?, namespace)?;
            }
            models.push(id);
        }
        "minecraft:special" if object.len() == 3 => {
            let base = object.get("base")?.as_str()?;
            let model = object.get("model")?.as_object()?;
            if base.is_empty() || base.len() > 256 || !valid_model(base) {
                return None;
            }
            match model.get("type")?.as_str()? {
                "moddedmc:layered_shield"
                    if model.len() == 2 && model.get("definition")?.is_object() => {}
                "minecraft:chest" | "minecraft:shulker_box"
                    if model.len() == 2
                        && model.get("texture")?.as_str().is_some_and(valid_model) => {}
                _ => return None,
            }
            models.push(base);
        }
        "minecraft:condition" => {
            match object.get("property")?.as_str()? {
                "minecraft:using_item" if object.len() == 4 => (),
                "minecraft:has_component"
                    if object.len() == 5
                        && object.get("component")?.as_str()? == "minecraft:lodestone_tracker" => {}
                "minecraft:custom_model_data"
                    if object.len() == 5 && object.get("index")?.as_u64()? < 64 => {}
                property
                    if object.len() == 4
                        && namespace != "minecraft"
                        && property.len() <= 256
                        && valid_model(property)
                        && property
                            .split_once(':')
                            .is_some_and(|(owner, _)| owner == namespace) => {}
                _ => return None,
            }
            visit_item_definition(object.get("on_true")?, namespace, depth + 1, nodes, models)?;
            visit_item_definition(object.get("on_false")?, namespace, depth + 1, nodes, models)?;
        }
        "minecraft:range_dispatch" => {
            visit_item_definition_range(object, namespace, depth + 1, nodes, models)?;
        }
        "minecraft:select" if object.len() == 4 => {
            visit_item_definition_select(object, namespace, depth + 1, nodes, models)?;
        }
        _ => return None,
    }
    Some(())
}

#[test]
fn block_entity_fraction_requires_a_bounded_numeric_source() {
    let mut item = json!({"model": {
        "type": "minecraft:range_dispatch", "property": "moddedmc:block_entity_fraction",
        "scale": 1.0, "key": "energy", "capacity_index": 0, "empty": 1.0,
        "entries": [{"threshold": 0.5, "model": {"type": "minecraft:model", "model": "example:block/on"}}],
        "fallback": {"type": "minecraft:model", "model": "example:block/off"}
    }});
    assert_eq!(
        item_definition_models(&item, "example"),
        Some(vec!["example:block/on", "example:block/off"])
    );
    for (key, invalid) in [
        ("key", json!("")),
        ("key", json!("a".repeat(129))),
        ("capacity_index", json!(64)),
        ("capacity_index", json!(-1)),
        ("empty", json!(1.1)),
        ("scale", json!(0)),
        ("property", json!("minecraft:use_duration")),
    ] {
        let valid = std::mem::replace(&mut item["model"][key], invalid);
        assert!(item_definition_models(&item, "example").is_none());
        item["model"][key] = valid;
    }
}

fn visit_item_definition_range<'a>(
    object: &'a serde_json::Map<String, Value>,
    namespace: &str,
    depth: usize,
    nodes: &mut usize,
    models: &mut Vec<&'a str>,
) -> Option<()> {
    let property = object.get("property")?.as_str()?;
    let scale = object.get("scale")?.as_f64()?;
    let compass = property == "minecraft:compass";
    let valid = match property {
        "moddedmc:block_entity_fraction" => {
            object.len() == 8
                && scale == 1.0
                && (1..=128).contains(&object.get("key")?.as_str()?.len())
                && object.get("capacity_index")?.as_u64()? < 64
                && (0.0..=1.0).contains(&object.get("empty")?.as_f64()?)
        }
        "minecraft:compass" => {
            object.len() == 5
                && scale == 32.0
                && matches!(object.get("target")?.as_str()?, "spawn" | "lodestone")
        }
        "minecraft:use_duration" | "minecraft:crossbow/pull" | "moddedmc:configured_draw" => {
            object.len() == 5 && scale.is_sign_positive()
        }
        _ => false,
    };
    if !valid {
        return None;
    }
    let entries = object.get("entries")?.as_array()?;
    if entries.is_empty() || entries.len() > if compass { 33 } else { 10 } {
        return None;
    }
    let mut previous = f64::NEG_INFINITY;
    for entry in entries {
        let entry = entry.as_object()?;
        let threshold = entry.get("threshold")?.as_f64()?;
        if entry.len() != 2 || threshold <= previous {
            return None;
        }
        previous = threshold;
        visit_item_definition(entry.get("model")?, namespace, depth, nodes, models)?;
    }
    if !compass {
        visit_item_definition(object.get("fallback")?, namespace, depth, nodes, models)?;
    }
    Some(())
}

fn visit_item_definition_select<'a>(
    object: &'a serde_json::Map<String, Value>,
    namespace: &str,
    depth: usize,
    nodes: &mut usize,
    models: &mut Vec<&'a str>,
) -> Option<()> {
    let property = object.get("property")?.as_str()?;
    let cases = object.get("cases")?.as_array()?;
    if cases.is_empty() || cases.len() > 10 {
        return None;
    }
    let mut seen = HashSet::new();
    for case in cases {
        let case = case.as_object()?;
        if case.len() != 2 {
            return None;
        }
        let when = case.get("when")?;
        let contexts = match when {
            Value::String(_) => std::slice::from_ref(when),
            Value::Array(contexts) if !contexts.is_empty() && contexts.len() <= 10 => {
                contexts.as_slice()
            }
            _ => return None,
        };
        for context in contexts {
            let context = context.as_str()?;
            let valid = match property {
                "minecraft:charge_type" => {
                    matches!(context, "none" | "arrow" | "rocket")
                }
                "minecraft:display_context" => matches!(
                    context,
                    "none"
                        | "thirdperson_lefthand"
                        | "thirdperson_righthand"
                        | "firstperson_lefthand"
                        | "firstperson_righthand"
                        | "head"
                        | "gui"
                        | "ground"
                        | "fixed"
                        | "on_shelf"
                ),
                _ => false,
            };
            if !valid || !seen.insert(context) {
                return None;
            }
        }
        visit_item_definition(case.get("model")?, namespace, depth, nodes, models)?;
    }
    visit_item_definition(object.get("fallback")?, namespace, depth, nodes, models)?;
    Some(())
}

fn mesh_vector(value: &Value, size: usize, limit: f64) -> bool {
    value
        .as_array()
        .is_some_and(|values| values.len() == size && values.iter().all(|v| mesh_number(v, limit)))
}

fn mesh_animation_valid(layer: &Value) -> bool {
    if let Some(rotation) = layer.get("rotation")
        && (!matches!(
            rotation.get("axis").and_then(Value::as_str),
            Some("x" | "y" | "z")
        ) || !rotation
            .get("pivot")
            .is_some_and(|v| mesh_vector(v, 3, 256.0))
            || !rotation
                .get("degrees_per_tick")
                .is_some_and(|v| mesh_number(v, 360.0)))
    {
        return false;
    }
    layer
        .get("uv_scroll")
        .is_none_or(|v| mesh_vector(v, 2, 1.0))
}

fn mesh_textures(bytes: &[u8]) -> Option<Vec<String>> {
    if bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let definition: Value = serde_json::from_slice(bytes).ok()?;
    if definition.get("version")?.as_u64()? != 1 {
        return None;
    }
    let layers = definition.get("layers")?.as_array()?;
    if layers.is_empty() || layers.len() > 32 {
        return None;
    }
    layers
        .iter()
        .map(|layer| {
            let texture = layer.get("texture")?.as_str()?;
            let (_, path) = texture.split_once(':')?;
            (mesh_animation_valid(layer)
                && texture.len() <= 256
                && valid_model(texture)
                && path.starts_with("textures/")
                && std::path::Path::new(path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png")))
            .then(|| texture.to_owned())
        })
        .collect()
}

/// The resource pack outputs `configure` serves, with how long each step took.
struct PackOutput {
    resource: archive::Archive,
    reused: bool,
    display_models: Arc<OverlayTable>,
    visibility_tags: BTreeSet<String>,
    catalog: Option<CatalogFiles>,
    preparation: Duration,
    build: Duration,
    archive: Duration,
}

pub static REPORT_MODELS: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("MODDEDMC_HARNESS_MODEL_REPORT").is_some_and(|value| value == "1")
});

// Preserve registration names before the pack builder substitutes missing models.
// Only the local importer reads this file. It is never added to the client pack.
fn write_model_report(
    cache: &FilePath,
    resource_hash: &[u8; 32],
    blocks: &[BlockAssets],
    items: &[ItemAssets],
) -> io::Result<()> {
    let selected = std::env::var("MODDEDMC_HARNESS_MODEL_STATES").unwrap_or_default();
    let requested: HashSet<_> = selected.split_terminator(',').collect();
    let mut states = BTreeMap::new();
    let mut models = BTreeMap::new();
    let mut special = BTreeMap::new();
    let mut chests = BTreeMap::new();
    let mut defaults = BTreeMap::new();
    for block in blocks {
        let mut roots = BTreeSet::new();
        if let Some(registered) = Block::from_name(&block.id) {
            if requested.contains(block.id.as_str()) {
                if registered.states.len() != block.states.len() {
                    return Err(io::Error::other("block model report state count mismatch"));
                }
                let mut variants = Vec::with_capacity(block.states.len());
                for (state, visual) in registered.states.iter().zip(&block.states) {
                    // The vanilla property enum cannot express every native key.
                    let entry = pumpkin_data::content::state(state.id.as_u32())
                        .ok_or_else(|| io::Error::other("unknown native model state"))?;
                    let body = if !visual.model.is_empty() {
                        &visual.model
                    } else if visual.bounded {
                        &visual.rotating_model
                    } else {
                        &visual.overflow_body
                    };
                    variants.push((entry.properties, body));
                }
                states.insert(&block.id, variants);
            }
            if let Some(kind) = crate::content::sign_kind(registered) {
                special.insert(&block.id, kind);
            } else if pumpkin_core::block::blocks::chests::registered_chest_template(registered)
                .is_some()
            {
                let ids: Vec<_> = registered
                    .states
                    .iter()
                    .map(|state| state.id.as_u32())
                    .collect();
                chests.insert(&block.id, ids);
            }
        }
        if let Some(first) = block.states.first() {
            if first.multipart {
                special.insert(&block.id, "multipart");
            } else if first.wall.is_some() {
                special.insert(&block.id, "wall");
            } else if first.pane
                && let Some(registered) = Block::from_name(&block.id)
            {
                let carrier = registered.default_state.id.vanilla_view().to_block();
                let kind = if carrier == content_panes::DISPLAY_CARRIER.0 {
                    "pane"
                } else {
                    carrier.name
                };
                special.insert(&block.id, kind);
            }
        }
        for state in &block.states {
            for model in [&state.model, &state.rotating_model, &state.overflow_body] {
                if !model.is_empty() {
                    roots.insert(model);
                }
            }
        }
        models.insert(&block.id, roots);
        if block.has_item {
            defaults.insert(&block.id, &block.item_model);
        }
    }
    for item in items {
        defaults.insert(&item.id, &item.model);
    }
    let mut report = json!({
        "version": 1,
        "pack_sha256": hex(resource_hash),
        "packaged_only": packaged_assets_only(),
        "blocks": models,
        "items": defaults,
        "special": special,
        "chests": chests,
    });
    if !requested.is_empty() {
        report["version"] = json!(2);
        report["states"] = json!(states);
    }
    fs::write(
        cache.join("native-models.json"),
        serde_json::to_vec(&report)?,
    )
}

pub fn configure(
    address: &SocketAddr,
    config: &mut JavaResourcePackConfig,
    blocks: &[BlockAssets],
    items: &[ItemAssets],
    fluids: &[FluidAssets<'_>],
) -> io::Result<Arc<OverlayTable>> {
    let started = Instant::now();
    let cache = FilePath::new("cache/moddedmc");
    let snapshot_key = snapshot::key(blocks, items, fluids);
    let restored = snapshot::load(cache, &snapshot_key);
    let snapshot = restored.is_some();
    let output = match restored {
        Some(restored) => restore(restored, started),
        None => match build_and_snapshot(cache, &snapshot_key, blocks, items, fluids, started)? {
            Some(output) => output,
            None => return Ok(Arc::new(OverlayTable::default())),
        },
    };
    let PackOutput {
        resource,
        reused,
        display_models,
        visibility_tags,
        catalog,
        preparation,
        build,
        archive,
    } = output;
    crate::visibility_tags::configure(visibility_tags);
    let zip_sha1 = resource.sha1;
    let hash = hex(&zip_sha1);
    let zip_path = resource.path(cache);
    if *REPORT_MODELS {
        write_model_report(cache, &resource.sha256, blocks, items)?;
    }

    let default_bind = SocketAddr::new(
        address.ip(),
        address
            .port()
            .checked_add(1)
            .ok_or_else(|| io::Error::other("no adjacent resource pack port"))?,
    );
    let bind = std::env::var("MODDEDMC_PACK_BIND").map_or(Ok(default_bind), |value| {
        value.parse().map_err(io::Error::other)
    })?;
    let listener = TcpListener::bind(bind)?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let path = format!("/resource-pack-{hash}.zip");
    let asset_zip = zip_path.clone();
    let mut app = Router::new().route(
        &path,
        download::route(zip_path, resource.size, resource.sha256),
    );
    let zip_url = std::env::var("MODDEDMC_PACK_URL")
        .unwrap_or_else(|_| format!("http://{{host}}:{port}{path}"));
    let offered_manifest = catalog
        .map(|cat| attach_catalog_routes(&mut app, &asset_zip, &cat, &resource))
        .transpose()?;
    let logical_block_models = blocks
        .iter()
        .any(|block| block.states.iter().any(|state| state.logical_model));
    let _ = CATALOG.set(Catalog {
        manifest: offered_manifest,
        zip_sha1,
        zip_url: zip_url.clone(),
        logical_block_models,
    });
    let listener = tokio::net::TcpListener::from_std(listener)?;
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!("moddedmc: resource pack HTTP server stopped: {error}");
        }
    });
    config.enabled = true;
    config.force = true;
    config.url = zip_url;
    config.sha1 = hash;
    tracing::info!(
        "moddedmc: serving resource pack on port {port} (SHA-1 {})",
        config.sha1
    );
    tracing::info!(
        preparation_ms = preparation.as_millis(),
        build_ms = build.as_millis(),
        archive_ms = archive.as_millis(),
        reused,
        snapshot,
        total_ms = started.elapsed().as_millis(),
        "moddedmc: resource pack timing"
    );
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .by_namespace = BTreeMap::new();
    close_archive_readers();
    Ok(display_models)
}

struct BlobIndex {
    /// Sorted by 32-byte SHA-256 digest: `(digest, path_offset, path_len)`.
    entries: Box<[([u8; 32], u32, u32)]>,
    /// Contiguous UTF-8 arena of all zip entry paths (1 allocation instead of N).
    paths: Box<str>,
}

impl BlobIndex {
    fn from_parts(mut entries: Vec<([u8; 32], u32, u32)>, paths: String) -> Self {
        entries.sort_unstable_by_key(|(digest, start, _)| (*digest, *start));
        entries.dedup_by_key(|(digest, _, _)| *digest);
        Self {
            entries: entries.into_boxed_slice(),
            paths: paths.into_boxed_str(),
        }
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let count = u32::try_from(self.entries.len()).map_err(io::Error::other)?;
        let paths_len = u32::try_from(self.paths.len()).map_err(io::Error::other)?;
        let mut out = Vec::with_capacity(
            BLOB_INDEX_MAGIC.len() + 8 + self.paths.len() + self.entries.len() * 40,
        );
        out.extend_from_slice(BLOB_INDEX_MAGIC);
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&paths_len.to_le_bytes());
        out.extend_from_slice(self.paths.as_bytes());
        for &(digest, start, len) in &self.entries {
            out.extend_from_slice(&digest);
            out.extend_from_slice(&start.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        Ok(out)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid blob index");
        let rest = bytes.strip_prefix(BLOB_INDEX_MAGIC).ok_or_else(invalid)?;
        let (header, rest) = rest.split_at_checked(8).ok_or_else(invalid)?;
        let count = u32::from_le_bytes(header[0..4].try_into().map_err(|_| invalid())?) as usize;
        let paths_len =
            u32::from_le_bytes(header[4..8].try_into().map_err(|_| invalid())?) as usize;
        let (path_bytes, rest) = rest.split_at_checked(paths_len).ok_or_else(invalid)?;
        let expected_entries = count.checked_mul(40).ok_or_else(invalid)?;
        if rest.len() != expected_entries {
            return Err(invalid());
        }
        let paths = std::str::from_utf8(path_bytes)
            .map_err(|_| invalid())?
            .to_owned();
        let mut entries = Vec::with_capacity(count);
        let mut prev_digest: Option<[u8; 32]> = None;
        for chunk in rest.as_chunks::<40>().0 {
            let digest: [u8; 32] = chunk[0..32].try_into().map_err(|_| invalid())?;
            if prev_digest.is_some_and(|prev| digest <= prev) {
                return Err(invalid());
            }
            prev_digest = Some(digest);
            let start = u32::from_le_bytes(chunk[32..36].try_into().map_err(|_| invalid())?);
            let len = u32::from_le_bytes(chunk[36..40].try_into().map_err(|_| invalid())?);
            let end = (start as usize)
                .checked_add(len as usize)
                .ok_or_else(invalid)?;
            if paths.get(start as usize..end).is_none() {
                return Err(invalid());
            }
            entries.push((digest, start, len));
        }
        Ok(Self {
            entries: entries.into_boxed_slice(),
            paths: paths.into_boxed_str(),
        })
    }

    fn load(path: &FilePath) -> io::Result<Self> {
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_BLOB_INDEX.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BLOB_INDEX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "blob index exceeds size limit",
            ));
        }
        Self::decode(&bytes)
    }

    fn get(&self, hash: &str) -> Option<&str> {
        self.get_digest(&parse_sha256_hex(hash)?)
    }

    fn get_digest(&self, digest: &[u8; 32]) -> Option<&str> {
        let idx = self
            .entries
            .binary_search_by_key(digest, |(entry, _, _)| *entry)
            .ok()?;
        let (_, start, len) = self.entries[idx];
        let start = start as usize;
        let end = start + len as usize;
        self.paths.get(start..end)
    }
}

fn parse_sha256_hex(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, pair) in out.iter_mut().zip(pairs) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn attach_catalog_routes(
    app: &mut Router,
    asset_zip: &FilePath,
    catalog: &CatalogFiles,
    resource: &archive::Archive,
) -> io::Result<[u8; 32]> {
    let router = std::mem::take(app)
        .route(
            &format!("/manifest-{}.json", hex(&catalog.manifest_hash)),
            manifest_route(&catalog.manifest_path, catalog.manifest_size)?,
        )
        .route(
            "/assets/{hash}",
            asset_route(asset_zip, &catalog.blob_index_path)?,
        );
    *app = router;
    game_pack::configure(catalog, asset_zip, resource);
    Ok(catalog.manifest_hash)
}

fn manifest_route(
    manifest_path: &FilePath,
    manifest_size: u64,
) -> io::Result<axum::routing::MethodRouter> {
    File::open(manifest_path)?;
    let manifest_path = Arc::<FilePath>::from(manifest_path);
    Ok(get(move || {
        let manifest_path = Arc::clone(&manifest_path);
        async move {
            let file = tokio::fs::File::open(manifest_path.as_ref())
                .await
                .map_err(|error| {
                    tracing::warn!("moddedmc: cannot serve resource pack manifest: {error}");
                    StatusCode::INTERNAL_SERVER_ERROR
                })?;
            let stream = ReaderStream::with_capacity(file, 64 * 1024);
            Ok::<_, StatusCode>(
                (
                    [
                        (header::CONTENT_TYPE, "application/json".to_owned()),
                        (header::CONTENT_LENGTH, manifest_size.to_string()),
                    ],
                    Body::from_stream(stream),
                )
                    .into_response(),
            )
        }
    }))
}

fn asset_route(
    zip_path: &FilePath,
    blob_index_path: &FilePath,
) -> io::Result<axum::routing::MethodRouter> {
    // The generated archive and blob index are immutable for the lifetime of the
    // listener. Verify both are readable now, but defer loading the blob index
    // and parsing the zip central directory until a companion client actually
    // requests `/assets/{hash}` so idle servers keep zero catalog tables in RAM.
    File::open(zip_path)?;
    File::open(blob_index_path)?;
    let zip_path = Arc::<FilePath>::from(zip_path);
    let blob_index_path = Arc::<FilePath>::from(blob_index_path);
    let blob_index: Arc<tokio::sync::OnceCell<Arc<BlobIndex>>> =
        Arc::new(tokio::sync::OnceCell::new());
    let archive: Arc<tokio::sync::Mutex<Option<AssetArchive>>> =
        Arc::new(tokio::sync::Mutex::new(None));
    Ok(get(move |Path(hash): Path<String>| {
        let blob_index = Arc::clone(&blob_index);
        let blob_index_path = Arc::clone(&blob_index_path);
        let archive = Arc::clone(&archive);
        let zip_path = Arc::clone(&zip_path);
        async move {
            let index = blob_index
                .get_or_try_init(|| {
                    let path = Arc::clone(&blob_index_path);
                    async move {
                        tokio::task::spawn_blocking(move || BlobIndex::load(&path).map(Arc::new))
                            .await
                            .map_err(io::Error::other)?
                    }
                })
                .await
                .map_err(|error| {
                    tracing::warn!("moddedmc: cannot read resource pack blob index: {error}");
                    StatusCode::INTERNAL_SERVER_ERROR
                })?;
            let entry_path = index
                .get(hash.as_str())
                .map(str::to_owned)
                .ok_or(StatusCode::NOT_FOUND)?;
            let mut archive = archive.lock_owned().await;
            tokio::task::spawn_blocking(move || {
                let reader = if let Some(reader) = archive.as_mut() {
                    reader
                } else {
                    archive.insert(open_asset_archive(&zip_path)?)
                };
                read_zip_asset(reader, &entry_path)
            })
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map_err(|error| {
                tracing::warn!("moddedmc: cannot read resource pack asset {hash}: {error}");
                StatusCode::INTERNAL_SERVER_ERROR
            })
        }
    }))
}

type AssetArchive = ZipArchive<io::BufReader<File>>;

fn open_asset_archive(zip_path: &FilePath) -> io::Result<AssetArchive> {
    ZipArchive::new(io::BufReader::new(File::open(zip_path)?)).map_err(io::Error::other)
}

fn read_zip_asset(archive: &mut AssetArchive, entry_path: &str) -> io::Result<Bytes> {
    let mut entry = archive.by_name(entry_path).map_err(io::Error::other)?;
    let capacity = usize::try_from(entry.size()).unwrap_or(0);
    let mut buf = Vec::with_capacity(capacity);
    entry.read_to_end(&mut buf)?;
    Ok(Bytes::from(buf))
}

#[cfg(test)]
#[test]
fn asset_archive_reuses_reader_for_stored_and_deflated_entries() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pack.zip");
    let mut zip = ZipWriter::new(File::create(&path)?);
    let options = SimpleFileOptions::default();
    let stored = b"stored asset";
    let deflated = b"deflated asset".repeat(1024);
    zip.start_file(
        "assets/test/stored.png",
        options.compression_method(zip::CompressionMethod::Stored),
    )?;
    zip.write_all(stored)?;
    zip.start_file(
        "assets/test/deflated.json",
        options.compression_method(zip::CompressionMethod::Deflated),
    )?;
    zip.write_all(&deflated)?;
    drop(zip.finish()?);

    let mut archive = open_asset_archive(&path)?;
    for (name, expected) in [
        ("assets/test/deflated.json", deflated.as_slice()),
        ("assets/test/stored.png", stored.as_slice()),
    ] {
        let bytes = read_zip_asset(&mut archive, name)?;
        assert_eq!(bytes.as_ref(), expected);
        assert!(read_zip_asset(&mut archive, "assets/test/missing").is_err());
        assert_eq!(read_zip_asset(&mut archive, name)?, bytes);
    }
    Ok(())
}

fn restore(restored: snapshot::Restored, started: Instant) -> PackOutput {
    for warning in &restored.warnings {
        tracing::warn!("{warning}");
    }
    PackOutput {
        resource: restored.archive,
        reused: true,
        display_models: restored.display_models,
        visibility_tags: restored.visibility_tags,
        catalog: restored.catalog,
        preparation: started.elapsed(),
        build: Duration::ZERO,
        archive: Duration::ZERO,
    }
}

/// Builds the pack and stores a restart snapshot of it. Returns `None` when there is nothing to
/// serve.
fn build_and_snapshot(
    cache: &FilePath,
    snapshot_key: &str,
    blocks: &[BlockAssets],
    items: &[ItemAssets],
    fluids: &[FluidAssets<'_>],
    started: Instant,
) -> io::Result<Option<PackOutput>> {
    let (built, mut warnings) = snapshot::record_warnings(|| {
        let mut pack = Pack::default();
        pack.prefetch_models(blocks, items);
        pack.action_assets();
        pack.namespace_assets(blocks, items)?;
        pack.statistic_translations();
        let (roots, notices) = {
            let roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
            (roots.all.clone(), roots.notices.clone())
        };
        pack.jukebox_assets(&roots)?;
        pack.fluid_assets(fluids, blocks)?;
        if blocks.is_empty() && items.is_empty() && pack.files.is_empty() {
            return Ok(None);
        }
        let preparation = started.elapsed();
        let started_build = Instant::now();
        let (mut pack, display_models, visibility_tags) = build_pack(pack, blocks, items)?;
        pack.add_notices(&notices)?;
        io::Result::Ok(Some((
            pack,
            display_models,
            visibility_tags,
            preparation,
            started_build.elapsed(),
        )))
    });
    let Some((pack, display_models_map, visibility_tags, preparation, build)) = built? else {
        return Ok(None);
    };
    let display_models = Arc::new(OverlayTable::from_map(&display_models_map)?);
    drop(display_models_map);
    let started_archive = Instant::now();
    fs::create_dir_all(cache)?;
    let (resource, reused, hashed_files) = archive::Archive::prepare_and_hash(pack, cache)?;
    let archive = started_archive.elapsed();
    let (catalog, catalog_warnings) = snapshot::record_warnings(|| {
        Pack::catalog_from_hashed(&hashed_files, &hex(&resource.sha256), cache)
    });
    let catalog = catalog?;
    warnings.extend(catalog_warnings);
    #[cfg(test)]
    snapshot::save(
        cache,
        snapshot_key,
        &resource,
        &display_models,
        &visibility_tags,
        catalog.as_ref(),
        &warnings,
    );
    #[cfg(not(test))]
    {
        let cache = cache.to_path_buf();
        let snapshot_key = snapshot_key.to_string();
        let resource = resource.clone();
        let display_models = Arc::clone(&display_models);
        let visibility_tags = visibility_tags.clone();
        let catalog = catalog.clone();
        match std::thread::Builder::new()
            .name("pack-snapshot-save".into())
            .spawn(move || {
                snapshot::save(
                    &cache,
                    &snapshot_key,
                    &resource,
                    &display_models,
                    &visibility_tags,
                    catalog.as_ref(),
                    &warnings,
                );
            }) {
            Ok(handle) => {
                let previous = SNAPSHOT_SAVE
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace(handle);
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
            }
            Err(err) => {
                tracing::warn!("moddedmc: cannot spawn resource pack snapshot thread: {err}");
            }
        }
    }
    Ok(Some(PackOutput {
        resource,
        reused,
        display_models,
        visibility_tags,
        catalog,
        preparation,
        build,
        archive,
    }))
}

pub fn hex(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

fn hex_sha256(digest: &[u8; 32]) -> [u8; 64] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    for (i, &byte) in digest.iter().enumerate() {
        out[i * 2] = DIGITS[usize::from(byte >> 4)];
        out[i * 2 + 1] = DIGITS[usize::from(byte & 0x0f)];
    }
    out
}

#[cfg(test)]
#[test]
fn blob_index_binary_codec_round_trips_and_validates() -> io::Result<()> {
    let d1: [u8; 32] = Sha256::digest(b"first").into();
    let d2: [u8; 32] = Sha256::digest(b"second").into();
    let mut paths = String::new();
    let mut entries = Vec::new();
    for (d, p) in [(d1, "assets/a/one.json"), (d2, "assets/b/two.png")] {
        let start = u32::try_from(paths.len()).map_err(io::Error::other)?;
        let len = u32::try_from(p.len()).map_err(io::Error::other)?;
        paths.push_str(p);
        entries.push((d, start, len));
    }
    let index = BlobIndex::from_parts(entries, paths);
    let bytes = index.encode()?;
    let decoded = BlobIndex::decode(&bytes)?;
    assert_eq!(decoded.get(&hex(&d1)), Some("assets/a/one.json"));
    assert_eq!(decoded.get(&hex(&d2)), Some("assets/b/two.png"));
    assert_eq!(decoded.get(&hex(&[0u8; 32])), None);
    let mut corrupt = bytes;
    corrupt[0] ^= 0xff;
    assert!(BlobIndex::decode(&corrupt).is_err());
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn build_pack(
    mut pack: Pack,
    blocks: &[BlockAssets],
    items: &[ItemAssets],
) -> io::Result<(Pack, HashMap<u32, OverlayModel>, BTreeSet<String>)> {
    pack.json(
        "pack.mcmeta",
        &json!({"pack": {
            "description": "moddedMC content",
            "min_format": [104, 0],
            "max_format": [104, 0],
        }}),
    )?;
    pack.fallback_models()?;
    pack.custom_effect_assets();

    let fallbacks = pack.block_model_fallbacks(blocks);
    let mut carrier_variants = BTreeMap::new();
    let mut variant_keys = HashMap::new();
    let mut display_models = HashMap::new();
    let mut logical_models = Vec::new();
    let mut logical_model_indices = HashMap::new();
    let mut logical_model_states = BTreeMap::new();
    let mut item_tints = BTreeMap::new();
    let mut display_visibility = BTreeMap::new();
    let mut display_visibility_tags = BTreeMap::new();
    let mut reveal_catalogs = HashMap::new();
    let mut reveal_tag_catalogs = HashMap::new();
    let mut overlay_sources = HashMap::new();
    pack.standalone_items(items)?;
    for block in blocks {
        let Some(registered) = Block::from_name(&block.id) else {
            continue;
        };
        let Some((namespace, path)) = block.id.split_once(':') else {
            continue;
        };
        let reveal = reveal_catalogs
            .entry(namespace)
            .or_insert_with(|| {
                let path = format!("assets/{namespace}/moddedmc/held_item_visibility.json");
                shipped_asset(&path)
                    .and_then(|asset| read_shipped_asset(&asset))
                    .and_then(|bytes| {
                        serde_json::from_slice::<BTreeMap<String, Vec<String>>>(&bytes).ok()
                    })
                    .unwrap_or_default()
            })
            .get(path)
            .filter(|items| !items.is_empty() && items.iter().all(|item| valid_model(item)));
        let reveal_tags = reveal_tag_catalogs
            .entry(namespace)
            .or_insert_with(|| {
                let path = format!("assets/{namespace}/moddedmc/held_item_visibility_tags.json");
                shipped_asset(&path)
                    .and_then(|asset| read_shipped_asset(&asset))
                    .and_then(|bytes| {
                        serde_json::from_slice::<BTreeMap<String, Vec<String>>>(&bytes).ok()
                    })
                    .unwrap_or_default()
            })
            .get(path)
            .filter(|tags| {
                !tags.is_empty() && tags.iter().all(|tag| crate::valid_resource_id(tag))
            });
        let gated = reveal.is_some() || reveal_tags.is_some();
        if block.has_item {
            let item_path = format!("assets/{namespace}/items/{path}.json");
            if !pack.standalone_item_definition(namespace, path, &item_path)? {
                let model = fallbacks
                    .get(&block.item_model)
                    .unwrap_or(&block.item_model);
                pack.tinted_item(&item_path, model, &block.model_tints)?;
            }
        }
        if let Some(first) = block.states.first().filter(|assets| assets.multipart) {
            let first_model = fallbacks.get(&first.model).unwrap_or(&first.model);
            let (id, multipart) =
                pack.multipart_item(namespace, path, first_model, &block.model_tints)?;
            let position_tint = !block.model_tints.is_empty();
            if position_tint {
                item_tints.insert(id.clone(), &block.model_tints);
            }
            let id = ModelId::from(id);
            let compatible = Pack::local_multipart_native(namespace, path);
            let mut items = HashMap::<&str, ModelId>::new();
            for (index, (state, assets)) in registered.states.iter().zip(&block.states).enumerate()
            {
                let (flags, native) = if let MultipartSource::Present(parts) = &multipart {
                    pumpkin_data::content::state(state.id.as_u32()).map_or((None, false), |entry| {
                        let native = compatible.iter().any(|(key, values)| {
                            entry
                                .properties
                                .get(key)
                                .is_some_and(|value| values.contains(value))
                        });
                        (Some(parts.flags(entry.properties)), native)
                    })
                } else {
                    (None, false)
                };
                let use_fallback = multipart.use_registered_fallback(flags, native);
                let (id, orientation) = if use_fallback {
                    let model = fallbacks.get(&assets.model).unwrap_or(&assets.model);
                    let selected = if matches!(multipart, MultipartSource::Absent)
                        && model == first_model
                    {
                        id.clone()
                    } else {
                        match items.entry(model) {
                            std::collections::hash_map::Entry::Occupied(entry) => {
                                entry.into_mut().clone()
                            }
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                let item = format!("moddedmc/multipart/{path}/fallback_{index}");
                                let id = format!("{namespace}:{item}");
                                pack.tinted_item(
                                    &format!("assets/{namespace}/items/{item}.json"),
                                    model,
                                    &block.model_tints,
                                )?;
                                if position_tint {
                                    item_tints.insert(id.clone(), &block.model_tints);
                                }
                                entry.insert(ModelId::from(id)).clone()
                            }
                        }
                    };
                    (selected, blockstate_orientation(assets.x, assets.y))
                } else {
                    (id.clone(), [0.0, 0.0, 0.0, 1.0])
                };
                display_models.insert(
                    state.id.as_u32(),
                    OverlayModel {
                        id,
                        orientation,
                        bounded: true,
                        rescaled: false,
                        fixed_context: false,
                        static_display: false,
                        selector: if use_fallback {
                            None
                        } else {
                            flags.map(OverlaySelector::Multipart)
                        },
                        body: None,
                        position_tint,
                    },
                );
            }
            continue;
        }
        if block
            .states
            .first()
            .is_some_and(|assets| assets.wall.is_some())
        {
            let position_tint = !block.model_tints.is_empty();
            let mut items = HashMap::<&str, ModelId>::new();
            for (state, assets) in registered.states.iter().zip(&block.states) {
                let slot = items.len();
                let id = match items.entry(&assets.model) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let item_path = if slot == 0 {
                            path.to_owned()
                        } else {
                            format!("{path}/variant_{slot}")
                        };
                        let id = pack.wall_item(
                            namespace,
                            &item_path,
                            &assets.model,
                            &block.model_tints,
                        )?;
                        if position_tint {
                            item_tints.insert(id.clone(), &block.model_tints);
                        }
                        entry.insert(ModelId::from(id))
                    }
                };
                display_models.insert(
                    state.id.as_u32(),
                    OverlayModel {
                        id: id.clone(),
                        // Java's item-display renderer turns the baked item 180°
                        // around Y. Wall parts are already in block coordinates.
                        orientation: [0.0, 1.0, 0.0, 0.0],
                        bounded: true,
                        rescaled: false,
                        fixed_context: false,
                        static_display: false,
                        selector: assets.wall.map(OverlaySelector::Wall),
                        body: None,
                        position_tint,
                    },
                );
            }
            continue;
        }
        if block.states.first().is_some_and(|assets| assets.pane) {
            let carrier = registered.default_state.id.vanilla_view().to_block();
            if let Some(ids) = pack.pane_models(namespace, path, carrier)? {
                extend_pane_overlays(&mut display_models, registered, &ids);
            }
            continue;
        }
        for (index, (state, assets)) in registered.states.iter().zip(&block.states).enumerate() {
            if assets.model.is_empty() && assets.rotating_model.is_empty() {
                continue;
            }
            let carrier = state.id.vanilla_view();
            let carrier_block = carrier.to_block();
            let Some(key) = cached_variant(&mut variant_keys, carrier) else {
                continue;
            };
            let model = if assets.model.is_empty() {
                EMPTY_MODEL
            } else {
                pack.model(fallbacks.get(&assets.model).unwrap_or(&assets.model))
            };
            let oversized = pack.half_size_models.contains(model);
            let use_logical_model = assets.logical_model
                && !assets.model.is_empty()
                && assets.rotating_model.is_empty()
                && !oversized
                && !gated;
            let carrier_model = if oversized || gated || use_logical_model {
                EMPTY_MODEL
            } else {
                model
            };
            record_carrier_model(
                &mut carrier_variants,
                carrier_block,
                key,
                carrier_model,
                if carrier_model == EMPTY_MODEL {
                    (0, 0, false)
                } else {
                    (assets.x, assets.y, assets.uvlock)
                },
            );
            if use_logical_model {
                let x = assets.x.rem_euclid(360);
                let y = assets.y.rem_euclid(360);
                let model_key = (model.to_owned(), x, y, assets.uvlock);
                let model_index = *logical_model_indices.entry(model_key).or_insert_with(|| {
                    let next = logical_models.len();
                    logical_models.push(json!([model, x, y, assets.uvlock]));
                    next
                });
                logical_model_states.insert(
                    state.id.as_u32(),
                    [usize::from(carrier.as_u16()), model_index],
                );
                continue;
            }
            let static_display = (oversized || gated) && assets.rotating_model.is_empty();
            let display_model = if static_display {
                model
            } else {
                fallbacks
                    .get(&assets.rotating_model)
                    .unwrap_or(&assets.rotating_model)
            };
            let overflow_body = fallbacks
                .get(&assets.overflow_body)
                .unwrap_or(&assets.overflow_body);
            if !display_model.is_empty() {
                if let Some(carrier) = assets.block_display_carrier
                    && let Some(key) = cached_variant(&mut variant_keys, carrier)
                {
                    let carrier_display_model = pack.model(if overflow_body.is_empty() {
                        display_model
                    } else {
                        overflow_body
                    });
                    let carrier_display_model =
                        if gated || pack.half_size_models.contains(carrier_display_model) {
                            EMPTY_MODEL
                        } else {
                            carrier_display_model
                        };
                    record_carrier_model(
                        &mut carrier_variants,
                        carrier.to_block(),
                        key,
                        carrier_display_model,
                        if carrier_display_model == EMPTY_MODEL {
                            (0, 0, false)
                        } else {
                            (assets.x, assets.y, assets.uvlock)
                        },
                    );
                }
                let item = format!("moddedmc/display/{path}/{index}");
                let model_id = format!("{namespace}:{item}");
                if let Some(items) = reveal {
                    display_visibility.insert(model_id.clone(), items.clone());
                }
                if let Some(tags) = reveal_tags {
                    display_visibility_tags.insert(model_id.clone(), tags.clone());
                }
                if *overlay_sources
                    .entry(namespace)
                    .or_insert_with(|| has_overlay_descriptors(namespace))
                {
                    pack.rig(namespace, &item);
                    pack.mesh(namespace, &item);
                }
                let item_path = format!("assets/{namespace}/items/{item}.json");
                let position_tint = !block.model_tints.is_empty();
                if position_tint {
                    item_tints.insert(model_id.clone(), &block.model_tints);
                }
                let orientation = if assets.straight_stair_display
                    && pack.oriented_stair_item(&item_path, &model_id, assets)?
                {
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    pack.tinted_item(&item_path, display_model, &block.model_tints)?;
                    if static_display {
                        blockstate_orientation(assets.x, assets.y)
                    } else {
                        assets.orientation
                    }
                };
                let body_model = if oversized && !static_display {
                    model
                } else {
                    overflow_body
                };
                let body = if body_model.is_empty() {
                    None
                } else {
                    let id = format!("{namespace}:moddedmc/display/{path}/{index}/body");
                    let item_path = format!(
                        "assets/{namespace}/items/moddedmc/display/{path}/{index}/body.json"
                    );
                    pack.item(&item_path, body_model)?;
                    Some(Box::new(StaticBody {
                        id: ModelId::from(id),
                        orientation: blockstate_orientation(assets.x, assets.y),
                        rescaled: pack.half_size_models.contains(body_model),
                    }))
                };
                display_models.insert(
                    state.id.as_u32(),
                    OverlayModel {
                        id: ModelId::from(model_id),
                        orientation,
                        bounded: static_display || assets.bounded,
                        rescaled: pack.half_size_models.contains(display_model),
                        fixed_context: false,
                        // Exhausted carriers also use a bounded item display for
                        // the complete static model, even without an oversized
                        // source model. Its placed carrier is empty as well.
                        static_display: static_display || assets.bounded,
                        selector: None,
                        body,
                        position_tint,
                    },
                );
            }
        }
    }
    if !logical_model_states.is_empty() {
        pack.json(
            "assets/moddedmc/moddedmc/logical_block_models.json",
            &json!({
                "models": logical_models,
                "states": logical_model_states,
            }),
        )?;
    }
    pack.model_tint_catalog(blocks, item_tints)?;
    pack.chest_material_catalog(blocks)?;
    // Explicit part selectors are independent of the block-state overlay IDs.
    // Only allow a namespace to gate its own generated display parts.
    for (namespace, catalog) in reveal_catalogs {
        for (path, members) in catalog {
            if path.starts_with("moddedmc/parts/")
                && valid_model(&format!("{namespace}:{path}"))
                && pack
                    .files
                    .contains_key(&format!("assets/{namespace}/items/{path}.json"))
                && !members.is_empty()
                && members.iter().all(|id| !id.is_empty() && valid_model(id))
            {
                display_visibility.insert(format!("{namespace}:{path}"), members);
            }
        }
    }
    for (namespace, catalog) in reveal_tag_catalogs {
        for (path, members) in catalog {
            if path.starts_with("moddedmc/parts/")
                && valid_model(&format!("{namespace}:{path}"))
                && pack
                    .files
                    .contains_key(&format!("assets/{namespace}/items/{path}.json"))
                && !members.is_empty()
                && members.iter().all(|id| crate::valid_resource_id(id))
            {
                display_visibility_tags.insert(format!("{namespace}:{path}"), members);
            }
        }
    }
    if !display_visibility.is_empty() {
        pack.json(
            "assets/moddedmc/moddedmc/display_visibility.json",
            &json!(display_visibility),
        )?;
    }
    if !display_visibility_tags.is_empty() {
        pack.json(
            "assets/moddedmc/moddedmc/display_visibility_tags.json",
            &json!(display_visibility_tags),
        )?;
    }
    pack.furnace_animation_catalog(blocks)?;
    pack.crystal_particle_catalog(blocks)?;
    pack.scaffolding_catalog(blocks)?;
    pack.beacon_colors(blocks)?;
    pack.glass_render_catalog(blocks)?;
    pack.opaque_connected_catalog(blocks)?;
    pack.trapdoor_catalog(blocks)?;
    pack.sliding_door_shapes(blocks)?;
    pack.json(
        "assets/moddedmc/moddedmc/block_sound_profiles.json",
        &block_sound_profiles(blocks, &display_models)?,
    )?;
    for (name, variants) in carrier_variants {
        if let Some(block) = Block::from_name(name) {
            pack.carrier_variants(block, variants)?;
        }
    }
    let namespaces = blocks
        .iter()
        .map(|block| block.id.as_str())
        .chain(items.iter().map(|item| item.id.as_str()))
        .filter_map(|id| {
            id.split_once(':')
                .map(|(namespace, _)| namespace.to_owned())
        })
        .collect();
    ponder::compile(&mut pack, &namespaces, &display_models)?;
    pack.prefetched = HashMap::new();
    pack.jars = HashMap::new();
    pack.jar_namespaces = HashMap::new();
    pack.visited = HashSet::new();
    pack.resolved_models = HashSet::new();
    pack.model_scale_prefixes = HashMap::new();
    pack.half_size_models = HashSet::new();
    if !pack.missing_optional_assets.is_empty() {
        let total: usize = pack.missing_optional_assets.values().sum();
        let namespaces = pack.missing_optional_assets.len();
        tracing::info!(
            "moddedmc: skipped {total} optional release-jar asset(s) across {namespaces} namespace(s) without local asset jars"
        );
    }
    if pack.missing {
        tracing::warn!("moddedmc: some content pack assets are missing; using a placeholder");
    }
    Ok((
        pack,
        display_models,
        display_visibility_tags.into_values().flatten().collect(),
    ))
}

fn sound_profile_eq(
    a: &pumpkin_data::block_state::SoundType,
    b: &pumpkin_data::block_state::SoundType,
) -> bool {
    std::ptr::eq(a, b)
        || (a.volume.to_bits() == b.volume.to_bits()
            && a.pitch.to_bits() == b.pitch.to_bits()
            && a.break_sound == b.break_sound
            && a.step_sound == b.step_sound
            && a.place_sound == b.place_sound
            && a.hit_sound == b.hit_sound
            && a.fall_sound == b.fall_sound)
}

fn sound_profile_json(sound: &pumpkin_data::block_state::SoundType) -> Value {
    json!({
        "volume": sound.volume, "pitch": sound.pitch,
        "break": sound.break_sound.map(|sound| sound.to_name()),
        "step": sound.step_sound.map(|sound| sound.to_name()),
        "place": sound.place_sound.map(|sound| sound.to_name()),
        "hit": sound.hit_sound.map(|sound| sound.to_name()),
        "fall": sound.fall_sound.map(|sound| sound.to_name()),
    })
}

/// A wire state alone identifies a profile only when every logical state using
/// that reserved carrier agrees. Shared carriers use the exact overlay model.
fn block_sound_profiles(
    blocks: &[BlockAssets],
    overlays: &HashMap<u32, OverlayModel>,
) -> io::Result<Value> {
    let mut groups = BTreeMap::<
        u16,
        Vec<(
            BlockStateId,
            Option<&'static pumpkin_data::block_state::SoundType>,
        )>,
    >::new();
    for block in blocks {
        if let Some(registered) = Block::from_name(&block.id) {
            for state in registered.states {
                groups
                    .entry(state.id.vanilla_view().as_u16())
                    .or_default()
                    .push((state.id, state.custom_sound_profile()));
            }
        }
    }
    let mut direct = BTreeMap::new();
    let mut displays = BTreeMap::new();
    let mut logical = BTreeMap::new();
    for (carrier, group) in groups {
        let Some((id, Some(first))) = group.iter().find(|(_, profile)| profile.is_some()) else {
            continue;
        };
        let wire = id.vanilla_view();
        if wire.vanilla_view() != wire
            && group
                .iter()
                .all(|(_, profile)| profile.is_some_and(|p| sound_profile_eq(p, first)))
        {
            direct.insert(carrier.to_string(), sound_profile_json(first));
            continue;
        }
        let mut models = BTreeMap::<ModelId, &'static pumpkin_data::block_state::SoundType>::new();
        for (id, profile) in group {
            let Some(profile) = profile else { continue };
            if let Some(model) = overlays.get(&id.as_u32()) {
                if let Some(previous) = models.insert(model.id.clone(), profile)
                    && !sound_profile_eq(previous, profile)
                {
                    return Err(io::Error::other(
                        "conflicting native block sound profiles for an overlay",
                    ));
                }
            } else if pumpkin_data::content::state(id.as_u32())
                .is_some_and(|entry| entry.logical_model)
            {
                logical.insert(id.as_u32().to_string(), sound_profile_json(profile));
            } else {
                return Err(io::Error::other(
                    "ambiguous native block sound profile without an overlay",
                ));
            }
        }
        if !models.is_empty() {
            let serialized: BTreeMap<ModelId, Value> = models
                .into_iter()
                .map(|(id, profile)| (id, sound_profile_json(profile)))
                .collect();
            displays.insert(carrier.to_string(), serialized);
        }
    }
    if logical.is_empty() {
        Ok(json!({"states": direct, "displays": displays}))
    } else {
        Ok(json!({"states": direct, "displays": displays, "logical": logical}))
    }
}

fn has_overlay_descriptors(namespace: &str) -> bool {
    let roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
    ["rigs", "meshes"].iter().any(|kind| {
        let directory = format!("assets/{namespace}/moddedmc/{kind}/moddedmc/display");
        let prefix = format!("{directory}/");
        roots.all.iter().any(|root| match root {
            AssetRoot::Dir(dir) => dir.join(&directory).is_dir(),
            AssetRoot::Mmc(archive) => archive
                .asset_paths()
                .iter()
                .any(|path| path.starts_with(&prefix)),
        })
    })
}

fn extend_pane_overlays(
    display_models: &mut HashMap<u32, OverlayModel>,
    block: &Block,
    ids: &[String; 16],
) {
    let ids: [ModelId; 16] = std::array::from_fn(|i| ModelId::from(ids[i].as_str()));
    display_models.extend(block.states.iter().map(|state| {
        let mask = usize::from(content_panes::side_mask(state.id.vanilla_view()));
        (
            state.id.as_u32(),
            OverlayModel {
                id: ids[mask].clone(),
                // Cancel Java's item-display Y half-turn, just like wall overlays.
                orientation: [0.0, 1.0, 0.0, 0.0],
                bounded: true,
                rescaled: false,
                fixed_context: true,
                static_display: false,
                selector: None,
                body: None,
                position_tint: false,
            },
        )
    }));
}

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CreativeModelData {
    floats: Vec<f32>,
    flags: Vec<bool>,
    strings: Vec<String>,
    colors: Vec<i32>,
}

// The general datapack converter turns null into an empty string and rounds
// large unsigned integers to doubles. Neither is safe for item identity.
fn creative_data_valid(value: &Value, depth: usize) -> bool {
    if depth > MAX_ITEM_DEFINITION_DEPTH {
        return false;
    }
    match value {
        Value::Null => false,
        Value::Number(n) => n.is_i64() || n.is_f64(),
        Value::Array(list) => list.iter().all(|v| creative_data_valid(v, depth + 1)),
        Value::Object(map) => map.values().all(|v| creative_data_valid(v, depth + 1)),
        _ => true,
    }
}

fn hidden_creative_ids(items: &[ItemAssets]) -> HashSet<&str> {
    items
        .iter()
        .filter(|item| item.hide_from_creative)
        .map(|item| item.id.as_str())
        .collect()
}

fn creative_stack(
    namespace: &str,
    entry: &Value,
    registered: &HashSet<&str>,
    hidden: &HashSet<&str>,
) -> Option<ItemStack> {
    use pumpkin_core::data::datapack::context_provider_loader::json_value_to_nbt;
    use pumpkin_data::data_component_impl::{CustomDataImpl, CustomModelDataImpl};

    let (path, components) = match entry {
        Value::String(path) => (path.as_str(), None),
        Value::Object(fields) if fields.len() == 2 => (
            fields.get("item")?.as_str()?,
            Some(fields.get("components")?.as_object()?),
        ),
        _ => return None,
    };
    let id = format!("{namespace}:{path}");
    if !registered.contains(id.as_str()) || hidden.contains(id.as_str()) {
        return None;
    }
    let mut stack = ItemStack::new(1, Item::from_registry_key(&id)?);
    if let Some(components) = components {
        if components.is_empty()
            || serde_json::to_vec(components).ok()?.len() > MAX_ITEM_DEFINITION_BYTES
        {
            return None;
        }
        // Model IDs identify native items on the wire. Variants may only
        // provide the data used by the registered model and the owning mod.
        for (name, value) in components {
            match name.as_str() {
                "minecraft:custom_data" if creative_data_valid(value, 0) => {
                    let data = CustomDataImpl::read_data(&json_value_to_nbt(value))?;
                    let bytes = pumpkin_nbt::Nbt::from(data.data.clone()).write_canonical();
                    if crate::content::read_nbt(&bytes).as_ref() != Some(&data.data) {
                        return None;
                    }
                    stack.set_data_component(data);
                }
                "minecraft:custom_model_data" => {
                    let model: CreativeModelData = serde_json::from_value(value.clone()).ok()?;
                    if model.floats.iter().any(|v| !v.is_finite()) {
                        return None;
                    }
                    stack.set_data_component(CustomModelDataImpl {
                        floats: model.floats,
                        flags: model.flags,
                        strings: model.strings,
                        colors: model.colors,
                    });
                }
                _ => return None,
            }
        }
    }
    Some(stack)
}

fn encode_creative_catalog(items: &[ItemStack]) -> io::Result<Option<Vec<u8>>> {
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() > MAX_CREATIVE_ENTRIES {
        tracing::warn!("moddedmc: creative catalog exceeds the item limit");
        return Ok(None);
    }
    let mut bytes = Vec::new();
    bytes
        .write_var_int(&VarInt(
            i32::try_from(items.len()).map_err(io::Error::other)?,
        ))
        .map_err(io::Error::other)?;
    let mut entry = Vec::new();
    for stack in items {
        entry.clear();
        ItemStackSerializer(Cow::Borrowed(stack))
            .write_untrusted_with_version(&mut entry, &CURRENT_MC_VERSION)
            .map_err(io::Error::other)?;
        bytes
            .write_var_int(&VarInt(
                i32::try_from(entry.len()).map_err(io::Error::other)?,
            ))
            .map_err(io::Error::other)?;
        bytes.extend_from_slice(&entry);
        if bytes.len() > MAX_CREATIVE_BYTES {
            tracing::warn!("moddedmc: creative catalog exceeds the byte limit");
            return Ok(None);
        }
    }
    Ok(Some(bytes))
}

#[test]
fn creative_variants_preserve_custom_data_and_model_flags_on_the_wire()
-> Result<(), Box<dyn std::error::Error>> {
    use pumpkin_data::data_component_impl::CustomModelDataImpl;
    use pumpkin_protocol::ser::NetworkReadExt;

    let registered = HashSet::from(["minecraft:paper"]);
    let hidden = HashSet::new();
    let parse = |value: &Value| creative_stack("minecraft", value, &registered, &hidden);
    let plain = parse(&json!("paper")).ok_or("missing plain stack")?;
    let variant = parse(&json!({"item":"paper","components":{
        "minecraft:custom_data":{"age":-24000},
        "minecraft:custom_model_data":{"flags":[true]}
    }}))
    .ok_or("missing variant")?;
    let bytes = encode_creative_catalog(&[plain, variant])?.ok_or("missing catalog")?;
    let mut input = bytes.as_slice();
    assert_eq!(input.get_var_int()?.0, 2);
    for marker in [None, Some(-24000)] {
        let size = usize::try_from(input.get_var_int()?.0)?;
        let (mut entry, rest) = input.split_at_checked(size).ok_or("truncated catalog")?;
        let stack =
            ItemStackSerializer::read_untrusted_with_version(&mut entry, &CURRENT_MC_VERSION)?.0;
        assert!(entry.is_empty());
        assert_eq!(
            stack.custom_data_compound().and_then(|c| c.get_int("age")),
            marker
        );
        assert_eq!(
            stack
                .get_data_component::<CustomModelDataImpl>()
                .and_then(|m| m.flags.first().copied()),
            marker.map(|_| true)
        );
        input = rest;
    }
    assert!(input.is_empty());
    assert!(parse(&json!("apple")).is_none());
    for invalid in [
        json!({"minecraft:item_model":"example:other"}),
        json!({"minecraft:custom_model_data":{"flags":[1]}}),
        json!({"minecraft:custom_data":{"marker":null}}),
        json!({"minecraft:custom_data":{"id":u64::MAX}}),
    ] {
        assert!(parse(&json!({"item":"paper","components":invalid})).is_none());
    }
    Ok(())
}

#[test]
fn creative_visibility_preserves_visible_variants_and_refuses_listed_hidden_items()
-> Result<(), Box<dyn std::error::Error>> {
    use pumpkin_protocol::ser::NetworkReadExt;

    let items = [
        ItemAssets {
            id: "minecraft:paper".into(),
            model: "minecraft:item/paper".into(),
            gauge: None,
            energy_gauge: None,
            hide_from_creative: true,
        },
        ItemAssets {
            id: "minecraft:stick".into(),
            model: "minecraft:item/stick".into(),
            gauge: None,
            energy_gauge: None,
            hide_from_creative: false,
        },
    ];
    let registered = items.iter().map(|item| item.id.as_str()).collect();
    let hidden = hidden_creative_ids(&items);
    let variant = |item| json!({"item":item,"components":{"minecraft:custom_data":{"probe":17}}});
    let entries = [
        json!("stick"),
        json!("paper"),
        variant("paper"),
        variant("stick"),
    ];
    let none_hidden = HashSet::new();
    assert!(
        entries
            .iter()
            .all(|entry| creative_stack("minecraft", entry, &registered, &none_hidden).is_some())
    );
    let catalog = entries
        .iter()
        .filter_map(|entry| creative_stack("minecraft", entry, &registered, &hidden))
        .collect::<Vec<_>>();
    let bytes = encode_creative_catalog(&catalog)?.ok_or("missing catalog")?;
    let mut input = bytes.as_slice();
    assert_eq!(input.get_var_int()?.0, 2);
    for marker in [None, Some(17)] {
        let size = usize::try_from(input.get_var_int()?.0)?;
        let (mut entry, rest) = input.split_at_checked(size).ok_or("truncated catalog")?;
        let stack =
            ItemStackSerializer::read_untrusted_with_version(&mut entry, &CURRENT_MC_VERSION)?.0;
        assert!(entry.is_empty());
        assert_eq!(stack.item.id, Item::STICK.id);
        assert_eq!(
            stack
                .custom_data_compound()
                .and_then(|c| c.get_int("probe")),
            marker
        );
        input = rest;
    }
    assert!(input.is_empty());
    assert!(registered.contains("minecraft:paper"));
    Ok(())
}

fn block_variant(block: &Block, state: pumpkin_data::BlockStateId) -> Option<String> {
    let properties = block.properties(state)?;
    Some(
        properties
            .to_props()
            .iter()
            .map(|prop| format!("{}={}", prop.key_str(), prop.value_str()))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn stock_trapdoor_model(block: &Block, state: pumpkin_data::BlockStateId) -> Option<Value> {
    let trapdoor_model = if block == crate::content_trapdoors::CARRIER {
        Some("oxidized_copper_trapdoor")
    } else {
        crate::content_ladders::CARRIERS
            .iter()
            .find(|(carrier, _)| *carrier == block)
            .map(|(_, stock)| stock.name)
    };
    if let Some(trapdoor_model) = trapdoor_model {
        use pumpkin_data::block_properties::{Half, HorizontalFacing, OakTrapdoorLikeProperties};
        let props = OakTrapdoorLikeProperties::from_state_id(state);
        let part = if props.open {
            "open"
        } else if props.half == Half::Top {
            "top"
        } else {
            "bottom"
        };
        let y = if props.open {
            match props.facing {
                HorizontalFacing::North => 0,
                HorizontalFacing::East => 90,
                HorizontalFacing::South => 180,
                HorizontalFacing::West => 270,
            }
        } else {
            0
        };
        return Some(json!({"model": format!("minecraft:block/{trapdoor_model}_{part}"), "y": y}));
    }
    None
}

fn stock_calibrated_sculk_model(variant: &str) -> Value {
    let mut inactive = false;
    let mut rotation = 0;
    for prop in variant.split(',') {
        match prop {
            "sculk_sensor_phase=inactive" => inactive = true,
            "facing=east" => rotation = 90,
            "facing=south" => rotation = 180,
            "facing=west" => rotation = 270,
            _ => {}
        }
    }
    let model = if inactive {
        "minecraft:block/calibrated_sculk_sensor_inactive"
    } else {
        "minecraft:block/calibrated_sculk_sensor_active"
    };
    json!({"model": model, "y": rotation})
}

fn stock_dispenser_model(block: &Block, variant: &str) -> Option<Value> {
    if block != &Block::DISPENSER && block != &Block::DROPPER {
        return None;
    }
    // Vanilla 26.3 uses a separate vertical model and ignores triggered.
    let base = format!("minecraft:block/{}", block.name);
    match variant
        .split(',')
        .find_map(|prop| prop.strip_prefix("facing="))?
    {
        "down" => Some(json!({"model": format!("{base}_vertical"), "x": 180})),
        "up" => Some(json!({"model": format!("{base}_vertical")})),
        "north" => Some(json!({"model": base})),
        "east" => Some(json!({"model": base, "y": 90})),
        "south" => Some(json!({"model": base, "y": 180})),
        "west" => Some(json!({"model": base, "y": 270})),
        _ => None,
    }
}

fn stock_carrier_model(block: &Block, state: pumpkin_data::BlockStateId, variant: &str) -> Value {
    if let Some(model) = stock_dispenser_model(block, variant) {
        return model;
    }
    if let Some((model, y)) = crate::content_doors::stock_model(block, state) {
        return json!({"model": model, "y": y});
    }
    if let Some(model) = stock_trapdoor_model(block, state) {
        return model;
    }
    if let Some(model) = crate::content_slab::carrier_model(block, variant) {
        return json!({"model": model});
    }
    if let Some((model, x, y)) = crate::content_stairs::carrier_model(block, state) {
        return json!({"model": model, "x": x, "y": y, "uvlock": x != 0 || y != 0});
    }
    if block == &Block::TRIPWIRE {
        use pumpkin_data::block_properties::TripwireProperties;
        // Indexed by north, east, south and west, matching the 26.3 blockstate.
        const MODELS: [(&str, i32); 16] = [
            ("ns", 0),
            ("n", 0),
            ("n", 90),
            ("ne", 0),
            ("n", 180),
            ("ns", 0),
            ("ne", 90),
            ("nse", 0),
            ("n", 270),
            ("ne", 270),
            ("ns", 90),
            ("nse", 270),
            ("ne", 180),
            ("nse", 180),
            ("nse", 90),
            ("nsew", 0),
        ];
        let properties = TripwireProperties::from_state_id(state);
        let mask = usize::from(properties.north)
            | (usize::from(properties.east) << 1)
            | (usize::from(properties.south) << 2)
            | (usize::from(properties.west) << 3);
        let (part, y) = MODELS[mask];
        let attached = if properties.attached { "attached_" } else { "" };
        return json!({"model": format!("minecraft:block/tripwire_{attached}{part}"), "y": y});
    }
    if block == &Block::SCULK_SENSOR {
        use pumpkin_data::block_properties::{SculkSensorPhase, SculkSensorProperties};
        let properties = SculkSensorProperties::from_state_id(state);
        let model = if properties.sculk_sensor_phase == SculkSensorPhase::Inactive {
            "minecraft:block/sculk_sensor_inactive"
        } else {
            "minecraft:block/sculk_sensor_active"
        };
        return json!({"model": model});
    }
    if block == &Block::DAYLIGHT_DETECTOR {
        use pumpkin_data::block_properties::DaylightDetectorProperties;
        let model = if DaylightDetectorProperties::from_state_id(state).inverted {
            "minecraft:block/daylight_detector_inverted"
        } else {
            "minecraft:block/daylight_detector"
        };
        return json!({"model": model});
    }
    if block == &Block::CALIBRATED_SCULK_SENSOR {
        return stock_calibrated_sculk_model(variant);
    }
    if block == &Block::CAVE_VINES {
        let model = if variant.split(',').any(|prop| prop == "berries=true") {
            "minecraft:block/cave_vines_lit"
        } else {
            "minecraft:block/cave_vines"
        };
        return json!({"model": model});
    }
    if block == &Block::FARMLAND {
        let model = if variant.split(',').any(|prop| prop == "moisture=7") {
            "minecraft:block/farmland_moist"
        } else {
            "minecraft:block/farmland"
        };
        return json!({"model": model});
    }
    if block == &Block::BEEHIVE || block == &Block::BEE_NEST {
        let mut honey = false;
        let mut rotation = 0;
        for prop in variant.split(',') {
            match prop {
                "honey_level=5" => honey = true,
                "facing=east" => rotation = 90,
                "facing=south" => rotation = 180,
                "facing=west" => rotation = 270,
                _ => {}
            }
        }
        let fill = if honey { "honey" } else { "empty" };
        json!({"model": format!("minecraft:block/{}_{fill}", block.name), "y": rotation})
    } else {
        // Note blocks and targets each draw the same model at every power value.
        json!({"model": format!("minecraft:block/{}", block.name)})
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct LocalAssets {
    textures: BTreeSet<String>,
    texture_aliases: BTreeMap<String, String>,
    legacy_signs: BTreeSet<String>,
    atlas_sprites: BTreeMap<String, BTreeSet<String>>,
    translations: BTreeSet<String>,
    item_translations: bool,
    word_lists: BTreeSet<String>,
    equipment_overlays: bool,
    fixed_tripwire_blocks: BTreeSet<String>,
    dual_tool_wood_blocks: BTreeSet<String>,
    dispenser_mining_blocks: BTreeSet<String>,
    brewing_stand_mining_blocks: BTreeSet<String>,
}

impl LocalAssets {
    fn invalid_for(&self, namespace: &str) -> bool {
        let valid_texture = |path: &str| valid_texture_path(namespace, path);
        !valid_declared_blocks(namespace, &self.fixed_tripwire_blocks)
            || !valid_declared_blocks(namespace, &self.dual_tool_wood_blocks)
            || !valid_declared_blocks(namespace, &self.dispenser_mining_blocks)
            || !valid_declared_blocks(namespace, &self.brewing_stand_mining_blocks)
            || self.textures.len() > 2048
            || self.texture_aliases.len() > 256
            || self.legacy_signs.len() > 64
            || self
                .legacy_signs
                .iter()
                .any(|wood| !valid_model(&format!("{namespace}:{wood}")))
            || self.translations.len() > 256
            || self.word_lists.len() > 256
            || self
                .word_lists
                .iter()
                .any(|name| !valid_word_list(namespace, name))
            || self.textures.iter().any(|texture| !valid_texture(texture))
            || self
                .texture_aliases
                .iter()
                .any(|(target, source)| !valid_texture(target) || !valid_texture(source))
            || self.atlas_sprites.iter().any(|(atlas, sprites)| {
                !matches!(
                    atlas.as_str(),
                    "blocks" | "chests" | "shulker_boxes" | "decorated_pot" | "gui"
                ) || sprites.len() > 256
                    || sprites.iter().any(|sprite| {
                        !valid_model(&format!("{namespace}:{sprite}"))
                            || !self.textures.contains(&format!("textures/{sprite}.png"))
                    })
            })
            || self.translations.iter().any(|key| {
                key.len() > 128
                    || (key.split('.').nth(1) != Some(namespace)
                        && key.split('.').next() != Some(namespace))
            })
    }
}

type MultipartNativeValues = BTreeMap<String, BTreeSet<String>>;

enum MultipartSource {
    Present(content_multipart::Multipart),
    Absent,
    Invalid,
}

impl MultipartSource {
    fn use_registered_fallback(&self, flags: Option<u64>, native: bool) -> bool {
        match self {
            Self::Present(_) => flags.is_some_and(|flags| flags == 0 || native),
            Self::Absent => true,
            Self::Invalid => false,
        }
    }
}

struct ModelTextureSummary {
    parent: Option<String>,
    textures: Vec<(String, Option<String>)>,
}

impl ModelTextureSummary {
    fn from_value(model: &Value) -> Self {
        let parent = model
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let textures = model
            .get("textures")
            .and_then(Value::as_object)
            .map_or_default(|textures| {
                textures
                    .iter()
                    .map(|(name, value)| (name.clone(), value.as_str().map(str::to_owned)))
                    .collect()
            });
        Self { parent, textures }
    }
}

#[derive(Default)]
struct Pack {
    files: BTreeMap<String, Vec<u8>>,
    fixed_tripwire_blocks: BTreeSet<String>,
    dual_tool_wood_blocks: BTreeSet<String>,
    dispenser_mining_blocks: BTreeSet<String>,
    brewing_stand_mining_blocks: BTreeSet<String>,
    jars: HashMap<String, Option<AssetJar>>,
    jar_namespaces: JarNamespaces,
    missing: bool,
    missing_optional_assets: BTreeMap<String, usize>,
    visited: HashSet<String>,
    /// Fast zero-alloc cache of models resolved successfully from input assets.
    /// A failed lookup may later be fulfilled by a generated model in `files`.
    resolved_models: HashSet<String>,
    model_scale_prefixes: HashMap<String, Vec<String>>,
    half_size_models: HashSet<String>,
    /// Cached parent/texture metadata for resolved models so `ensure_model_particle` avoids
    /// deep-cloning geometry and re-parsing parent model JSONs from `files`.
    model_textures: HashMap<String, ModelTextureSummary>,
    /// Shipped files read ahead of the build, taken on their first read.
    prefetched: HashMap<String, Vec<u8>>,
    /// Prefetched models already parsed and UV-normalized in parallel across CPU cores.
    prefetched_models: HashMap<String, Value>,
    /// Keys confirmed absent from both shipped roots and mod jars during prefetch.
    prefetched_absent: HashSet<String>,
}

pub struct HashedPackFile {
    pub path: String,
    pub digest: [u8; 32],
    pub size: usize,
}

type CarrierModels<'a> = BTreeMap<Arc<str>, (&'a str, i16, i16, bool)>;

/// Enumerate model leaves, not arbitrary strings under case selectors, tint
/// payloads or special renderers. Leave the emitted descriptor structurally
/// unchanged except for the normal missing-model fallback.
fn resolve_display_model(
    node: &mut Value,
    depth: usize,
    remaining: &mut usize,
    resolve: &mut impl FnMut(&str) -> String,
) -> bool {
    if depth > MAX_ITEM_DEFINITION_DEPTH || *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    let leaf_key = match node.get("type").and_then(Value::as_str) {
        Some("minecraft:model") => Some("model"),
        Some("minecraft:special") => Some("base"),
        _ => None,
    };
    if let Some(key) = leaf_key {
        if let Some(value) = node.get_mut(key)
            && let Some(id) = value.as_str()
        {
            *value = Value::String(resolve(id));
        }
        return true;
    }
    let mut child = |next: &mut Value| resolve_display_model(next, depth + 1, remaining, resolve);
    match node.get("type").and_then(Value::as_str) {
        Some("minecraft:composite") => {
            return node
                .get_mut("models")
                .and_then(Value::as_array_mut)
                .is_none_or(|models| models.iter_mut().all(child));
        }
        Some("minecraft:condition") => {
            for key in ["on_true", "on_false"] {
                if !node.get_mut(key).is_none_or(&mut child) {
                    return false;
                }
            }
        }
        Some("minecraft:select" | "minecraft:range_dispatch") => {
            let key = if node["type"] == "minecraft:select" {
                "cases"
            } else {
                "entries"
            };
            if let Some(cases) = node.get_mut(key).and_then(Value::as_array_mut) {
                for case in cases {
                    if !case.get_mut("model").is_none_or(&mut child) {
                        return false;
                    }
                }
            }
            return node.get_mut("fallback").is_none_or(child);
        }
        // Custom model schemas are still emitted as authored; their opaque
        // payload is not a source of asset paths.
        _ => {}
    }
    true
}

#[test]
fn display_trees_include_all_nested_model_leaves() -> io::Result<()> {
    let create: Value = serde_json::from_str(include_str!(
        "../../../mods/create/resources/assets/create/moddedmc/display_parts.json"
    ))?;
    let quark: Value = serde_json::from_str(include_str!(
        "../../../mods/quark/resources/assets/quark/moddedmc/display_parts.json"
    ))?;
    let storage: Value = serde_json::from_str(include_str!(
        "../../../mods/sophisticated-storage/resources/assets/sophisticatedstorage/moddedmc/display_parts.json"
    ))?;
    let regions = storage["barrel/materials"]["model"]["models"]
        .as_array()
        .ok_or_else(|| io::Error::other("missing barrel regions"))?;
    let mut materials = Vec::new();
    for region in regions {
        let cases = region["cases"]
            .as_array()
            .ok_or_else(|| io::Error::other("missing barrel selector cases"))?;
        for leaf in cases
            .iter()
            .map(|case| &case["model"])
            .chain([&region["fallback"]])
        {
            if leaf["type"] == "minecraft:empty" {
                continue;
            }
            materials.push(
                leaf["model"]
                    .as_str()
                    .ok_or_else(|| io::Error::other("missing barrel material model"))?,
            );
        }
    }
    for (catalog, key, roots) in [
        (&create, "chest/single", Vec::new()),
        (
            &quark,
            "tiny_potato/fallback/default",
            vec!["quark:tiny_potato/halloween", "quark:tiny_potato/default"],
        ),
        (&storage, "barrel/materials", materials),
    ] {
        let mut pack = Pack::default();
        for id in &roots {
            let (namespace, name) = id
                .split_once(':')
                .ok_or_else(|| io::Error::other("expected namespaced model"))?;
            pack.prefetched.insert(
                format!("assets/{namespace}/models/{name}.json"),
                serde_json::to_vec(
                    &json!({"textures":{"particle":format!("{namespace}:block/test")}}),
                )?,
            );
            pack.prefetched.insert(
                format!("assets/{namespace}/textures/block/test.png"),
                vec![101],
            );
        }
        let mut definition = catalog[key].clone();
        assert!(definition["model"].is_object());
        let path = "assets/demo/items/moddedmc/parts/test.json";
        pack.display_item_tree(path, &mut definition)?;
        assert_eq!(
            serde_json::from_slice::<Value>(&pack.files[path])?,
            catalog[key]
        );
        for id in roots {
            let (namespace, name) = id
                .split_once(':')
                .ok_or_else(|| io::Error::other("expected namespaced model"))?;
            assert!(
                pack.files
                    .contains_key(&format!("assets/{namespace}/models/{name}.json")),
                "missing nested model {id} for {key}"
            );
            assert_eq!(
                pack.files
                    .get(&format!("assets/{namespace}/textures/block/test.png"))
                    .map(Vec::as_slice),
                Some([101].as_slice())
            );
        }
    }
    Ok(())
}

#[test]
fn display_tree_visits_conditions_and_ranges_without_interpreting_custom_data() {
    let mut tree = json!({
        "type": "minecraft:condition",
        "property": "minecraft:custom_model_data",
        "on_true": {
            "type": "minecraft:range_dispatch",
            "property": "minecraft:custom_model_data",
            "entries": [
                {"threshold": 1.0, "model": {"type": "minecraft:model", "model": "example:item/filled"}}
            ],
            "fallback": {"type": "minecraft:special", "base": "example:item/empty",
                         "model": {"type": "example:paired", "model": "example:not_a_declared_leaf"}},
        },
        "on_false": {"type": "minecraft:model", "model": "example:item/unbound"}
    });
    let original = tree.clone();
    let mut seen = Vec::new();
    let mut remaining = MAX_DISPLAY_MODEL_NODES;
    assert!(resolve_display_model(
        &mut tree,
        0,
        &mut remaining,
        &mut |id| {
            seen.push(id.to_owned());
            id.to_owned()
        }
    ));
    assert_eq!(tree, original);
    assert_eq!(
        seen,
        [
            "example:item/filled",
            "example:item/empty",
            "example:item/unbound"
        ]
    );
    assert!(!resolve_display_model(
        &mut tree,
        0,
        &mut 2,
        &mut str::to_owned
    ));
}

#[cfg(test)]
mod rig_equipment_tests {
    use super::*;

    const DESCRIPTOR: &str = "assets/qa_dragon/moddedmc/rigs/body.json";
    const SADDLE: &str = "assets/qa_gear/textures/entity/saddle.png";
    const CHEST: &str = "assets/qa_gear/textures/entity/chest.png";

    fn rig_fixture(layers: &Value) -> (Pack, Vec<u8>) {
        let mut pack = Pack::default();
        for (path, bytes) in [
            (
                "assets/qa_dragon/geckolib/models/body.geo.json",
                b"model".as_slice(),
            ),
            (
                "assets/qa_dragon/geckolib/animations/body.animation.json",
                b"motion",
            ),
            ("assets/qa_dragon/textures/entity/base.png", b"base"),
            (SADDLE, b"source saddle"),
            (CHEST, b"source chest"),
        ] {
            pack.prefetched.insert(path.into(), bytes.into());
        }
        let descriptor = json!({
            "geometry": "qa_dragon:body",
            "animations": "qa_dragon:body",
            "texture": "qa_dragon:textures/entity/base.png",
            "equipment_layers": layers,
        });
        (pack, descriptor.to_string().into_bytes())
    }

    #[test]
    fn membrane_is_delivered_only_from_the_rigs_own_namespace() -> io::Result<()> {
        for (id, available, expected) in [
            ("qa_dragon:membranes/entity/wing.json", true, true),
            ("qa_dragon:membranes/entity/wing.json", false, false),
            ("qa_gear:membranes/entity/wing.json", true, false),
            ("qa_dragon:models/entity/wing.json", true, false),
        ] {
            let (mut pack, bytes) = rig_fixture(&json!([]));
            let mut definition: Value = serde_json::from_slice(&bytes)?;
            definition["membrane"] = json!(id);
            let key = format!("assets/{}", id.replace(':', "/"));
            if available {
                pack.prefetched.insert(key.clone(), b"source wing".to_vec());
            }
            pack.rig_bytes(
                "qa_dragon",
                DESCRIPTOR.into(),
                serde_json::to_vec(&definition)?,
            );
            assert_eq!(pack.missing, !expected, "{id}");
            assert_eq!(pack.files.contains_key(DESCRIPTOR), expected, "{id}");
            assert_eq!(
                pack.files.get(&key).map(Vec::as_slice),
                expected.then_some(b"source wing".as_slice()),
                "{id}"
            );
        }
        Ok(())
    }

    #[test]
    fn equipment_layers_reach_the_resource_zip_even_without_texture_aliases() -> io::Result<()> {
        let (mut pack, bytes) = rig_fixture(&json!([
            "qa_gear:textures/entity/saddle.png",
            "qa_gear:textures/entity/chest.png"
        ]));
        pack.rig_bytes("qa_dragon", DESCRIPTOR.into(), bytes.clone());
        assert!(!pack.missing);
        let mut zip = ZipArchive::new(pack.write_zip(io::Cursor::new(Vec::new()))?)?;
        for (path, expected) in [
            (DESCRIPTOR, bytes.as_slice()),
            (SADDLE, b"source saddle".as_slice()),
            (CHEST, b"source chest".as_slice()),
        ] {
            let mut actual = Vec::new();
            zip.by_name(path)?.read_to_end(&mut actual)?;
            assert_eq!(actual, expected);
        }
        Ok(())
    }

    #[test]
    fn unresolved_or_malformed_equipment_never_publishes_a_partial_rig() {
        for layers in [
            json!("qa_gear:textures/entity/saddle.png"),
            json!(["qa_gear:textures/entity/saddle.png", 2]),
            json!([
                "qa_gear:textures/entity/saddle.png",
                "qa_gear:textures/entity/missing.png"
            ]),
            json!(["qa_gear:models/item/saddle.json"]),
            json!(["qa_gear:textures/entity/saddle.PNG"]),
            json!(["textures/../entity/saddle.png"]),
        ] {
            let (mut pack, bytes) = rig_fixture(&layers);
            pack.rig_bytes("qa_dragon", DESCRIPTOR.into(), bytes);
            assert!(pack.missing);
            assert!(pack.files.is_empty());
        }
    }

    #[test]
    fn optional_rider_hud_missing_sprite_does_not_hide_a_valid_rig() -> serde_json::Result<()> {
        for good in [false, true] {
            let (mut pack, base) = rig_fixture(&json!([]));
            let mut definition: Value = serde_json::from_slice(&base)?;
            let pixels = "assets/qa_dragon/textures/gui/mount.png";
            let hud = if good {
                json!({"sprites":{"base":"qa_dragon:textures/gui/mount.png"}})
            } else {
                json!({"sprites":{"base":"qa_dragon:textures/gui/mount.png","overlay":"invalid"}})
            };
            definition["ability_hud"] = hud;
            pack.prefetched
                .insert(pixels.to_string(), b"source pixels".to_vec());
            pack.rig_bytes(
                "qa_dragon",
                DESCRIPTOR.into(),
                serde_json::to_vec(&definition)?,
            );
            assert_eq!(pack.missing, !good);
            assert!(pack.files.contains_key(DESCRIPTOR));
            assert!(
                pack.files
                    .contains_key("assets/qa_dragon/textures/entity/base.png")
            );
            assert_eq!(pack.files.contains_key(pixels), good);
        }
        Ok(())
    }

    #[test]
    fn repeated_equipment_and_stock_textures_do_not_require_extra_asset_reads() {
        let (mut pack, bytes) = rig_fixture(&json!([
            "qa_dragon:textures/entity/base.png",
            "textures/entity/boat/oak.png"
        ]));
        pack.rig_bytes("qa_dragon", DESCRIPTOR.into(), bytes);
        assert!(!pack.missing);
        assert_eq!(pack.files.len(), 4);
        assert!(pack.files.contains_key(DESCRIPTOR));
    }
}

#[test]
fn directional_container_carriers_keep_stock_rotations_and_claimed_models() -> io::Result<()> {
    for block in [&Block::DROPPER, &Block::DISPENSER] {
        let mut pack = Pack::default();
        let path = format!("assets/minecraft/blockstates/{}.json", block.name);
        let base = format!("minecraft:block/{}", block.name);
        let expected = [
            (
                "down",
                json!({"model": format!("{base}_vertical"), "x": 180}),
            ),
            ("up", json!({"model": format!("{base}_vertical")})),
            ("north", json!({"model": base})),
            ("east", json!({"model": base, "y": 90})),
            ("south", json!({"model": base, "y": 180})),
            ("west", json!({"model": base, "y": 270})),
        ];
        let find_key = |facing: &str, triggered: bool| {
            let facing = format!("facing={facing}");
            let triggered = format!("triggered={triggered}");
            block
                .states
                .iter()
                .filter_map(|state| block_variant(block, state.id))
                .find(|key| {
                    key.split(',').any(|part| part == facing)
                        && key.split(',').any(|part| part == triggered)
                })
                .ok_or_else(|| io::Error::other("missing generated vanilla variant"))
        };
        pack.carrier_variants(block, CarrierModels::new())?;
        let stock: Value = serde_json::from_slice(&pack.files[&path])?;
        let variants = stock["variants"]
            .as_object()
            .ok_or_else(|| io::Error::other("expected variant object"))?;
        assert_eq!(variants.len(), 12);
        for (facing, model) in &expected {
            for triggered in [false, true] {
                assert_eq!(variants[&find_key(facing, triggered)?], *model);
            }
        }

        let claimed = find_key("up", true)?;
        let custom = "example:block/claimed";
        pack.carrier_variants(
            block,
            CarrierModels::from([(Arc::from(claimed.as_str()), (custom, 270, 90, true))]),
        )?;
        let document: Value = serde_json::from_slice(&pack.files[&path])?;
        let mut expected_variants = variants.clone();
        expected_variants.insert(
            claimed,
            json!({"model": custom, "x": 270, "y": 90, "uvlock": true}),
        );
        assert_eq!(document["variants"], Value::Object(expected_variants));
    }
    Ok(())
}

fn cached_variant(
    keys: &mut HashMap<BlockStateId, Option<Arc<str>>>,
    state: BlockStateId,
) -> Option<Arc<str>> {
    keys.entry(state)
        .or_insert_with(|| block_variant(state.to_block(), state).map(Arc::from))
        .clone()
}

fn valid_texture_path(namespace: &str, texture: &str) -> bool {
    texture.starts_with("textures/")
        && std::path::Path::new(texture)
            .extension()
            .is_some_and(|ext| ext == "png")
        && valid_model(&format!("{namespace}:{texture}"))
}

fn valid_declared_blocks(namespace: &str, paths: &BTreeSet<String>) -> bool {
    paths.len() <= 256
        && paths
            .iter()
            .all(|path| valid_model(&format!("{namespace}:{path}")))
}

/// Carriers whose native shape or movement can differ from the stock wire.
/// Comparator output's daylight-detector carrier has stock height 6/16.
fn logical_carrier_shape_options(
    carrier: BlockStateId,
    full_cube: bool,
    assets: &StateAssets,
    player_restitution: Option<u64>,
) -> Option<(bool, bool)> {
    let carrier = carrier.to_block();
    let non_cube = crate::content::is_non_cube_ordinary_carrier(carrier);
    let door = crate::content_doors::CARRIERS
        .iter()
        .any(|(door, _)| *door == carrier);
    let comparator_carrier = carrier == &Block::DAYLIGHT_DETECTOR;
    (full_cube
        || non_cube
        || door
        || assets.multipart
        || comparator_carrier
        || assets.player_collision.is_some()
        || player_restitution.is_some())
    .then_some((non_cube, comparator_carrier))
}

/// Only registered native logical states with an explicitly reserved wire need the prediction override.
fn record_fixed_tripwire(
    states: &mut BTreeSet<u32>,
    declared: bool,
    entry: &pumpkin_data::content::StateEntry<'_>,
) {
    if declared
        && entry.carrier.to_block() == &Block::TRIPWIRE
        && entry.carrier.vanilla_view() != entry.carrier
    {
        states.insert(entry.state.id.as_u32());
    }
}

// Tripwire breaks on the initial attack. A wool template needs the normal finish packet.
fn wool_mining_template(physical: &Block, hardness: f32, tool_required: bool) -> bool {
    use pumpkin_data::tag::Taggable;

    hardness.to_bits() == Block::WHITE_WOOL.hardness.to_bits()
        && tool_required == Block::WHITE_WOOL.default_state.tool_required()
        && physical.has_tag(&pumpkin_data::tag::Block::MINECRAFT_WOOL)
}

#[test]
fn wool_mining_requires_the_original_material_and_tool_rules() {
    let wool = &Block::RED_WOOL;
    let tool = wool.default_state.tool_required();
    assert!(wool_mining_template(wool, wool.hardness, tool));
    assert!(!wool_mining_template(wool, 0.0, tool));
    assert!(!wool_mining_template(wool, wool.hardness, !tool));
    assert!(!wool_mining_template(&Block::STONE, wool.hardness, tool));
}

fn registered_mining_material(block: &Block) -> HashSet<u16> {
    pumpkin_data::content::mining_materials()
        .filter_map(|(id, donor)| (donor == block.id.as_u16()).then_some(id))
        .collect()
}

/// Export tool rules only for reserved carriers with matching physical templates.
struct CarrierMining {
    chest_materials: HashSet<u16>,
    chest: Vec<u32>,
    wool: Vec<u32>,
}

impl CarrierMining {
    fn new() -> Self {
        Self {
            chest_materials: registered_mining_material(&Block::CHEST),
            chest: Vec::new(),
            wool: Vec::new(),
        }
    }

    fn record(&mut self, entry: &pumpkin_data::content::StateEntry<'_>) {
        if entry.carrier.vanilla_view() == entry.carrier {
            return;
        }
        let carrier = entry.carrier.to_block();
        let id = entry.state.id.as_u32();
        let chest = Block::CHEST.default_state;
        if self.chest_materials.contains(&entry.block.id.as_u16())
            && entry.physical_state.to_block() == &Block::CHEST
            && (carrier == &Block::TRIPWIRE
                || carrier == &Block::SCULK_SENSOR
                || carrier == &Block::CALIBRATED_SCULK_SENSOR)
            && entry.block.hardness.to_bits() == Block::CHEST.hardness.to_bits()
            && entry.state.tool_required() == chest.tool_required()
        {
            self.chest.push(id);
        } else if carrier == &Block::TRIPWIRE
            && wool_mining_template(
                entry.physical_state.to_block(),
                entry.block.hardness,
                entry.state.tool_required(),
            )
        {
            self.wool.push(id);
        }
    }
}

/// A declared ordinary Dispenser material uses its actual native default
/// hardness/harvest requirement rather than a reserved visual wire's mining.
fn dispenser_mining_wire(entry: &pumpkin_data::content::StateEntry<'_>) -> bool {
    let donor = Block::DISPENSER.default_state;
    entry.physical_state.to_block() == &Block::DISPENSER
        && entry.carrier.to_block() != &Block::DISPENSER
        && entry.carrier.vanilla_view() != entry.carrier
        && entry.block.hardness.to_bits() == Block::DISPENSER.hardness.to_bits()
        && entry.state.tool_required() == donor.tool_required()
}

/// Dry cauldron and wet slab collision templates do not describe mining.
fn brewing_stand_mining_wire(entry: &pumpkin_data::content::StateEntry<'_>) -> bool {
    brewing_stand_mining_matches(
        entry.physical_state.to_block(),
        entry.carrier.to_block(),
        entry.carrier.vanilla_view() != entry.carrier,
        entry.block.hardness,
        entry.state.tool_required(),
    )
}

fn brewing_stand_mining_matches(
    template: &Block,
    carrier: &Block,
    reserved: bool,
    hardness: f32,
    tool_required: bool,
) -> bool {
    let donor = Block::BREWING_STAND.default_state;
    (template == &Block::CAULDRON || template == &Block::STONE_SLAB)
        && carrier == &Block::TRIPWIRE
        && reserved
        && hardness.to_bits() == Block::BREWING_STAND.hardness.to_bits()
        && tool_required == donor.tool_required()
}

#[test]
fn brewing_stand_mining_requires_matching_physical_state_and_reserved_wire() {
    let donor = Block::BREWING_STAND.default_state;
    assert_eq!(Block::BREWING_STAND.hardness.to_bits(), 0.5f32.to_bits());
    assert!(!donor.tool_required());
    let matches = brewing_stand_mining_matches;
    for template in [&Block::CAULDRON, &Block::STONE_SLAB] {
        assert!(matches(
            template,
            &Block::TRIPWIRE,
            true,
            Block::BREWING_STAND.hardness,
            donor.tool_required()
        ));
        assert!(!matches(
            template,
            &Block::TRIPWIRE,
            false,
            Block::BREWING_STAND.hardness,
            donor.tool_required()
        ));
        assert!(!matches(
            template,
            &Block::SCULK_SENSOR,
            true,
            Block::BREWING_STAND.hardness,
            donor.tool_required()
        ));
        assert!(!matches(
            template,
            &Block::TRIPWIRE,
            true,
            Block::BREWING_STAND.hardness + 1.5,
            donor.tool_required()
        ));
        assert!(!matches(
            template,
            &Block::TRIPWIRE,
            true,
            Block::BREWING_STAND.hardness,
            !donor.tool_required()
        ));
    }
    assert!(!matches(
        &Block::STONE,
        &Block::TRIPWIRE,
        true,
        Block::BREWING_STAND.hardness,
        donor.tool_required()
    ));
}

#[test]
fn brewing_stand_mining_descriptor_is_local_and_optional() -> serde_json::Result<()> {
    let legacy: LocalAssets = serde_json::from_str(r#"{"dispenser_mining_blocks":["dispenser"]}"#)?;
    assert!(legacy.brewing_stand_mining_blocks.is_empty());
    assert!(!legacy.invalid_for("example"));
    let declared: LocalAssets =
        serde_json::from_str(r#"{"brewing_stand_mining_blocks":["cooking_pot"]}"#)?;
    assert_eq!(
        declared.brewing_stand_mining_blocks,
        BTreeSet::from(["cooking_pot".to_owned()])
    );
    assert!(!declared.invalid_for("farmersdelight"));
    let foreign: LocalAssets =
        serde_json::from_str(r#"{"brewing_stand_mining_blocks":["minecraft:tripwire"]}"#)?;
    assert!(foreign.invalid_for("farmersdelight"));
    let oversized = LocalAssets {
        brewing_stand_mining_blocks: (0..257).map(|i| format!("pot_{i}")).collect(),
        ..LocalAssets::default()
    };
    assert!(oversized.invalid_for("farmersdelight"));
    Ok(())
}

/// A pack can move the same logical body between reserved wire families (including at a
/// saved allocation). Bind its declared material to the wire actually issued to this state.
fn dual_tool_wood_wire(entry: &pumpkin_data::content::StateEntry<'_>) -> bool {
    let donor = Block::STRIPPED_SPRUCE_WOOD.default_state;
    entry.physical_state.to_block() == &Block::OAK_PLANKS
        && entry.carrier.vanilla_view() != entry.carrier
        && entry.block.hardness.to_bits() == Block::STRIPPED_SPRUCE_WOOD.hardness.to_bits()
        && entry.state.tool_required() == donor.tool_required()
}

/// Keep the declared host material, matching native donor and actual issued wire together.
struct DeclaredMiningWire<'a> {
    declared: &'a BTreeSet<String>,
    registered: HashSet<u16>,
    matches_wire: fn(&pumpkin_data::content::StateEntry<'_>) -> bool,
    states: BTreeMap<u32, u16>,
}
impl<'a> DeclaredMiningWire<'a> {
    fn new(
        declared: &'a BTreeSet<String>,
        donor: &Block,
        matches_wire: fn(&pumpkin_data::content::StateEntry<'_>) -> bool,
    ) -> Self {
        Self {
            declared,
            registered: registered_mining_material(donor),
            matches_wire,
            states: BTreeMap::new(),
        }
    }

    fn matches_block(&self, name: &str, id: u16) -> bool {
        self.declared.contains(name) && self.registered.contains(&id)
    }

    fn record(&mut self, selected: bool, entry: &pumpkin_data::content::StateEntry<'_>) {
        if selected && (self.matches_wire)(entry) {
            self.states
                .insert(entry.state.id.as_u32(), entry.carrier.as_u16());
        }
    }
}

type ShapeBoxes = Vec<[f64; 6]>;
const FULL_CARRIER_BOX: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
const MAX_SHAPE_BOXES: usize = 32;

#[derive(Clone, Default, Eq, Hash, PartialEq)]
struct ShapeKey {
    outline: Vec<[u64; 6]>,
    collision: Vec<[u64; 6]>,
    player_collision: Option<Vec<[u64; 6]>>,
    player_restitution: Option<u64>,
}

pub fn shape_box_bits(b: pumpkin_util::math::boundingbox::BoundingBox) -> [u64; 6] {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
}

impl ShapeKey {
    fn read(
        &mut self,
        state: &BlockState,
        player_collision: Option<&[[u64; 6]]>,
        player_restitution: Option<u64>,
    ) -> bool {
        self.outline.clear();
        self.collision.clear();
        self.player_collision = player_collision.map(<[_]>::to_vec);
        self.player_restitution = player_restitution;
        self.outline.extend(
            state
                .get_block_selection_shapes()
                .take(MAX_SHAPE_BOXES + 1)
                .map(shape_box_bits),
        );
        self.collision.extend(
            state
                .get_block_collision_shapes()
                .take(MAX_SHAPE_BOXES + 1)
                .map(shape_box_bits),
        );
        self.outline.len() <= MAX_SHAPE_BOXES
            && self.collision.len() <= MAX_SHAPE_BOXES
            && player_collision.is_none_or(|shape| shape.len() <= MAX_SHAPE_BOXES)
    }

    fn is_full_cube(&self) -> bool {
        let full = FULL_CARRIER_BOX.map(f64::to_bits);
        self.outline.as_slice() == [full]
            && self.collision.as_slice() == [full]
            && self.player_collision.is_none()
            && self.player_restitution.is_none()
    }

    fn catalog_index(
        &self,
        indices: &mut HashMap<Self, Option<usize>>,
        shapes: &mut Vec<Value>,
    ) -> Option<usize> {
        if let Some(&index) = indices.get(self) {
            return index;
        }
        let index = self.catalog_entry().map(|shape| {
            let index = shapes.len();
            shapes.push(shape);
            index
        });
        indices.insert(self.clone(), index);
        index
    }

    fn catalog_entry(&self) -> Option<Value> {
        let boxes = |bits: &[[u64; 6]]| {
            bits.iter()
                .map(|b| b.map(f64::from_bits))
                .collect::<ShapeBoxes>()
        };
        let outline = boxes(&self.outline);
        let collision = boxes(&self.collision);
        let player_collision = self.player_collision.as_deref().map(boxes);
        outline
            .iter()
            .chain(&collision)
            .chain(player_collision.iter().flatten())
            .all(|b| {
                b.iter().all(|c| c.is_finite() && (-1.0..=2.0).contains(c))
                    && (0..3).all(|i| b[i] < b[i + 3])
            })
            .then(|| {
                let mut definition = json!({ "outline": outline, "collision": collision });
                if let Some(player_collision) = player_collision {
                    definition["player_collision"] = json!(player_collision);
                }
                if let Some(bits) = self.player_restitution {
                    definition["player_restitution"] = json!(f64::from_bits(bits));
                }
                definition
            })
    }
}

#[test]
fn logical_shape_catalog_keeps_player_collision_separate_from_default_shapes() {
    let full = FULL_CARRIER_BOX.map(f64::to_bits);
    let seat = [0.0f64, 0.0, 0.0, 1.0, 3.0 / 16.0, 1.0].map(f64::to_bits);
    let base = ShapeKey {
        outline: vec![full],
        collision: vec![full],
        player_collision: None,
        player_restitution: None,
    };
    let mut thinner = base.clone();
    thinner.player_collision = Some(vec![seat]);
    let mut pass_through = base.clone();
    pass_through.player_collision = Some(Vec::new());
    let mut rebounding = thinner.clone();
    rebounding.player_restitution = Some(f64::from(0.66f32).to_bits());
    let mut indices = HashMap::new();
    let mut definitions = Vec::new();
    assert_eq!(base.catalog_index(&mut indices, &mut definitions), Some(0));
    assert_eq!(
        thinner.catalog_index(&mut indices, &mut definitions),
        Some(1)
    );
    assert_eq!(
        pass_through.catalog_index(&mut indices, &mut definitions),
        Some(2)
    );
    assert_eq!(base.catalog_index(&mut indices, &mut definitions), Some(0));
    assert!(definitions[0].get("player_collision").is_none());
    assert_eq!(definitions[1]["collision"], definitions[0]["collision"]);
    assert_eq!(definitions[1]["outline"], definitions[0]["outline"]);
    assert_eq!(definitions[1]["player_collision"][0][4], json!(3.0 / 16.0));
    assert_eq!(definitions[2]["player_collision"], json!([]));
    assert_eq!(
        rebounding.catalog_index(&mut indices, &mut definitions),
        Some(3)
    );
    assert!(definitions[1].get("player_restitution").is_none());
    assert_eq!(
        definitions[3]["player_collision"],
        definitions[1]["player_collision"]
    );
    assert_eq!(
        definitions[3]["player_restitution"],
        json!(f64::from(0.66f32))
    );
    assert!(base.is_full_cube());
    assert!(!thinner.is_full_cube());
}

#[derive(Debug, PartialEq, serde::Serialize)]
struct ExplicitCarrierShape {
    collision: ShapeBoxes,
    outline: ShapeBoxes,
}

#[derive(Default)]
struct CarrierShapeCatalog {
    candidates: BTreeMap<u16, Option<ShapeBoxes>>,
    partial: BTreeSet<u16>,
    explicit: BTreeMap<u16, Option<ExplicitCarrierShape>>,
}

impl CarrierShapeCatalog {
    fn record_full_cube(&mut self, entry: &pumpkin_data::content::StateEntry<'_>) {
        let boxes = |shape: &[pumpkin_util::math::boundingbox::BoundingBox]| {
            shape
                .iter()
                .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z])
                .collect::<ShapeBoxes>()
        };
        let collision = boxes(entry.shape);
        let explicit = entry
            .outline_shape
            .as_ref()
            .map(|outline| ExplicitCarrierShape {
                collision: collision.clone(),
                outline: boxes(outline),
            });
        self.record_explicit(entry.carrier.as_u16(), explicit);
        self.record(entry.carrier.as_u16(), collision);
    }

    fn record_explicit(&mut self, carrier: u16, shape: Option<ExplicitCarrierShape>) {
        match self.explicit.entry(carrier) {
            Entry::Vacant(entry) => {
                entry.insert(shape);
            }
            Entry::Occupied(mut entry) if *entry.get() != shape => {
                entry.insert(None);
            }
            Entry::Occupied(_) => {}
        }
    }

    fn record(&mut self, carrier: u16, boxes: ShapeBoxes) {
        let shape = (!boxes.is_empty() && !boxes.contains(&FULL_CARRIER_BOX)).then_some(boxes);
        if shape.is_some() {
            self.partial.insert(carrier);
        }
        self.candidates
            .entry(carrier)
            .and_modify(|previous| {
                if *previous != shape {
                    *previous = None;
                }
            })
            .or_insert(shape);
    }

    fn finish(self) -> BTreeMap<u16, ShapeBoxes> {
        self.candidates
            .into_iter()
            .filter(|(carrier, _)| self.partial.contains(carrier))
            .map(|(carrier, shape)| {
                // Different native shapes share this wire state. Keep vanilla selection
                // and collision while disabling its false render occlusion. Exact
                // position-specific shapes are tracked in #1370.
                (carrier, shape.unwrap_or_else(|| vec![FULL_CARRIER_BOX]))
            })
            .collect()
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum MergePart {
    Model(String),
    Face { model: String, face: ModelFace },
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum ModelFace {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

fn value_as_f64_array<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let arr = value.as_array()?;
    if arr.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(arr) {
        *slot = item.as_f64()?;
    }
    Some(out)
}

impl ModelFace {
    fn orient(self, element: &mut Value) -> Option<()> {
        let rotate = |[x, y, z]: [f64; 3]| match self {
            Self::Down => [x, 16.0 - z, y],
            Self::Up => [x, z, 16.0 - y],
            Self::North => [16.0 - x, y, 16.0 - z],
            Self::South => [x, y, z],
            Self::West => [16.0 - z, y, x],
            Self::East => [z, y, 16.0 - x],
        };
        let name = match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::North => "north",
            Self::South => "south",
            Self::West => "west",
            Self::East => "east",
        };
        let corner = |key| element.get(key).and_then(value_as_f64_array::<3>);
        let a = rotate(corner("from")?);
        let b = rotate(corner("to")?);
        if element.get("rotation").is_some() {
            return None;
        }
        let faces = element.get_mut("faces")?.as_object_mut()?;
        // A south-facing panel keeps its UV order in these six orientations.
        if faces.len() != 1 {
            return None;
        }
        let mut face = faces.remove("south")?;
        if let Some(cull) = face.get_mut("cullface") {
            if cull.as_str()? != "south" {
                return None;
            }
            *cull = json!(name);
        }
        faces.insert(name.to_owned(), face);
        element["from"] = json!(std::array::from_fn::<_, 3, _>(|i| a[i].min(b[i])));
        element["to"] = json!(std::array::from_fn::<_, 3, _>(|i| a[i].max(b[i])));
        Some(())
    }
}

fn record_carrier_model<'a>(
    variants: &mut BTreeMap<&'static str, CarrierModels<'a>>,
    block: &Block,
    key: Arc<str>,
    model: &'a str,
    transform: (i16, i16, bool),
) {
    let (x, y, uvlock) = transform;
    variants
        .entry(block.name)
        .or_default()
        .insert(key, (model, x, y, uvlock));
}

// Older cuboid models sometimes place a face UV rectangle partly outside its
// sprite. The 26.3 baker rejects these faces during translucency analysis.
// Translate a rectangle that fits back into the sprite, preserving its size
// and any reversed axes. Leave larger rectangles alone for explicit handling.
fn fit_face_uvs(model: &mut Value) {
    let Some(elements) = model.get_mut("elements").and_then(Value::as_array_mut) else {
        return;
    };
    for element in elements {
        let Some(faces) = element.get_mut("faces").and_then(Value::as_object_mut) else {
            continue;
        };
        for face in faces.values_mut() {
            let Some(uv) = face.get_mut("uv") else {
                continue;
            };
            let Some(mut coords) = value_as_f64_array::<4>(uv) else {
                continue;
            };
            let mut changed = false;
            for axis in 0..2 {
                let low = coords[axis].min(coords[axis + 2]);
                let high = coords[axis].max(coords[axis + 2]);
                if high - low <= 16.0 && (low < 0.0 || high > 16.0) {
                    let shift = if low < 0.0 { -low } else { 16.0 - high };
                    coords[axis] += shift;
                    coords[axis + 2] += shift;
                    changed = true;
                }
            }
            if changed {
                *uv = json!(coords);
            }
        }
    }
}

fn fit_oversized_model(model: &mut Value) -> bool {
    if model.get("display").is_some_and(|value| !value.is_object())
        || model
            .pointer("/display/fixed")
            .is_some_and(|value| !value.is_object())
    {
        return false;
    }
    let Some(elements) = model.get_mut("elements").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut oversized = false;
    for element in elements.iter() {
        for key in ["from", "to"] {
            let Some(coords) = element.get(key).and_then(value_as_f64_array::<3>) else {
                return false;
            };
            for v in coords {
                if !(-40.0..=56.0).contains(&v) {
                    return false;
                }
                if !(-16.0..=32.0).contains(&v) {
                    oversized = true;
                }
            }
        }
    }
    if !oversized {
        return false;
    }

    // Scale about the item's center. Fixed item displays apply the inverse
    // scale after baking, so the original outline and explicit UVs stay intact.
    let shrink = |position: &mut Value| {
        if let Some(coords) = value_as_f64_array::<3>(position) {
            *position = json!(coords.map(|v| 8.0 + (v - 8.0) * 0.5));
        }
    };
    for element in elements {
        shrink(&mut element["from"]);
        shrink(&mut element["to"]);
        if let Some(origin) = element
            .get_mut("rotation")
            .and_then(|rotation| rotation.get_mut("origin"))
        {
            shrink(origin);
        }
    }
    model["display"]["fixed"]["scale"] = json!([2, 2, 2]);
    true
}

impl Pack {
    fn crystal_particle_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        #[derive(serde::Deserialize)]
        struct Profile {
            color: u32,
            growth_ceiling: i32,
            max_height: u8,
        }

        let mut sources = HashMap::new();
        let mut catalog = BTreeMap::new();
        for assets in blocks {
            let Some((namespace, path)) = assets.id.split_once(':') else {
                continue;
            };
            let profiles = sources.entry(namespace).or_insert_with(|| {
                let name = format!("assets/{namespace}/moddedmc/crystal_particles.json");
                shipped_asset(&name)
                    .and_then(|asset| read_shipped_asset(&asset))
                    .and_then(|bytes| {
                        serde_json::from_slice::<BTreeMap<String, Profile>>(&bytes).ok()
                    })
                    .unwrap_or_default()
            });
            let Some(profile) = profiles.get(path) else {
                continue;
            };
            let Some(block) = Block::from_name(&assets.id) else {
                continue;
            };
            if profile.color > 0xffffff || !(1..=64).contains(&profile.max_height) {
                continue;
            }
            for state in block.states {
                let wire = state.id.vanilla_view();
                // Only a reserved carrier uniquely identifies an animated state.
                if wire.vanilla_view() != wire {
                    catalog.insert(wire.as_u16(), json!({
                        "color":profile.color,
                        "growth_ceiling":profile.growth_ceiling,
                        "max_height":if state.has_random_ticks() { profile.max_height } else { 0 }
                    }));
                }
            }
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/crystal_particles.json",
                &json!(catalog),
            )?;
        }
        Ok(())
    }

    fn furnace_animation_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut catalog = BTreeMap::new();
        for block in blocks
            .iter()
            .filter_map(|assets| Block::from_name(&assets.id))
        {
            if !pumpkin_core::block::blocks::furnace::is_registered_furnace(block) {
                continue;
            }
            for state in block.states {
                let Some(entry) = pumpkin_data::content::state(state.id.as_u32()) else {
                    continue;
                };
                let wire = state.id.vanilla_view();
                if wire.vanilla_view() == wire
                    || entry.properties.get("lit").is_none_or(|lit| lit != "true")
                {
                    continue;
                }
                let Some(facing) = entry.properties.get("facing") else {
                    continue;
                };
                let soul = entry
                    .properties
                    .get("soul")
                    .is_some_and(|value| value == "true");
                catalog.insert(wire.as_u16(), json!({"facing": facing, "soul": soul}));
            }
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/furnace_animations.json",
                &serde_json::to_value(catalog)?,
            )?;
        }
        Ok(())
    }

    fn chest_material_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut catalog = BTreeMap::new();
        let mut sprites = BTreeSet::new();
        for assets in blocks {
            let Some(block) = Block::from_name(&assets.id) else {
                continue;
            };
            let Some(template) =
                pumpkin_core::block::blocks::chests::registered_chest_template(block)
            else {
                continue;
            };
            let (namespace, path) = assets
                .id
                .split_once(':')
                .ok_or_else(|| io::Error::other("registered chest id is missing its namespace"))?;
            let entry = format!("assets/{namespace}/moddedmc/chests/{path}.json");
            let material = self
                .read_asset(namespace, &entry)
                .and_then(|bytes| serde_json::from_slice::<[String; 3]>(&bytes).ok())
                .filter(|entries| entries.iter().all(|entry| valid_model(entry)));
            let vanilla = if template == &Block::TRAPPED_CHEST {
                "minecraft:trapped"
            } else {
                "minecraft:normal"
            };
            let mut texture = vanilla.to_owned();
            if let Some(material) = material {
                let images: Vec<_> = material
                    .iter()
                    .filter_map(|source| {
                        let (ns, name) = source.split_once(':')?;
                        let image = self.asset(ns, &format!("assets/{ns}/textures/{name}.png"))?;
                        Some((ns, name, image))
                    })
                    .collect();
                if images.len() == material.len() {
                    let mut variant = Vec::with_capacity(material.len());
                    for (ns, name, image) in images {
                        let sprite = format!("entity/chest/{name}");
                        self.files
                            .insert(format!("assets/{ns}/textures/{sprite}.png"), image);
                        sprites.insert(format!("{ns}:{sprite}"));
                        variant.push(format!("{ns}:{name}"));
                    }
                    texture.clone_from(&variant[0]);
                    for state in block.states {
                        catalog.insert(state.id.as_u32(), variant.clone());
                    }
                }
            }
            if assets.has_item {
                let item_path = format!("assets/{namespace}/items/{path}.json");
                if self.standalone_item_definition(namespace, path, &item_path)? {
                    continue;
                }
                let base = self.model(&assets.item_model);
                self.json(
                    &item_path,
                    &json!({"model": {
                        "type": "minecraft:special",
                        "base": base,
                        "model": {"type": "minecraft:chest", "texture": texture},
                    }}),
                )?;
            }
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/chest_materials.json",
                &serde_json::to_value(catalog)?,
            )?;
            self.add_atlas_sprites("chests", sprites)?;
        }
        Ok(())
    }

    /// A port can keep distinct vanilla status indicators on installations
    /// without the optional artwork. Never mask a broken installed release.
    fn block_model_fallbacks(&mut self, blocks: &[BlockAssets]) -> HashMap<String, String> {
        let mut fallbacks = HashMap::new();
        let namespaces: BTreeSet<_> = blocks
            .iter()
            .filter_map(|block| block.id.split_once(':').map(|(namespace, _)| namespace))
            .collect();
        for namespace in namespaces {
            let path = format!("assets/{namespace}/moddedmc/block_model_fallbacks.json");
            let Some(file) = shipped_asset(&path) else {
                continue;
            };
            if self.has_jar(namespace) || damaged_jar(namespace, &self.jar_namespaces) {
                continue;
            }
            let Some(entries) = read_shipped_asset(&file)
                .and_then(|raw| serde_json::from_slice::<BTreeMap<String, String>>(&raw).ok())
                .filter(|entries| {
                    entries.len() <= 4096
                        && entries.iter().all(|(name, target)| {
                            name.len() <= 256
                                && valid_model(&format!("{namespace}:{name}"))
                                && target.len() <= 256
                                && target.starts_with("minecraft:block/")
                                && valid_model(target)
                        })
                })
            else {
                tracing::warn!("moddedmc: invalid block model fallbacks {path}");
                continue;
            };
            for (name, fallback) in entries {
                let key = format!("assets/{namespace}/models/{name}.json");
                if shipped_asset(&key).is_none() {
                    fallbacks.insert(format!("{namespace}:{name}"), fallback);
                }
            }
        }
        fallbacks
    }

    fn fallback_models(&mut self) -> io::Result<()> {
        self.json(
            "assets/moddedmc/models/block/empty.json",
            &json!({"elements": [], "textures": {"particle": "moddedmc:block/empty"}}),
        )?;
        // The client resolves a particle sprite even for a model with no geometry.
        // Keep invisible carriers invisible without baking a missing texture.
        self.files.insert(
            "assets/moddedmc/textures/block/empty.png".to_owned(),
            TRANSPARENT_PNG.to_vec(),
        );
        self.json(
            "assets/moddedmc/models/block/placeholder.json",
            &json!({
                "parent": "minecraft:block/cube_all",
                "textures": {"all": "moddedmc:block/placeholder"}
            }),
        )?;
        self.files.insert(
            "assets/moddedmc/textures/block/placeholder.png".to_owned(),
            PLACEHOLDER_PNG.to_vec(),
        );
        Ok(())
    }

    fn pane_models(
        &mut self,
        namespace: &str,
        path: &str,
        carrier: &Block,
    ) -> io::Result<Option<[String; 16]>> {
        let key = format!("assets/{namespace}/blockstates/{path}.json");
        let parts = self.asset(namespace, &key).and_then(|bytes| {
            let root: Value = serde_json::from_slice(&bytes).ok()?;
            root.get("multipart")?
                .as_array()?
                .iter()
                .map(content_panes::PanePart::read)
                .collect::<Option<Vec<_>>>()
        });
        let Some(parts) = parts else {
            self.missing = true;
            return Ok(None);
        };
        let carrier_path = format!("assets/minecraft/blockstates/{}.json", carrier.name);
        if carrier != content_panes::DISPLAY_CARRIER.0 {
            let entries: Vec<_> = parts
                .into_iter()
                .map(|part| {
                    let apply = json!({"model": self.model(&part.model), "y": part.y});
                    if part.when.is_empty() {
                        json!({"apply": apply})
                    } else {
                        let when: serde_json::Map<String, Value> = part
                            .when
                            .into_iter()
                            .map(|(index, connected)| {
                                (
                                    content_panes::SIDES[index].to_owned(),
                                    json!(connected.to_string()),
                                )
                            })
                            .collect();
                        json!({"when": when, "apply": apply})
                    }
                })
                .collect();
            self.json(&carrier_path, &json!({"multipart": entries}))?;
            return Ok(None);
        }
        self.json(
            &carrier_path,
            &json!({"variants": {"": {"model": EMPTY_MODEL}}}),
        )?;
        let model_kind = if path.ends_with("_bars") {
            "bars"
        } else {
            "pane"
        };
        let mut models = Vec::with_capacity(parts.len());
        for (index, part) in parts.into_iter().enumerate() {
            let original = self.model(&part.model).to_owned();
            let part_path = format!("moddedmc/{model_kind}/{path}/part_{index}");
            let (mut model, rotation) = self.oriented_pane_model(&original, part.y).map_or_else(
                // A server need not have the vanilla client model assets. The
                // client resolves the inherited geometry, and the fixed item
                // transform preserves the released blockstate rotation.
                || (json!({"parent": original}), -part.y.rem_euclid(360)),
                |model| (model, 0),
            );
            model["display"] = json!({"fixed": {
                "rotation": [0, rotation, 0], "translation": [0, 0, 0], "scale": [1, 1, 1]
            }});
            self.json(
                &format!("assets/{namespace}/models/{part_path}.json"),
                &model,
            )?;
            models.push((part, format!("{namespace}:{part_path}")));
        }

        let ids =
            std::array::from_fn(|mask| format!("{namespace}:moddedmc/{model_kind}/{path}/{mask}"));
        for (mask, _) in ids.iter().enumerate() {
            let components: Vec<_> = models
                .iter()
                .filter(|(part, _)| part.visible(mask))
                .map(|(_, id)| json!({"type": "minecraft:model", "model": id}))
                .collect();
            self.json(
                &format!("assets/{namespace}/items/moddedmc/{model_kind}/{path}/{mask}.json"),
                &json!({"model": {"type": "minecraft:composite", "models": components}}),
            )?;
        }
        Ok(Some(ids))
    }

    /// A port may retain its existing model for an explicitly declared
    /// native state value that the installed release cannot represent.
    fn local_multipart_native(namespace: &str, path: &str) -> MultipartNativeValues {
        let key = format!("assets/{namespace}/moddedmc/multipart_native.json");
        let Some(asset) = shipped_asset(&key) else {
            return BTreeMap::new();
        };
        let Some(mut data) = read_shipped_asset(&asset)
            .filter(|bytes| bytes.len() <= 16_384)
            .and_then(|bytes| {
                serde_json::from_slice::<BTreeMap<String, MultipartNativeValues>>(&bytes).ok()
            })
            .filter(|data| data.len() <= 32)
        else {
            tracing::warn!("moddedmc: invalid local multipart states {key}");
            return BTreeMap::new();
        };
        let Some(states) = data.remove(path) else {
            return BTreeMap::new();
        };
        let plain = |value: &str| {
            (1..=40).contains(&value.len())
                && value.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-')
                })
        };
        if states.len() <= 8
            && states.iter().all(|(key, values)| {
                plain(key)
                    && (1..=32).contains(&values.len())
                    && values.iter().all(|value| plain(value))
            })
        {
            states
        } else {
            tracing::warn!("moddedmc: invalid local multipart selectors for {namespace}:{path}");
            BTreeMap::new()
        }
    }

    fn multipart_item(
        &mut self,
        namespace: &str,
        path: &str,
        fallback: &str,
        tints: &BTreeMap<u8, ModelTint>,
    ) -> io::Result<(String, MultipartSource)> {
        let key = format!("assets/{namespace}/blockstates/{path}.json");
        let model_path = format!("moddedmc/multipart/{path}");
        let item_path = format!("assets/{namespace}/items/{model_path}.json");
        let id = format!("{namespace}:{model_path}");
        let raw = self.asset(namespace, &key);
        let Some(multipart) = raw.as_deref().and_then(content_multipart::Multipart::read) else {
            self.missing = true;
            self.tinted_item(&item_path, fallback, tints)?;
            let absent = raw.is_none()
                && !self.has_jar(namespace)
                && !damaged_jar(namespace, &self.jar_namespaces);
            return Ok((
                id,
                if absent {
                    MultipartSource::Absent
                } else {
                    MultipartSource::Invalid
                },
            ));
        };
        let mut oriented = Vec::with_capacity(multipart.parts.len());
        for (index, part) in multipart.parts.iter().enumerate() {
            let spec = &part.apply;
            let parent = self.model(&spec.model).to_owned();
            let oriented_path = format!("{model_path}/{index}");
            let mut model = if spec.uvlock && spec.x == 0 {
                self.oriented_pane_model(&parent, i32::from(spec.y))
                    .unwrap_or_else(|| json!({"parent": parent}))
            } else {
                json!({"parent": parent, "display": {"fixed": {
                    "rotation": content_multipart::fixed_angles(spec.x, spec.y),
                    "translation": [0, 0, 0],
                    "scale": [1, 1, 1],
                }}})
            };
            if spec.uvlock && spec.x == 0 {
                model["display"] = json!({"fixed": {"rotation": [0, 0, 0],
                    "translation": [0, 0, 0], "scale": [1, 1, 1]}});
            }
            self.json(
                &format!("assets/{namespace}/models/{oriented_path}.json"),
                &model,
            )?;
            oriented.push(format!("{namespace}:{oriented_path}"));
        }
        self.json(
            &item_path,
            &content_multipart::item_model(&oriented, &tint_layers(tints)),
        )?;
        Ok((id, MultipartSource::Present(multipart)))
    }

    fn oriented_pane_model(&mut self, original: &str, y: i32) -> Option<Value> {
        let mut id = original.to_owned();
        let mut visited = HashSet::new();
        // Follow the model inheritance chain, including unnamespaced vanilla
        // templates. Do not put the source vanilla model into the resource pack.
        for _ in 0..32 {
            if !id.contains(':') {
                id = format!("minecraft:{id}");
            }
            if !valid_model(&id) || !visited.insert(id.clone()) {
                return None;
            }
            let (namespace, path) = id.split_once(':')?;
            let key = format!("assets/{namespace}/models/{path}.json");
            let model: Value = if let Some(bytes) = self.files.get(&key) {
                serde_json::from_slice(bytes).ok()?
            } else if namespace == "minecraft" {
                serde_json::from_slice(&self.read_asset(namespace, &key)?).ok()?
            } else {
                return None;
            };
            if let Some(elements) = model.get("elements") {
                let elements = content_panes::orient_elements(elements.as_array()?, y)?;
                return Some(json!({"parent": original, "elements": elements}));
            }
            model.get("parent")?.as_str()?.clone_into(&mut id);
        }
        None
    }

    fn wall_item(
        &mut self,
        namespace: &str,
        path: &str,
        post: &str,
        tints: &BTreeMap<u8, ModelTint>,
    ) -> io::Result<String> {
        let post = self.model(post);
        // The missing-model cube defines #all; ordinary wall posts define #wall.
        let texture = if post == PLACEHOLDER { "#all" } else { "#wall" };
        let arm_prefix = format!("{namespace}:moddedmc/wall/{path}");
        for (shape, top, suffix) in [("low", 14, "_side"), ("tall", 16, "_side_tall")] {
            // Models with explicit geometry can define separate textures for each wall face.
            let source = content_walls::wall_model_parts(post).and_then(|(stem, variant)| {
                let id = format!("{stem}_wall{suffix}{variant}");
                let (source_namespace, source_path) = id.split_once(':')?;
                let key = format!("assets/{source_namespace}/models/{source_path}.json");
                let bytes = self
                    .files
                    .get(&key)
                    .cloned()
                    .or_else(|| self.read_asset(source_namespace, &key))?;
                let mut model: Value = serde_json::from_slice(&bytes).ok()?;
                let Value::Array(elements) = model.get_mut("elements")?.take() else {
                    return None;
                };
                Some((self.model(&id).to_owned(), elements))
            });
            for (index, side) in content_walls::SIDES.into_iter().enumerate() {
                let model = source
                    .as_ref()
                    .and_then(|(parent, elements)| {
                        let degrees = [0, 90, 180, 270][index];
                        let oriented = content_panes::orient_elements(elements, degrees)?;
                        Some(json!({"parent": parent, "elements": oriented}))
                    })
                    .unwrap_or_else(|| {
                        content_walls::arm_model(
                            post,
                            texture,
                            index,
                            top,
                            tints.first_key_value().map(|(&layer, _)| layer),
                        )
                    });
                self.json(
                    &format!("assets/{namespace}/models/moddedmc/wall/{path}_{side}_{shape}.json"),
                    &model,
                )?;
            }
        }
        self.json(
            &format!("assets/{namespace}/items/moddedmc/wall/{path}.json"),
            &content_walls::item_model(post, &arm_prefix, &tint_layers(tints)),
        )?;
        Ok(arm_prefix)
    }

    fn carrier_variants(&mut self, block: &Block, models: CarrierModels<'_>) -> io::Result<()> {
        let mut variants: BTreeMap<_, _> = models
            .into_iter()
            .map(|(key, (model, x, y, uvlock))| {
                (
                    key.to_string(),
                    json!({
                        "model": model,
                        "x": x.rem_euclid(360),
                        "y": y.rem_euclid(360),
                        "uvlock": uvlock,
                    }),
                )
            })
            .collect();
        for state in block.states {
            if let Some(key) = block_variant(block, state.id) {
                variants
                    .entry(key)
                    .or_insert_with_key(|key| stock_carrier_model(block, state.id, key));
            }
        }
        self.json(
            &format!("assets/minecraft/blockstates/{}.json", block.name),
            &json!({"variants": variants}),
        )
    }

    fn json(&mut self, path: &str, value: &Value) -> io::Result<()> {
        self.files
            .insert(path.to_owned(), serde_json::to_vec(value)?);
        Ok(())
    }

    fn add_atlas_sprites(
        &mut self,
        atlas: &str,
        sprites: impl IntoIterator<Item = String>,
    ) -> io::Result<()> {
        let path = format!("assets/minecraft/atlases/{atlas}.json");
        let mut sources: Vec<Value> = self
            .files
            .get(&path)
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .and_then(|value| value.get("sources").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        for sprite in sprites {
            let source = json!({"type": "minecraft:single", "resource": sprite});
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        self.json(&path, &json!({"sources": sources}))
    }

    fn action_assets(&mut self) {
        for id in crate::player_actions::inventory_button_ids() {
            if let Some((namespace, path)) = id.split_once(':') {
                for suffix in ["", "_highlighted"] {
                    let file = format!(
                        "assets/{namespace}/textures/gui/sprites/inventory_button/{path}{suffix}.png"
                    );
                    if let Some(bytes) = self.asset(namespace, &file) {
                        self.files.insert(file, bytes);
                    }
                }
            }
        }

        for namespace in crate::player_actions::namespaces() {
            for locale in ["en_us", "zh_cn"] {
                let path = format!("assets/{namespace}/lang/{locale}.json");
                if let Some(bytes) = self.read_asset(&namespace, &path) {
                    self.files.insert(path, bytes);
                }
            }
        }
    }

    fn namespace_assets(&mut self, blocks: &[BlockAssets], items: &[ItemAssets]) -> io::Result<()> {
        let registered: HashSet<_> = blocks
            .iter()
            .map(|block| block.id.as_str())
            .chain(items.iter().map(|item| item.id.as_str()))
            .collect();
        let hidden = hidden_creative_ids(items);
        let mobs = crate::mobs::registered_kinds();
        let namespaces: BTreeSet<_> = registered
            .iter()
            .copied()
            .chain(mobs.iter().copied())
            .filter_map(|id| id.split_once(':').map(|(namespace, _)| namespace))
            .collect();
        for &namespace in &namespaces {
            let path = format!("assets/{namespace}/moddedmc/oversized_models.json");
            if let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) {
                match serde_json::from_slice::<Vec<String>>(&bytes) {
                    Ok(prefixes) => {
                        self.model_scale_prefixes
                            .insert(namespace.to_owned(), prefixes);
                    }
                    Err(error) => tracing::warn!("moddedmc: invalid {path}: {error}"),
                }
            }
        }
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for &namespace in &namespaces {
            self.sounds(namespace);
            self.advancement_assets(namespace);
            self.sound_volume_catalog(namespace);
            self.model_merges(namespace)?;
            self.display_parts(namespace)?;
            self.fluid_sprites(namespace);
            self.screen_layouts(namespace)?;
            self.gliding_indicator(namespace);
            self.armor_assets(namespace)?;
            self.local_equipment_assets(namespace);
            self.custom_particle_assets(namespace)?;
            self.local_client_assets(namespace, items);
            let path = format!("assets/{namespace}/moddedmc/creative.json");
            let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file))
            else {
                continue;
            };
            if bytes.len() > MAX_CREATIVE_BYTES || entries.len() > MAX_CREATIVE_ENTRIES {
                tracing::warn!("moddedmc: creative catalog exceeds the input limit {path}");
                continue;
            }
            let Ok(paths) = serde_json::from_slice::<Vec<Value>>(&bytes) else {
                tracing::warn!("moddedmc: invalid creative catalog {path}");
                continue;
            };
            for entry in paths {
                if let Some(stack) = creative_stack(namespace, &entry, &registered, &hidden)
                    && let Some(nbt) = stack.to_nbt()
                    && seen.insert(pumpkin_nbt::Nbt::from(nbt).write_canonical())
                {
                    entries.push(stack);
                    if entries.len() > MAX_CREATIVE_ENTRIES {
                        break;
                    }
                }
            }
        }
        for namespace in display_asset_namespaces() {
            if !namespaces.contains(namespace.as_str()) {
                self.display_parts(&namespace)?;
            }
        }
        let catalog = encode_creative_catalog(&entries)?;
        if let Some(catalog) = catalog {
            self.files.insert(CREATIVE_CATALOG.to_owned(), catalog);
        }
        // Mob models may reference texture aliases supplied by local_client_assets.
        self.mob_assets(mobs);
        for namespace in namespaces {
            self.local_sound_assets(namespace)?;
        }
        Ok(())
    }

    /// Deliver only models for registered mobs, with their complete texture sets.
    fn mob_assets(&mut self, kinds: Vec<&str>) {
        for kind in kinds {
            if !valid_model(kind) {
                continue;
            }
            let Some((namespace, name)) = kind.split_once(':') else {
                continue;
            };
            let path = format!("assets/{namespace}/moddedmc/mob_models/{name}.json");
            let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file))
            else {
                continue;
            };
            let Ok(model) = serde_json::from_slice::<Value>(&bytes) else {
                tracing::warn!("moddedmc: invalid mob model {path}");
                continue;
            };
            let Some(textures) = model.get("textures").and_then(Value::as_array) else {
                continue;
            };
            if model.get("version").and_then(Value::as_u64) != Some(1)
                || textures.is_empty()
                || textures.len() > 64
            {
                continue;
            }
            let mut assets = Vec::new();
            let complete = textures.iter().all(|value| {
                let Some((source, texture)) = value
                    .as_str()
                    .filter(|id| valid_model(id))
                    .and_then(|id| id.split_once(':'))
                else {
                    return false;
                };
                if !texture.starts_with("textures/entity/")
                    || std::path::Path::new(texture)
                        .extension()
                        .and_then(|ext| ext.to_str())
                        != Some("png")
                {
                    return false;
                }
                let key = format!("assets/{source}/{texture}");
                if self.files.contains_key(&key) {
                    return true;
                }
                let Some(data) = self.read_asset(source, &key) else {
                    self.record_missing_optional(
                        source,
                        &format!("moddedmc: missing mob texture {key}"),
                    );
                    return false;
                };
                assets.push((key, data));
                true
            });
            if complete {
                self.files.extend(assets);
                self.files.insert(path, bytes);
            }
        }
    }

    /// Worn armor definitions are keyed by set and reference the pack's released models/textures.
    fn armor_assets(&mut self, namespace: &str) -> io::Result<()> {
        let path = format!("assets/{namespace}/moddedmc/armor.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return Ok(());
        };
        let Ok(mut sets) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
            tracing::warn!("moddedmc: invalid armor catalog {path}");
            return Ok(());
        };
        sets.retain(|_, definition| {
            let parts = definition.get("item_parts").and_then(Value::as_array);
            if let Some(parts) = parts
                && (parts.is_empty()
                    || parts.len() > 16
                    || !parts.iter().all(|part| {
                        part.get("model")
                            .and_then(Value::as_str)
                            .filter(|id| valid_model(id))
                            .and_then(|id| id.split_once(':'))
                            .is_some_and(|(ns, name)| {
                                self.files
                                    .contains_key(&format!("assets/{ns}/items/{name}.json"))
                            })
                    }))
            {
                return false;
            }
            let textures = definition.get("textures").and_then(Value::as_array);
            let mut resources: Vec<_> = textures
                .into_iter()
                .flatten()
                .map(|id| (id, "", ""))
                .collect();
            if resources.is_empty() && parts.is_none() {
                return false;
            }
            for key in ["inner_texture", "glow"] {
                if let Some(id) = definition.get(key) {
                    resources.push((id, "", ""));
                }
            }
            if let Some(geometry) = definition.get("geometry") {
                let Some(animations) = definition.get("animations") else {
                    return false;
                };
                resources.push((geometry, "geckolib/models/", ".geo.json"));
                resources.push((animations, "geckolib/animations/", ".animation.json"));
            }
            let mut assets = Vec::new();
            for (id, prefix, suffix) in resources {
                let Some((source, name)) = id
                    .as_str()
                    .filter(|id| valid_model(id))
                    .and_then(|id| id.split_once(':'))
                else {
                    return false;
                };
                #[expect(
                    clippy::case_sensitive_file_extension_comparisons,
                    reason = "resource paths are lowercase"
                )]
                let png = name.ends_with(".png");
                if prefix.is_empty() && !(name.starts_with("textures/") && png) {
                    return false;
                }
                let key = format!("assets/{source}/{prefix}{name}{suffix}");
                if !self.files.contains_key(&key) {
                    let Some(data) = self.read_asset(source, &key) else {
                        self.record_missing_optional(
                            source,
                            &format!("moddedmc: missing armor asset {key}"),
                        );
                        return false;
                    };
                    assets.push((key, data));
                }
            }
            self.files.extend(assets);
            true
        });
        self.files.insert(path, serde_json::to_vec(&sets)?);
        Ok(())
    }

    /// Companion screen definitions are data, alongside the textures they reference.
    fn screen_layouts(&mut self, namespace: &str) -> io::Result<()> {
        let path = format!("assets/{namespace}/moddedmc/screens.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return Ok(());
        };
        let Ok(mut layouts) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
            tracing::warn!("moddedmc: invalid screen catalog {path}");
            return Ok(());
        };
        layouts.retain(|_, layout| {
            let mut textures = Vec::new();
            // The companion draws a plain panel for a screen without a texture.
            match layout.get("texture") {
                None | Some(Value::Null) => {}
                Some(Value::String(texture)) => textures.push(texture.as_str()),
                Some(_) => return false,
            }
            if let Some(atlases) = layout.get("atlases").and_then(Value::as_object) {
                for atlas in atlases.values() {
                    let Some(texture) = atlas.get("texture").and_then(Value::as_str) else {
                        return false;
                    };
                    textures.push(texture);
                }
            }
            textures.into_iter().all(|texture| {
                if !texture.starts_with("textures/")
                    || !std::path::Path::new(texture)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                    || !texture.split('/').all(|part| {
                        !part.is_empty()
                            && part != "."
                            && part != ".."
                            && part.bytes().all(|b| {
                                b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)
                            })
                    })
                {
                    return false;
                }
                let key = format!("assets/{namespace}/{texture}");
                if let Some(bytes) = self.read_asset(namespace, &key) {
                    self.files.insert(key, bytes);
                    true
                } else {
                    self.record_missing_optional(
                        namespace,
                        &format!("moddedmc: missing screen texture {key}"),
                    );
                    false
                }
            })
        });
        self.files.insert(path, serde_json::to_vec(&layouts)?);
        Ok(())
    }

    /// Publish a gliding indicator and its GUI texture.
    fn gliding_indicator(&mut self, namespace: &str) {
        #[derive(serde::Deserialize)]
        struct Indicator {
            texture: String,
            origin: [u16; 2],
            atlas_size: [u16; 2],
        }

        let path = format!("assets/{namespace}/moddedmc/gliding_indicator.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(indicator) = serde_json::from_slice::<Indicator>(&bytes) else {
            tracing::warn!("moddedmc: invalid gliding indicator {path}");
            return;
        };
        let texture = &indicator.texture;
        if !texture.starts_with("textures/gui/")
            || texture.strip_suffix(".png").is_none()
            || !valid_model(&format!("{namespace}:{texture}"))
            || indicator
                .origin
                .into_iter()
                .zip(indicator.atlas_size)
                .any(|(origin, size)| origin.saturating_add(9) > size || size > 4096)
        {
            tracing::warn!("moddedmc: invalid gliding indicator {path}");
            return;
        }
        let key = format!("assets/{namespace}/{texture}");
        let Some(texture) = self.read_asset(namespace, &key) else {
            self.record_missing_optional(
                namespace,
                &format!("moddedmc: missing gliding indicator texture {key}"),
            );
            return;
        };
        self.files.insert(key, texture);
        self.files.insert(path, bytes);
    }

    /// Include explicitly declared local resources used by the companion.
    fn local_client_assets(&mut self, namespace: &str, items: &[ItemAssets]) {
        let path = format!("assets/{namespace}/moddedmc/local_client_assets.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(assets) = serde_json::from_slice::<LocalAssets>(&bytes) else {
            tracing::warn!("moddedmc: invalid local client assets {path}");
            return;
        };
        if assets.invalid_for(namespace) {
            tracing::warn!("moddedmc: invalid local client assets {path}");
            return;
        }
        let LocalAssets {
            textures,
            texture_aliases,
            legacy_signs,
            atlas_sprites,
            mut translations,
            item_translations,
            word_lists,
            equipment_overlays,
            fixed_tripwire_blocks,
            dual_tool_wood_blocks,
            dispenser_mining_blocks,
            brewing_stand_mining_blocks,
        } = assets;
        let scoped = |path: String| format!("{namespace}:{path}");
        self.fixed_tripwire_blocks
            .extend(fixed_tripwire_blocks.into_iter().map(scoped));
        self.dual_tool_wood_blocks
            .extend(dual_tool_wood_blocks.into_iter().map(scoped));
        self.dispenser_mining_blocks
            .extend(dispenser_mining_blocks.into_iter().map(scoped));
        self.brewing_stand_mining_blocks
            .extend(brewing_stand_mining_blocks.into_iter().map(scoped));
        // Only derive keys for items this namespace actually registered. The
        // separate cap on arbitrary translation keys still applies above.
        if item_translations {
            let prefix = format!("{namespace}:");
            let mut paths = items
                .iter()
                .filter_map(|item| item.id.strip_prefix(&prefix));
            translations.extend(
                paths
                    .by_ref()
                    .take(4096)
                    .map(|item| format!("item.{namespace}.{item}")),
            );
            if paths.next().is_some() {
                tracing::warn!("moddedmc: too many registered item translations in {path}");
                return;
            }
        }
        self.local_textures(namespace, &textures, &texture_aliases, &legacy_signs);
        self.local_word_lists(namespace, word_lists);
        self.local_atlas_sprites(namespace, atlas_sprites);
        if equipment_overlays {
            let descriptor = format!("assets/{namespace}/moddedmc/equipment_overlays.json");
            if let Some(bytes) =
                shipped_asset(&descriptor).and_then(|file| read_shipped_asset(&file))
                && bytes.len() <= 256 * 1024
            {
                self.files.insert(descriptor, bytes);
            }
        }
        self.translations(
            namespace,
            &translations.iter().map(String::as_str).collect(),
            true,
        );
    }

    fn local_textures(
        &mut self,
        namespace: &str,
        textures: &BTreeSet<String>,
        aliases: &BTreeMap<String, String>,
        legacy_signs: &BTreeSet<String>,
    ) {
        let direct = textures.iter().map(|name| (name, name));
        for (target, source) in direct.chain(aliases) {
            let key = format!("assets/{namespace}/{source}");
            if let Some(bytes) = self.read_asset(namespace, &key) {
                self.files
                    .insert(format!("assets/{namespace}/{target}"), bytes);
            }
        }
        for wood in legacy_signs {
            self.legacy_signs(namespace, wood);
        }
    }

    fn local_word_lists(&mut self, namespace: &str, word_lists: BTreeSet<String>) {
        for name in word_lists {
            let key = format!("assets/{namespace}/{name}");
            if let Some(bytes) = self.read_asset(namespace, &key)
                && bytes.len() <= 64 * 1024
                && std::str::from_utf8(&bytes).is_ok()
            {
                self.files.insert(key, bytes);
            }
        }
    }

    fn local_atlas_sprites(
        &mut self,
        namespace: &str,
        atlas_sprites: BTreeMap<String, BTreeSet<String>>,
    ) {
        for (atlas, sprites) in atlas_sprites {
            self.register_local_atlas_sprites(namespace, &atlas, sprites);
        }
    }

    fn register_local_atlas_sprites(
        &mut self,
        namespace: &str,
        atlas: &str,
        sprites: BTreeSet<String>,
    ) {
        let available = sprites
            .into_iter()
            .filter_map(|sprite| {
                self.files
                    .contains_key(&format!("assets/{namespace}/textures/{sprite}.png"))
                    .then(|| format!("{namespace}:{sprite}"))
            })
            .collect::<Vec<_>>();
        if !available.is_empty()
            && let Err(error) = self.add_atlas_sprites(atlas, available)
        {
            tracing::warn!("moddedmc: could not register local sprites for {atlas}: {error}");
        }
    }

    /// Publish standard equipment layers declared by a native mod's pack.
    fn local_equipment_assets(&mut self, namespace: &str) {
        let manifest = format!("assets/{namespace}/moddedmc/local_equipment.json");
        let Some(entries) = shipped_asset(&manifest)
            .and_then(|file| read_shipped_asset(&file))
            .and_then(|bytes| serde_json::from_slice::<BTreeSet<String>>(&bytes).ok())
            .filter(|entries| entries.len() <= 256)
        else {
            return;
        };
        for id in entries {
            if id.is_empty() || !valid_model(&format!("{namespace}:{id}")) {
                continue;
            }
            let path = format!("assets/{namespace}/equipment/{id}.json");
            let Some(bytes) = self.read_asset(namespace, &path) else {
                continue;
            };
            let Ok(definition) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let Some(layers) = definition["layers"]
                .as_object()
                .filter(|layers| layers.len() <= 16)
            else {
                continue;
            };
            let mut textures = BTreeMap::new();
            let valid = layers.iter().all(|(kind, layers)| {
                valid_model(&format!("{namespace}:{kind}"))
                    && layers.as_array().is_some_and(|layers| {
                        layers.len() <= 16
                            && layers.iter().all(|layer| {
                                let Some(id) =
                                    layer["texture"].as_str().filter(|id| valid_model(id))
                                else {
                                    return false;
                                };
                                let (source, texture) =
                                    id.split_once(':').unwrap_or(("minecraft", id));
                                if source == "minecraft" {
                                    return true;
                                }
                                let key = format!(
                                    "assets/{source}/textures/entity/equipment/{kind}/{texture}.png"
                                );
                                let Some(bytes) = self.read_asset(source, &key) else {
                                    return false;
                                };
                                textures.insert(key, bytes);
                                true
                            })
                    })
            });
            if valid {
                self.files.extend(textures);
                self.files.insert(path, bytes);
            }
        }
    }

    /// Include the registered particle definitions and every sprite they reference.
    fn custom_particle_assets(&mut self, namespace: &str) -> io::Result<()> {
        let catalog = format!("assets/{namespace}/moddedmc/particles.json");
        let Some(bytes) = self.read_asset(namespace, &catalog) else {
            return Ok(());
        };
        let Ok(mut profiles) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
            return Ok(());
        };
        profiles.retain(|name, _| {
            if !valid_model(&format!("{namespace}:{name}")) {
                return false;
            }
            let path = format!("assets/{namespace}/particles/{name}.json");
            let Some(definition) = self.read_asset(namespace, &path) else {
                return false;
            };
            let Ok(data) = serde_json::from_slice::<Value>(&definition) else {
                return false;
            };
            let Some(textures) = data.get("textures").and_then(Value::as_array) else {
                return false;
            };
            if textures.is_empty() || textures.len() > 256 {
                return false;
            }
            let mut sprites = Vec::new();
            for texture in textures {
                let Some(id) = texture.as_str().filter(|id| valid_model(id)) else {
                    return false;
                };
                let (source, sprite) = id.split_once(':').unwrap_or((namespace, id));
                let key = format!("assets/{source}/textures/particle/{sprite}.png");
                let Some(bytes) = self.read_asset(source, &key) else {
                    // Vanilla sprites can resolve from the client's built-in particle atlas.
                    // A dedicated server need not have a Minecraft client jar.
                    if source == "minecraft" {
                        continue;
                    }
                    return false;
                };
                let metadata = format!("{key}.mcmeta");
                if let Some(bytes) = self.read_asset(source, &metadata) {
                    sprites.push((metadata, bytes));
                }
                sprites.push((key, bytes));
            }
            self.files.extend(sprites);
            self.files.insert(path, definition);
            true
        });
        if !profiles.is_empty() {
            self.files.insert(catalog, serde_json::to_vec(&profiles)?);
        }
        Ok(())
    }

    /// Client-side sound controls are shipped data, independent of custom audio assets.
    fn sound_volume_catalog(&mut self, namespace: &str) {
        let path = format!("assets/{namespace}/moddedmc/sound_volumes.json");
        if let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) {
            self.files.insert(path, bytes);
        }
    }

    fn sounds(&mut self, namespace: &str) {
        let path = format!("assets/{namespace}/sounds.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(events) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
            tracing::warn!("moddedmc: invalid resource pack sound definitions in {path}");
            return;
        };
        for event in events.values() {
            for (id, is_event) in sound_references(event) {
                if !is_event {
                    self.sound_file(id, false);
                }
            }
        }
        // Sound subtitles are ordinary language keys. Only include the keys
        // referenced by the shipped sound definitions, preserving other
        // translations already selected by the pack.
        let subtitles: HashSet<_> = events
            .values()
            .filter_map(|event| event.get("subtitle").and_then(Value::as_str))
            .collect();
        self.translations(namespace, &subtitles, false);
        self.files.insert(path, bytes);
    }

    fn sound_file(&mut self, id: &str, local_jar: bool) {
        let Some((namespace, name)) = sound_id(id) else {
            return;
        };
        let path = format!("assets/{namespace}/sounds/{name}.ogg");
        if self.files.contains_key(&path) {
            return;
        }
        let bytes = if local_jar {
            self.read_asset(namespace, &path)
        } else {
            shipped_asset(&path).and_then(|file| read_shipped_asset(&file))
        };
        if let Some(bytes) = bytes {
            self.files.insert(path, bytes);
        }
    }

    fn custom_effect_assets(&mut self) {
        let ids = crate::custom_effects::registered_ids();
        let mut keys = BTreeMap::<&str, Vec<String>>::new();
        for (namespace, effect) in ids
            .iter()
            .filter(|id| valid_model(id))
            .filter_map(|id| id.split_once(':'))
        {
            let path = format!("assets/{namespace}/textures/mob_effect/{effect}.png");
            if let Some(bytes) = self.read_asset(namespace, &path) {
                self.files.insert(path, bytes);
            }
            self.custom_effect_glow_asset(namespace, effect);
            keys.entry(namespace)
                .or_default()
                .push(format!("effect.{namespace}.{}", effect.replace('/', ".")));
        }
        for (namespace, translations) in keys {
            self.translations(
                namespace,
                &translations.iter().map(String::as_str).collect(),
                true,
            );
        }
    }

    fn custom_effect_glow_asset(&mut self, namespace: &str, effect: &str) {
        let path = format!("assets/{namespace}/moddedmc/effect_glows/{effect}.json");
        if let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file))
            && bytes.len() <= 4096
            && serde_json::from_slice::<Value>(&bytes).is_ok_and(|value| value.is_object())
        {
            self.files.insert(path, bytes);
        }
    }

    fn statistic_translations(&mut self) {
        let ids = crate::mobs::custom_stat_ids();
        let mut by_namespace = BTreeMap::<&str, Vec<String>>::new();
        for (namespace, path) in ids.iter().filter_map(|id| id.split_once(':')) {
            by_namespace
                .entry(namespace)
                .or_default()
                .push(format!("stat.{namespace}.{path}"));
        }
        for (namespace, keys) in by_namespace {
            self.translations(namespace, &keys.iter().map(String::as_str).collect(), false);
        }
    }

    fn translations(&mut self, namespace: &str, keys: &HashSet<&str>, local_jar: bool) {
        if keys.is_empty() {
            return;
        }
        let directory = format!("assets/{namespace}/lang");
        let mut paths = shipped_languages(&directory);
        if local_jar && let Some(jar) = self.jar(namespace) {
            let prefix = format!("{directory}/");
            paths.extend(
                jar.file_names()
                    .flatten()
                    .filter_map(|name| language_path(&directory, name.strip_prefix(&prefix)?)),
            );
        }
        for path in paths {
            let mut selected = self
                .files
                .get(&path)
                .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, Value>>(bytes).ok())
                .unwrap_or_default();
            let shipped = shipped_asset(&path).and_then(|file| read_shipped_asset(&file));
            let local = local_jar
                .then(|| self.read_jar_asset(namespace, &path))
                .flatten();
            for bytes in shipped.into_iter().chain(local) {
                if let Ok(language) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) {
                    for (key, value) in language {
                        if keys.contains(key.as_str()) && value.is_string() {
                            selected.entry(key).or_insert(value);
                        }
                    }
                }
            }
            if !selected.is_empty()
                && let Ok(bytes) = serde_json::to_vec(&selected)
            {
                self.files.insert(path, bytes);
            }
        }
    }

    /// Virtual fluids need animated atlas sprites even when they have no world block.
    fn fluid_sprites(&mut self, namespace: &str) {
        let path = format!("assets/{namespace}/moddedmc/fluid_sprites.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(sprites) = serde_json::from_slice::<Vec<String>>(&bytes) else {
            tracing::warn!("moddedmc: invalid fluid sprite catalog {path}");
            return;
        };
        for sprite in sprites {
            if valid_model(&sprite) && sprite.starts_with(&format!("{namespace}:")) {
                self.fluid_texture(&sprite);
            }
        }
    }

    fn display_parts(&mut self, namespace: &str) -> io::Result<()> {
        let path = format!("assets/{namespace}/moddedmc/display_parts.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return Ok(());
        };
        let Ok(parts) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
            tracing::warn!("moddedmc: invalid display parts in {path}");
            return Ok(());
        };
        for (name, mut part) in parts {
            let id = format!("{namespace}:moddedmc/parts/{name}");
            if !valid_model(&id) {
                continue;
            }
            let item_path = format!("assets/{namespace}/items/moddedmc/parts/{name}.json");
            if let Some(model) = part
                .as_str()
                .filter(|model| !model.is_empty() && valid_model(model))
            {
                self.item(&item_path, model)?;
            } else if let Some(obj) = part.get("obj").and_then(Value::as_str) {
                let textures = part.get("textures").and_then(|value| {
                    serde_json::from_value::<BTreeMap<String, String>>(value.clone()).ok()
                });
                let mesh = obj
                    .split_once(':')
                    .filter(|_| valid_model(obj))
                    .filter(|(_, path)| {
                        path.starts_with("models/")
                            && std::path::Path::new(path)
                                .extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
                    })
                    .and_then(|(source, path)| {
                        self.asset(source, &format!("assets/{source}/{path}"))
                    })
                    .and_then(|bytes| obj_mesh::convert(&bytes, &textures?));
                if let Some(mesh) = mesh {
                    let descriptor =
                        format!("assets/{namespace}/moddedmc/meshes/moddedmc/parts/{name}.json");
                    self.mesh_bytes(descriptor, mesh);
                } else {
                    let source = obj.split_once(':').map_or(namespace, |(ns, _)| ns);
                    if self.has_jar(source) {
                        tracing::warn!("moddedmc: invalid or missing display OBJ {obj}");
                        self.missing = true;
                    } else {
                        self.record_missing_optional(
                            source,
                            &format!("moddedmc: invalid or missing display OBJ {obj}"),
                        );
                    }
                }
                self.item(&item_path, EMPTY_MODEL)?;
            } else if part.get("model").is_some_and(Value::is_object) {
                self.display_item_tree(&item_path, &mut part)?;
            }
            self.mesh(namespace, &format!("moddedmc/parts/{name}"));
        }
        Ok(())
    }

    fn display_item_tree(&mut self, item_path: &str, part: &mut Value) -> io::Result<()> {
        let mut remaining = MAX_DISPLAY_MODEL_NODES;
        if !resolve_display_model(&mut part["model"], 0, &mut remaining, &mut |id| {
            self.model(id).to_owned()
        }) {
            tracing::warn!("moddedmc: display-part model tree exceeds bounds at {item_path}");
            return self.item(item_path, EMPTY_MODEL);
        }
        self.json(item_path, part)
    }

    fn standalone_items(&mut self, items: &[ItemAssets]) -> io::Result<()> {
        let mut gauges = BTreeMap::new();
        let mut energy_gauges = BTreeMap::new();
        for item in items {
            if let Some((namespace, path)) = item.id.split_once(':') {
                let item_path = format!("assets/{namespace}/items/{path}.json");
                if !self.standalone_item_definition(namespace, path, &item_path)? {
                    self.item(&item_path, &item.model)?;
                }
                self.rig(namespace, path);
                self.mesh(namespace, path);
                self.measurement_tool(namespace, path)?;
                if let Some(gauge) = &item.gauge {
                    gauges.insert(&item.id, gauge);
                }
                if let Some(gauge) = &item.energy_gauge {
                    energy_gauges.insert(&item.id, gauge);
                }
            }
        }
        if !gauges.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/item_gauges.json",
                &serde_json::to_value(gauges)?,
            )?;
        }
        if !energy_gauges.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/item_energy_gauges.json",
                &serde_json::to_value(energy_gauges)?,
            )?;
        }
        Ok(())
    }

    fn standalone_item_definition(
        &mut self,
        namespace: &str,
        path: &str,
        item_path: &str,
    ) -> io::Result<bool> {
        // Explicitly shipped overrides only: never import arbitrary release-jar
        // item definitions (which may require unsupported custom loaders).
        let descriptor = format!("assets/{namespace}/moddedmc/item_definitions/{path}.json");
        let Some(file) = shipped_asset(&descriptor) else {
            return Ok(false);
        };
        let Some(definition) = file
            .len()
            .filter(|&len| len <= MAX_ITEM_DEFINITION_BYTES as u64)
            .and_then(|_| read_shipped_asset(&file))
            .filter(|bytes| bytes.len() <= MAX_ITEM_DEFINITION_BYTES)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            tracing::warn!("moddedmc: invalid item definition {descriptor}");
            return Ok(false);
        };
        let Some(models) = item_definition_models(&definition, namespace) else {
            tracing::warn!("moddedmc: unsupported item definition {descriptor}");
            return Ok(false);
        };
        for model in models {
            if self.model(model) != model {
                let source = model.split_once(':').map_or(namespace, |(ns, _)| ns);
                self.record_missing_optional(
                    source,
                    &format!("moddedmc: missing item definition model {model} in {descriptor}"),
                );
                return Ok(false);
            }
        }
        self.json(item_path, &definition)?;
        Ok(true)
    }

    fn measurement_tool(&mut self, namespace: &str, item: &str) -> io::Result<()> {
        let descriptor = format!("assets/{namespace}/moddedmc/measurement_tools/{item}.json");
        let Some(bytes) = shipped_asset(&descriptor).and_then(|file| read_shipped_asset(&file))
        else {
            return Ok(());
        };
        if bytes.len() > 4096 {
            tracing::warn!("moddedmc: oversized measurement tool {descriptor}");
            return Ok(());
        }
        let Ok(tool) = serde_json::from_slice::<MeasurementTool>(&bytes) else {
            tracing::warn!("moddedmc: invalid measurement tool {descriptor}");
            return Ok(());
        };
        if !matches!(tool.version, 1 | 2)
            || !(1..=128).contains(&tool.max_distance)
            || !valid_model(&tool.anchor_key)
            || !valid_model(&tool.model_prefix)
            || !tool.anchor_key.starts_with(&format!("{namespace}:"))
            || !tool.model_prefix.starts_with(&format!("{namespace}:"))
        {
            tracing::warn!("moddedmc: invalid measurement tool {descriptor}");
            return Ok(());
        }
        let first = u16::from(tool.version == 2);
        for distance in first..=tool.max_distance {
            let model = format!("{}{distance}", tool.model_prefix);
            let path =
                format!("assets/{namespace}/items/moddedmc/measurement/{item}/{distance}.json");
            if self.model(&model) != model {
                let source = model.split_once(':').map_or(namespace, |(ns, _)| ns);
                self.record_missing_optional(
                    source,
                    &format!("moddedmc: missing measurement tool model {model}"),
                );
                return Ok(());
            }
            self.item(&path, &model)?;
        }
        self.json(&descriptor, &serde_json::to_value(tool)?)
    }

    fn model_tint_catalog<'a>(
        &mut self,
        blocks: &'a [BlockAssets],
        mut items: BTreeMap<String, &'a BTreeMap<u8, ModelTint>>,
    ) -> io::Result<()> {
        let mut catalog = BTreeMap::new();
        for assets in blocks
            .iter()
            .filter(|assets| !assets.model_tints.is_empty())
        {
            let Some(block) = Block::from_name(&assets.id) else {
                continue;
            };
            for (state, visual) in block.states.iter().zip(&assets.states) {
                if !visual.model.is_empty() && visual.wall.is_none() && !visual.multipart {
                    catalog.insert(state.id.vanilla_view().as_u16(), &assets.model_tints);
                }
            }
            if assets.has_item
                && assets.model_tints.values().any(|tint| {
                    tint.position_noise
                        .as_ref()
                        .is_some_and(|noise| noise.item_fallback == 1)
                })
            {
                items.insert(assets.id.clone(), &assets.model_tints);
            }
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/model_tints.json",
                &serde_json::to_value(catalog)?,
            )?;
        }
        if !items.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/item_model_tints.json",
                &serde_json::to_value(items)?,
            )?;
        }
        Ok(())
    }

    fn tinted_item(
        &mut self,
        path: &str,
        id: &str,
        tints: &BTreeMap<u8, ModelTint>,
    ) -> io::Result<()> {
        if tints.is_empty() {
            return self.item(path, id);
        }
        let Some((&last, _)) = tints.last_key_value() else {
            return self.item(path, id);
        };
        let model = self.model(id);
        if model.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
            let tints: Vec<Value> = (0..=last)
                .map(|index| {
                    let color = tints.get(&index).map_or(0xFF_FFFF, |tint| tint.item_rgb);
                    json!({ "type": "minecraft:constant", "value": color })
                })
                .collect();
            return self.json(
                path,
                &json!({
                    "model": {
                        "type": "minecraft:model",
                        "model": model,
                        "tints": tints,
                    }
                }),
            );
        }
        let mut out = String::with_capacity(64 + model.len() + (usize::from(last) + 1) * 44);
        out.push_str(r#"{"model":{"type":"minecraft:model","model":""#);
        out.push_str(model);
        out.push_str(r#"","tints":["#);
        for index in 0..=last {
            if index != 0 {
                out.push(',');
            }
            let color = tints.get(&index).map_or(0xFF_FFFF, |tint| tint.item_rgb);
            let _ = write!(out, r#"{{"type":"minecraft:constant","value":{color}}}"#);
        }
        out.push_str("]}}");
        self.files.insert(path.to_owned(), out.into_bytes());
        Ok(())
    }

    fn item(&mut self, path: &str, id: &str) -> io::Result<()> {
        if id == "minecraft:item/compass" {
            return self.json(path, &compass_item_definition());
        }
        let model = self.model(id);
        if model.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
            return self.json(
                path,
                &json!({
                    "model": {
                        "type": "minecraft:model",
                        "model": model,
                    }
                }),
            );
        }
        let mut out = Vec::with_capacity(48 + model.len());
        out.extend_from_slice(br#"{"model":{"type":"minecraft:model","model":""#);
        out.extend_from_slice(model.as_bytes());
        out.extend_from_slice(br#""}}"#);
        self.files.insert(path.to_owned(), out);
        Ok(())
    }

    fn oriented_stair_item(
        &mut self,
        item_path: &str,
        model_id: &str,
        assets: &StateAssets,
    ) -> io::Result<bool> {
        let source = self.model(&assets.rotating_model);
        let Some((namespace, path)) = source.split_once(':') else {
            return Ok(false);
        };
        let model_path = format!("assets/{namespace}/models/{path}.json");
        let Some(model) = self
            .files
            .get(&model_path)
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        else {
            return Ok(false);
        };
        if model.get("elements").is_some()
            || !matches!(
                model.get("parent").and_then(Value::as_str),
                Some("minecraft:block/stairs" | "block/stairs")
            )
        {
            return Ok(false);
        }
        let Some((namespace, path)) = model_id.split_once(':') else {
            return Ok(false);
        };
        self.json(
            &format!("assets/{namespace}/models/{path}.json"),
            &json!({
                "parent": source,
                "elements": crate::content_stairs::straight_display_elements(assets.x, assets.y),
            }),
        )?;
        self.json(
            item_path,
            &json!({"model": {"type": "minecraft:model", "model": model_id}}),
        )?;
        Ok(true)
    }

    fn mesh(&mut self, namespace: &str, item: &str) {
        let descriptor = format!("assets/{namespace}/moddedmc/meshes/{item}.json");
        let Some(path) = shipped_asset(&descriptor) else {
            return;
        };
        let Some(bytes) = read_shipped_asset(&path) else {
            self.missing = true;
            return;
        };
        self.mesh_bytes(descriptor, bytes);
    }

    fn mesh_bytes(&mut self, descriptor: String, bytes: Vec<u8>) {
        let Some(textures) = mesh_textures(&bytes) else {
            self.missing = true;
            return;
        };
        let mut assets = Vec::new();
        for texture in textures {
            let Some((namespace, path)) = texture.split_once(':') else {
                return;
            };
            let key = format!("assets/{namespace}/{path}");
            if namespace != "minecraft" && !self.files.contains_key(&key) {
                let Some(data) = self.asset(namespace, &key) else {
                    return;
                };
                assets.push((key, data));
            }
        }
        self.files.extend(assets);
        self.files.insert(descriptor, bytes);
    }

    fn rig(&mut self, namespace: &str, item: &str) {
        let descriptor = format!("assets/{namespace}/moddedmc/rigs/{item}.json");
        let Some(path) = shipped_asset(&descriptor) else {
            return;
        };
        let Some(bytes) = read_shipped_asset(&path) else {
            self.missing = true;
            return;
        };
        self.rig_bytes(namespace, descriptor, bytes);
    }

    fn rig_bytes(&mut self, namespace: &str, descriptor: String, bytes: Vec<u8>) {
        let Ok(definition) = serde_json::from_slice::<Value>(&bytes) else {
            self.missing = true;
            return;
        };
        let mut assets = BTreeMap::new();
        let mut resources = vec![
            (definition.get("geometry"), "geckolib/models/", ".geo.json"),
            (
                definition.get("animations"),
                "geckolib/animations/",
                ".animation.json",
            ),
            (definition.get("texture"), "", ""),
        ];
        if let Some(geometry) = definition.get("preview_geometry") {
            resources.push((Some(geometry), "geckolib/models/", ".geo.json"));
        }
        if let Some(mesh) = definition.get("membrane") {
            if !mesh.as_str().is_some_and(|id| rig_membrane(id, namespace)) {
                self.missing = true;
                return;
            }
            resources.push((Some(mesh), "", ""));
        }
        if let Some(textures) = definition.get("textures") {
            let Some(textures) = textures.as_object() else {
                self.missing = true;
                return;
            };
            resources.extend(textures.values().map(|texture| (Some(texture), "", "")));
        }
        // The companion draws saddle and chest as separate layers over the rig.
        // Keep their direct texture IDs; these are not aliases in the textures map.
        if let Some(layers) = definition.get("equipment_layers") {
            let Some(layers) = layers.as_array() else {
                self.missing = true;
                return;
            };
            for layer in layers {
                let Some(id) = layer.as_str() else {
                    self.missing = true;
                    return;
                };
                // The client accepts an unqualified Identifier as a vanilla texture, too.
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
                if !valid_texture_path(namespace, path) {
                    self.missing = true;
                    return;
                }
                if id.contains(':') {
                    resources.push((Some(layer), "", ""));
                }
            }
        }
        for (resource, prefix, suffix) in resources {
            let Some(id) = resource
                .and_then(Value::as_str)
                .filter(|id| valid_model(id))
            else {
                self.missing = true;
                return;
            };
            let Some((namespace, path)) = id.split_once(':') else {
                self.missing = true;
                return;
            };
            if prefix.is_empty() && namespace == "minecraft" {
                continue;
            }
            let key = format!("assets/{namespace}/{prefix}{path}{suffix}");
            if !self.files.contains_key(&key) && !assets.contains_key(&key) {
                let Some(data) = self.asset(namespace, &key) else {
                    return;
                };
                assets.insert(key, data);
            }
        }
        if let Some(hud) = definition.get("ability_hud") {
            if let Some(extra) = self.rig_hud_sprites(hud, &assets) {
                assets.extend(extra);
            } else {
                self.missing = true;
            }
        }
        self.files.extend(assets);
        self.files.insert(descriptor, bytes);
    }

    // A newer pack may declare optional HUD textures. Never discard a valid dragon
    // body or equipment when that optional declaration is malformed or incomplete.
    fn rig_hud_sprites(
        &mut self,
        hud: &Value,
        rig: &BTreeMap<String, Vec<u8>>,
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        let sprites = hud.get("sprites")?.as_object()?;
        if sprites.is_empty() || sprites.len() > 10 {
            return None;
        }
        let mut out = BTreeMap::new();
        for reference in sprites.values() {
            let (ns, path) = reference.as_str()?.split_once(':')?;
            if !valid_texture_path(ns, path) {
                return None;
            }
            if ns == "minecraft" {
                continue;
            }
            let key = format!("assets/{ns}/{path}");
            if !self.files.contains_key(&key) && !rig.contains_key(&key) && !out.contains_key(&key)
            {
                let bytes = self.read_asset(ns, &key)?;
                out.insert(key, bytes);
            }
        }
        Some(out)
    }

    fn fluid_assets(
        &mut self,
        fluids: &[FluidAssets<'_>],
        blocks: &[BlockAssets],
    ) -> io::Result<()> {
        let mut catalog = BTreeMap::new();
        for fluid in fluids {
            let still = self.fluid_texture(fluid.still);
            let flow = self.fluid_texture(fluid.flow);
            self.fluid_models(fluid.block, &still, &flow)?;
            let Some(block) = Block::from_name(fluid.block) else {
                continue;
            };
            let mut levels = BTreeMap::new();
            for state in block.states {
                let Some(level) = block.properties(state.id).and_then(|properties| {
                    properties
                        .to_props()
                        .iter()
                        .find(|entry| entry.key_str() == "level")
                        .and_then(|entry| entry.value_str().parse::<u8>().ok())
                }) else {
                    continue;
                };
                levels.insert(state.id.vanilla_view().as_u16(), level);
            }
            let tint = blocks
                .iter()
                .find(|assets| assets.id == fluid.block)
                .and_then(|assets| assets.model_tints.get(&0))
                .map_or(0xff_ffff, |tint| tint.rgb);
            catalog.insert(
                fluid.block,
                json!({"still": still, "flow": flow, "rgb": tint, "levels": levels}),
            );
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/native_fluids.json",
                &serde_json::to_value(catalog)?,
            )?;
        }
        Ok(())
    }

    fn fluid_models(&mut self, block: &str, still: &str, flow: &str) -> io::Result<()> {
        for level in 0..16 {
            // Baked fallback for render paths without terrain neighbors.
            let height = if level < 8 {
                (8 - level) as f32 * 16.0 / 9.0
            } else {
                16.0
            };
            let top = if level == 0 { "#still" } else { "#flow" };
            let faces = [
                ("up", top),
                ("down", "#still"),
                ("north", "#flow"),
                ("east", "#flow"),
                ("south", "#flow"),
                ("west", "#flow"),
            ]
            .into_iter()
            .map(|(face, texture)| {
                (
                    face.to_owned(),
                    json!({"texture": texture, "tintindex": 0, "cullface": face}),
                )
            })
            .collect::<serde_json::Map<_, _>>();
            let model = json!({
                "ambientocclusion": false,
                "textures": {"particle": "#still", "still": still, "flow": flow},
                "elements": [{
                    "from": [0.0, 0.0, 0.0],
                    "to": [16.0, height, 16.0],
                    "faces": faces,
                }],
            });
            let id = fluid_model(block, level);
            let path = id.trim_start_matches("moddedmc:");
            self.json(&format!("assets/moddedmc/models/{path}.json"), &model)?;
        }
        Ok(())
    }

    fn fluid_texture(&mut self, id: &str) -> String {
        let Some((namespace, path)) = id.split_once(':') else {
            return PLACEHOLDER.to_owned();
        };
        let key = format!("assets/{namespace}/textures/{path}.png");
        let texture = self
            .files
            .get(&key)
            .cloned()
            .or_else(|| self.read_asset(namespace, &key));
        let Some(texture) = texture else {
            if namespace == "minecraft" && path.starts_with("block/") {
                return id.to_owned();
            }
            self.missing = true;
            return PLACEHOLDER.to_owned();
        };
        let metadata = self
            .files
            .get(&format!("{key}.mcmeta"))
            .cloned()
            .or_else(|| self.read_asset(namespace, &format!("{key}.mcmeta")));
        let atlas_path = if path.starts_with("block/") {
            path.to_owned()
        } else {
            format!("block/moddedmc/fluid/{path}")
        };
        let atlas_key = format!("assets/{namespace}/textures/{atlas_path}.png");
        if let Some(metadata) = metadata {
            self.files.insert(format!("{atlas_key}.mcmeta"), metadata);
        }
        self.files.insert(atlas_key, texture);
        format!("{namespace}:{atlas_path}")
    }

    fn fit_model_geometry(
        &mut self,
        namespace: &str,
        path: &str,
        model: &mut Value,
        uvs_fitted: bool,
    ) -> bool {
        if !uvs_fitted {
            fit_face_uvs(model);
        }
        let mut half_size = false;
        if let Some(Value::String(parent)) = model.get_mut("parent")
            && parent.contains(':')
        {
            let replacement = self.model(parent);
            half_size = self.half_size_models.contains(replacement);
            if replacement != parent {
                *parent = replacement.to_owned();
            }
        }
        if model.get("elements").is_some() {
            half_size = self
                .model_scale_prefixes
                .get(namespace)
                .is_some_and(|prefixes| {
                    prefixes
                        .iter()
                        .any(|prefix| prefix.ends_with('/') && path.starts_with(prefix))
                })
                && fit_oversized_model(model);
        }
        half_size
    }

    fn take_model_value(&mut self, namespace: &str, key: &str) -> Option<(Value, bool)> {
        if let Some(model) = self.prefetched_models.remove(key) {
            return Some((model, true));
        }
        let bytes = self.asset(namespace, key)?;
        let Ok(model) = serde_json::from_slice::<Value>(&bytes) else {
            self.missing = true;
            return None;
        };
        Some((model, false))
    }

    fn model<'a>(&mut self, id: &'a str) -> &'a str {
        if self.resolved_models.contains(id) {
            return id;
        }
        let Some((namespace, path)) = (!id.is_empty() && valid_model(id))
            .then(|| id.split_once(':'))
            .flatten()
        else {
            return PLACEHOLDER;
        };
        if namespace == "minecraft" || namespace == "moddedmc" {
            return id;
        }
        let key = format!("assets/{namespace}/models/{path}.json");
        if !self.visited.insert(key.clone()) {
            return if self.files.contains_key(&key) {
                id
            } else {
                PLACEHOLDER
            };
        }
        let Some((mut model, uvs_fitted)) = self.take_model_value(namespace, &key) else {
            return PLACEHOLDER;
        };
        if !self.normalize_legacy_model(namespace, path, id, &mut model) {
            return PLACEHOLDER;
        }
        let half_size = self.fit_model_geometry(namespace, path, &mut model, uvs_fitted);
        self.resolve_explicit_missing_texture(id, &mut model);
        if let Some(textures) = model.get_mut("textures").and_then(Value::as_object_mut) {
            // 26.3 cuboid models cannot mix the block and item atlases. Legacy
            // entity sprites are not in either atlas. Give these model-only
            // references a block-atlas alias, leaving the original PNG intact.
            let mixed = textures.values().any(|value| {
                value.as_str().is_some_and(|id| {
                    id.split_once(':')
                        .is_some_and(|(_, path)| !path.starts_with("item/"))
                })
            });
            for value in textures.values_mut() {
                let Some(id) = value.as_str() else {
                    continue;
                };
                if matches!(id, "block/chain" | "minecraft:block/chain") {
                    *value = json!("minecraft:block/iron_chain");
                    continue;
                }
                let Some((namespace, path)) = id.split_once(':') else {
                    continue;
                };
                if namespace == "minecraft" || id.starts_with('#') || !valid_model(id) {
                    continue;
                }
                let key = format!("assets/{namespace}/textures/{path}.png");
                if !self.files.contains_key(&key) {
                    if let Some(data) = self.asset(namespace, &key) {
                        self.files.insert(key.clone(), data);
                    } else {
                        *value = Value::String(PLACEHOLDER.to_owned());
                        continue;
                    }
                }
                let metadata_key = format!("{key}.mcmeta");
                if !self.files.contains_key(&metadata_key)
                    && self.visited.insert(metadata_key.clone())
                    && let Some(metadata) = self.read_asset(namespace, &metadata_key)
                {
                    self.files.insert(metadata_key.clone(), metadata);
                }
                if !path.starts_with("block/") && (!path.starts_with("item/") || mixed) {
                    let alias = format!("block/moddedmc/atlas/{path}");
                    let alias_key = format!("assets/{namespace}/textures/{alias}.png");
                    if !self.files.contains_key(&alias_key) {
                        self.files
                            .insert(alias_key.clone(), self.files[&key].clone());
                        if let Some(metadata) = self.files.get(&metadata_key).cloned() {
                            self.files.insert(format!("{alias_key}.mcmeta"), metadata);
                        }
                    }
                    *value = json!(format!("{namespace}:{alias}"));
                }
            }
        }
        self.ensure_model_particle(&mut model);
        if let Ok(bytes) = serde_json::to_vec(&model) {
            if half_size {
                self.half_size_models.insert(id.to_owned());
            }
            self.model_textures
                .insert(key.clone(), ModelTextureSummary::from_value(&model));
            self.files.insert(key, bytes);
            self.resolved_models.insert(id.to_owned());
            id
        } else {
            self.missing = true;
            PLACEHOLDER
        }
    }

    fn normalize_legacy_model(
        &mut self,
        namespace: &str,
        path: &str,
        id: &str,
        model: &mut Value,
    ) -> bool {
        // Legacy Forge's built-in entity renderer is not a stock 26.3 model.
        // Prefer the original inventory sprite; otherwise use the existing
        // explicit placeholder until the port supplies its real renderer.
        if !matches!(
            model.get("parent").and_then(Value::as_str),
            Some("builtin/entity" | "minecraft:builtin/entity")
        ) {
            return true;
        }
        let sprite = format!("assets/{namespace}/textures/{path}.png");
        if path.starts_with("item/")
            && let Some(data) = self.read_asset(namespace, &sprite)
        {
            self.files.insert(sprite, data);
            *model = json!({"parent":"minecraft:item/generated","textures":{"layer0":id}});
            true
        } else {
            tracing::warn!(
                "moddedmc: legacy special renderer unavailable for {id}; using explicit placeholder"
            );
            self.missing = true;
            false
        }
    }

    fn resolve_explicit_missing_texture(&mut self, id: &str, model: &mut Value) {
        // Preserve the visible missing-material state without emitting an invalid
        // model reference to Java. This is not a replacement for the missing art.
        if model.get("textures").is_some_and(Value::is_object)
            && model["textures"].get("missing").is_none()
            && matches!(
                model.get("parent").and_then(Value::as_str),
                Some("block/block" | "minecraft:block/block")
            )
            && model
                .get("elements")
                .and_then(Value::as_array)
                .is_some_and(|elements| {
                    elements.iter().any(|element| {
                        element
                            .get("faces")
                            .and_then(Value::as_object)
                            .is_some_and(|faces| {
                                faces.values().any(|face| {
                                    face.get("texture").and_then(Value::as_str) == Some("#missing")
                                })
                            })
                    })
                })
        {
            model["textures"]["missing"] = json!(PLACEHOLDER);
            self.missing = true;
            tracing::warn!(
                "moddedmc: undefined #missing texture in {id}; using explicit placeholder"
            );
        }
    }

    /// Legacy partial models rendered by a mod's own renderer often omit the
    /// particle slot. The vanilla cuboid baker requires it even for displays.
    fn ensure_model_particle(&self, model: &mut Value) {
        if model
            .get("textures")
            .and_then(|textures| textures.get("particle"))
            .is_some()
        {
            return;
        }
        let mut inherited: BTreeMap<String, Option<String>> = BTreeMap::new();
        if let Some(textures) = model.get("textures").and_then(Value::as_object) {
            for (name, value) in textures {
                inherited.insert(name.clone(), value.as_str().map(str::to_owned));
            }
        }
        let mut next_parent = model
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut seen = HashSet::new();
        while let Some(parent) = next_parent.take() {
            if matches!(parent.as_str(), "block/block" | "minecraft:block/block") {
                break;
            }
            let Some((namespace, path)) = parent.split_once(':') else {
                return; // Other vanilla templates supply their own particle slot.
            };
            if !seen.insert(parent.clone()) {
                return;
            }
            let key = format!("assets/{namespace}/models/{path}.json");
            if let Some(summary) = self.model_textures.get(&key) {
                for (name, value) in &summary.textures {
                    inherited
                        .entry(name.clone())
                        .or_insert_with(|| value.clone());
                }
                next_parent.clone_from(&summary.parent);
            } else if let Some(next) = self
                .files
                .get(&key)
                .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            {
                if let Some(textures) = next.get("textures").and_then(Value::as_object) {
                    for (name, value) in textures {
                        inherited
                            .entry(name.clone())
                            .or_insert_with(|| value.as_str().map(str::to_owned));
                    }
                }
                next_parent = next
                    .get("parent")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            } else {
                return;
            }
        }
        if inherited.contains_key("particle") {
            return;
        }
        let particle = if let Some((name, _)) = inherited.iter().find(|(_, value)| {
            value.as_deref().is_some_and(|id| {
                !id.is_empty()
                    && (valid_model(id)
                        || (!id.contains(':') && valid_model(&format!("minecraft:{id}"))))
            })
        }) {
            format!("#{name}")
        } else if model
            .get("elements")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            "moddedmc:block/empty".to_owned()
        } else {
            return;
        };
        if !model.get("textures").is_some_and(Value::is_object) {
            model["textures"] = json!({});
        }
        model["textures"]["particle"] = json!(particle);
    }

    fn model_merges(&mut self, namespace: &str) -> io::Result<()> {
        let path = format!("assets/{namespace}/moddedmc/model_merges.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return Ok(());
        };
        let Ok(merges) = serde_json::from_slice::<BTreeMap<String, Vec<MergePart>>>(&bytes) else {
            self.missing = true;
            return Ok(());
        };
        for (path, parts) in merges {
            let id = format!("{namespace}:{path}");
            if !valid_model(&id) {
                self.missing = true;
                continue;
            }
            if let Some(model) = self.merge_model_elements(&parts) {
                let key = format!("assets/{namespace}/models/{path}.json");
                self.json(&key, &model)?;
                self.visited.insert(key);
            } else {
                self.missing = true;
            }
        }
        Ok(())
    }

    fn merge_model_elements(&mut self, parts: &[MergePart]) -> Option<Value> {
        const MAX_PARTS: usize = 16;
        if parts.len() > MAX_PARTS {
            return None;
        }
        let mut elements = Vec::new();
        let mut textures = serde_json::Map::new();
        for (index, part) in parts.iter().enumerate() {
            let (id, orientation) = match part {
                MergePart::Model(model) => (model.as_str(), None),
                MergePart::Face { model, face } => (model.as_str(), Some(*face)),
            };
            if self.model(id) != id {
                return None;
            }
            let prefix = format!("part_{index}_");
            let mut model_id = id.to_owned();
            let mut inherited = BTreeMap::new();
            let mut geometry = None;
            let mut visited = HashSet::new();
            while visited.insert(model_id.clone()) {
                let (namespace, path) = model_id.split_once(':')?;
                let key = format!("assets/{namespace}/models/{path}.json");
                let model: Value = serde_json::from_slice(self.files.get(&key)?).ok()?;
                if let Some(raw) = model.get("textures").and_then(Value::as_object) {
                    for (name, value) in raw {
                        inherited.entry(name.clone()).or_insert(value.clone());
                    }
                }
                if geometry.is_none() {
                    geometry = model.get("elements").and_then(Value::as_array).cloned();
                }
                let Some(parent) = model.get("parent").and_then(Value::as_str) else {
                    break;
                };
                parent.clone_into(&mut model_id);
            }
            for (name, mut value) in inherited {
                if let Some(alias) = value.as_str()?.strip_prefix('#') {
                    value = json!(format!("#{prefix}{alias}"));
                }
                if name == "particle" {
                    textures
                        .entry(name.clone())
                        .or_insert_with(|| value.clone());
                }
                textures.insert(format!("{prefix}{name}"), value);
            }
            for mut element in geometry? {
                if let Some(face) = orientation {
                    face.orient(&mut element)?;
                }
                for face in element.get_mut("faces")?.as_object_mut()?.values_mut() {
                    if let Some(alias) = face.get("texture")?.as_str()?.strip_prefix('#') {
                        face["texture"] = json!(format!("#{prefix}{alias}"));
                    }
                }
                elements.push(element);
            }
        }
        let mut model = json!({"elements": elements, "textures": textures});
        self.ensure_model_particle(&mut model);
        Some(model)
    }

    fn sliding_door_shapes(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        self.carrier_shapes(blocks)?;
        let mut shapes = BTreeMap::new();
        for block in blocks
            .iter()
            .filter_map(|assets| Block::from_name(&assets.id))
        {
            let carrier = block.default_state.id.vanilla_view().to_block();
            if !crate::content_doors::CARRIERS
                .iter()
                .any(|(door, _)| *door == carrier)
            {
                continue;
            }
            for state in block.states {
                if let Some(entry) = pumpkin_data::content::state(state.id.as_u32()) {
                    shapes.entry(entry.carrier.as_u16()).or_insert_with(|| {
                        entry
                            .shape
                            .iter()
                            .map(|bounds| {
                                [
                                    bounds.min.x,
                                    bounds.min.y,
                                    bounds.min.z,
                                    bounds.max.x,
                                    bounds.max.y,
                                    bounds.max.z,
                                ]
                            })
                            .collect::<Vec<_>>()
                    });
                }
            }
        }
        if !shapes.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/sliding_door_shapes.json",
                &serde_json::to_value(shapes)?,
            )?;
        }
        Ok(())
    }

    fn declared_mining_wires(&self) -> [DeclaredMiningWire<'_>; 3] {
        [
            DeclaredMiningWire::new(
                &self.dual_tool_wood_blocks,
                &Block::STRIPPED_SPRUCE_WOOD,
                dual_tool_wood_wire,
            ),
            DeclaredMiningWire::new(
                &self.dispenser_mining_blocks,
                &Block::DISPENSER,
                dispenser_mining_wire,
            ),
            DeclaredMiningWire::new(
                &self.brewing_stand_mining_blocks,
                &Block::BREWING_STAND,
                brewing_stand_mining_wire,
            ),
        ]
    }

    /// Export logical shapes for carriers whose stock geometry can differ from native geometry.
    /// Full-cube carrier fallbacks also suppress incorrect render occlusion.
    fn carrier_shapes(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let pool: HashSet<_> = crate::content::full_cube_carriers()
            .map(|(carrier, _)| carrier)
            .collect();
        let mut shapes = CarrierShapeCatalog::default();
        let mut logical_states = BTreeMap::new();
        let mut carriers = CarrierMining::new();
        let mut mining = self.declared_mining_wires();
        let mut hidden_carriers = BTreeMap::new();
        let mut fixed_tripwire_states = BTreeSet::new();
        let mut logical_shapes = Vec::new();
        let mut logical_shape_indices = HashMap::new();
        let mut shape_key = ShapeKey::default();
        let mut liquids = Vec::new();
        let mut dark_carriers = BTreeSet::new();
        for (block, assets) in blocks
            .iter()
            .filter_map(|assets| Some((Block::from_name(&assets.id)?, assets)))
        {
            let fixed_wire = self.fixed_tripwire_blocks.contains(&assets.id);
            let player_restitution = assets.player_restitution;
            let material = mining
                .each_ref()
                .map(|rule| rule.matches_block(&assets.id, block.id.as_u16()));
            for (state, assets) in block.states.iter().zip(&assets.states) {
                let Some(entry) = pumpkin_data::content::state(state.id.as_u32()) else {
                    continue;
                };
                // LightCoordsUtil clamps rendered light to the stock state's emission.
                // A shared carrier must allow darkness. Brighter states still receive
                // the server's block-light data. Never change an unreserved vanilla state.
                if state.luminance == 0
                    && entry.carrier.to_state().luminance != 0
                    && entry.carrier.vanilla_view() != entry.carrier
                {
                    dark_carriers.insert(entry.carrier.as_u16());
                }
                if assets.wall.is_some() {
                    hidden_carriers.insert(state.id.as_u32(), entry.carrier.as_u16());
                }
                let full_cube = pool.contains(&entry.carrier);
                let Some((non_cube, comparator_carrier)) = logical_carrier_shape_options(
                    entry.carrier,
                    full_cube,
                    assets,
                    player_restitution,
                ) else {
                    continue;
                };
                if !assets.multipart && pumpkin_data::content::fluid_at_state(state.id).is_some() {
                    liquids.push(entry.carrier.as_u16());
                    continue;
                }
                if full_cube {
                    shapes.record_full_cube(&entry);
                }
                if !shape_key.read(
                    state,
                    assets.player_collision.as_deref(),
                    player_restitution,
                ) || (!comparator_carrier && !non_cube && shape_key.is_full_cube())
                {
                    continue;
                }
                let index =
                    shape_key.catalog_index(&mut logical_shape_indices, &mut logical_shapes);
                if let Some(index) = index {
                    record_fixed_tripwire(&mut fixed_tripwire_states, fixed_wire, &entry);
                    carriers.record(&entry);
                    for (rule, selected) in mining.iter_mut().zip(material) {
                        rule.record(selected, &entry);
                    }
                    logical_states.insert(
                        state.id.as_u32(),
                        [usize::from(entry.carrier.as_u16()), index],
                    );
                }
            }
        }
        let [wood_mining, dispenser_mining, brewing_mining] = mining.map(|rule| rule.states);
        if !logical_states.is_empty() || !hidden_carriers.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/logical_block_shapes.json",
                &serde_json::json!({
                    "shapes": logical_shapes,
                    "states": logical_states,
                    "hidden_carriers": hidden_carriers,
                    "fixed_tripwire": fixed_tripwire_states,
                    "chest_mining": carriers.chest,
                    "wool_mining": carriers.wool,
                    "dual_tool_wood_mining": wood_mining,
                    "dispenser_mining": dispenser_mining,
                    "brewing_stand_mining": brewing_mining,
                }),
            )?;
        }
        self.write_carrier_shapes(shapes)?;
        self.write_opaque_leaf_carriers(blocks)?;
        self.write_carrier_overlays(dark_carriers, liquids)
    }

    fn write_opaque_leaf_carriers(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let opaque_leaves = opaque_leaves::collect(blocks);
        if !opaque_leaves.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/opaque_leaf_carriers.json",
                &serde_json::to_value(opaque_leaves)?,
            )?;
        }
        Ok(())
    }

    fn write_carrier_overlays(
        &mut self,
        dark_carriers: BTreeSet<u16>,
        mut liquids: Vec<u16>,
    ) -> io::Result<()> {
        if !dark_carriers.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/dark_carriers.json",
                &serde_json::to_value(dark_carriers)?,
            )?;
        }
        if !liquids.is_empty() {
            liquids.sort_unstable();
            self.json(
                "assets/moddedmc/moddedmc/liquid_carriers.json",
                &serde_json::to_value(liquids)?,
            )?;
        }
        Ok(())
    }

    fn write_carrier_shapes(&mut self, mut shapes: CarrierShapeCatalog) -> io::Result<()> {
        let explicit: BTreeMap<_, _> = std::mem::take(&mut shapes.explicit)
            .into_iter()
            .filter_map(|(id, shape)| shape.map(|shape| (id, shape)))
            .collect();
        let shapes = shapes.finish();
        if !shapes.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/carrier_shapes.json",
                &serde_json::to_value(shapes)?,
            )?;
        }
        if !explicit.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/carrier_explicit_shapes.json",
                &serde_json::to_value(explicit)?,
            )?;
        }
        Ok(())
    }

    fn trapdoor_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut carriers = BTreeSet::new();
        let mut models = BTreeSet::new();
        for block in blocks {
            if block.states.first().is_none_or(|state| !state.trapdoor) {
                continue;
            }
            if let Some(registered) = Block::from_name(&block.id) {
                carriers.extend(
                    registered
                        .states
                        .iter()
                        .map(|state| state.id.vanilla_view().as_u16()),
                );
                models.extend(block.states.iter().map(|state| state.model.as_str()));
            }
        }
        if carriers.is_empty() {
            return Ok(());
        }
        self.json(
            "assets/moddedmc/moddedmc/trapdoors.json",
            &serde_json::to_value(carriers)?,
        )?;
        let textures: BTreeSet<_> = models
            .into_iter()
            .flat_map(|id| {
                let Some((namespace, path)) = id.split_once(':') else {
                    return Vec::new();
                };
                let key = format!("assets/{namespace}/models/{path}.json");
                let Some(model) = self
                    .files
                    .get(&key)
                    .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
                else {
                    return Vec::new();
                };
                model["textures"]
                    .as_object()
                    .into_iter()
                    .flat_map(|textures| textures.values())
                    .filter_map(Value::as_str)
                    .filter(|id| valid_model(id) && !id.starts_with("minecraft:"))
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        let connected: Vec<_> = textures
            .into_iter()
            .filter(|id| {
                id.split_once(':').is_some_and(|(namespace, path)| {
                    self.include_connected_texture(namespace, path)
                })
            })
            .collect();
        if !connected.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/trapdoor-textures.json",
                &serde_json::to_value(connected)?,
            )?;
        }
        Ok(())
    }

    fn opaque_connected_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut catalog = BTreeMap::new();
        let mut bindings = HashMap::new();
        for block in blocks {
            let [assets] = block.states.as_slice() else {
                continue;
            };
            if assets.model.is_empty() || !assets.rotating_model.is_empty() {
                continue;
            }
            let Some((namespace, path)) = block.id.split_once(':') else {
                continue;
            };
            let sprites = bindings
                .entry(namespace)
                .or_insert_with(|| opaque_connected_textures(namespace));
            let Some(sprite) = sprites.get(path) else {
                continue;
            };
            let Some((source, texture)) = sprite.split_once(':') else {
                continue;
            };
            if self.include_connected_texture(source, texture)
                && let Some(registered) = Block::from_name(&block.id)
            {
                catalog.insert(
                    registered.default_state.id.vanilla_view().as_u16(),
                    sprite.clone(),
                );
            }
        }
        if !catalog.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/opaque-connected-textures.json",
                &serde_json::to_value(catalog)?,
            )?;
        }
        Ok(())
    }

    fn include_connected_texture(&mut self, namespace: &str, path: &str) -> bool {
        let key = format!("assets/{namespace}/textures/{path}_connected.png");
        if self.files.contains_key(&key) {
            return true;
        }
        let Some(texture) = self.read_asset(namespace, &key) else {
            return false;
        };
        self.files.insert(key, texture);
        true
    }

    fn glass_render_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut entries = BTreeMap::new();
        let mut cull_groups = BTreeMap::new();
        let mut pillar_windows = BTreeMap::new();
        let mut windows_by_namespace = HashMap::new();
        for block in blocks {
            let Some(registered) = Block::from_name(&block.id) else {
                continue;
            };
            if !block
                .states
                .iter()
                .any(|state| state.glass_render.is_some())
            {
                continue;
            }
            let (namespace, path) = block.id.split_once(':').unwrap_or(("minecraft", &block.id));
            let windows = windows_by_namespace.entry(namespace).or_insert_with(|| {
                let file = format!("assets/{namespace}/moddedmc/pillar_glass.json");
                shipped_asset(&file)
                    .and_then(|file| read_shipped_asset(&file))
                    .and_then(|data| serde_json::from_slice::<BTreeMap<String, String>>(&data).ok())
                    .unwrap_or_default()
            });
            let window = windows.get(path).filter(|sprite| {
                valid_model(sprite) && sprite.starts_with(&format!("{namespace}:block/"))
            });
            if let Some((source, sprite)) = window.and_then(|sprite| sprite.split_once(':')) {
                self.include_connected_texture(source, sprite);
            }
            let mut block_group = None;
            for (state, assets) in registered.states.iter().zip(&block.states) {
                if let Some(render) = assets.glass_render {
                    let carrier = state.id.vanilla_view().as_u16();
                    entries.insert(carrier, u8::from(render != GlassRender::Cutout));
                    if let Some(sprite) = window
                        && let Some(axis) = registered.properties(state.id).and_then(|properties| {
                            properties.to_props().iter().find_map(|entry| {
                                let value = entry.value_str();
                                (entry.key_str() == "axis" && matches!(value, "x" | "y" | "z"))
                                    .then(|| value.to_owned())
                            })
                        })
                    {
                        pillar_windows.insert(carrier, json!([axis, sprite]));
                    } else if render != GlassRender::Fluid {
                        let group = *block_group.get_or_insert(carrier);
                        if carrier != group {
                            cull_groups.insert(carrier, group);
                        }
                    }
                }
            }
        }
        if !entries.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/glass_render.json",
                &serde_json::to_value(entries)?,
            )?;
        }
        if !cull_groups.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/glass_cull_groups.json",
                &serde_json::to_value(cull_groups)?,
            )?;
        }
        if !pillar_windows.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/pillar_glass.json",
                &serde_json::to_value(pillar_windows)?,
            )?;
        }
        Ok(())
    }

    fn beacon_colors(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut colors = BTreeMap::new();
        for block in blocks {
            let Some(registered) = Block::from_name(&block.id) else {
                continue;
            };
            for (state, assets) in registered.states.iter().zip(&block.states) {
                if let Some(color) = assets.beacon_color {
                    colors.insert(state.id.vanilla_view().as_u16(), color);
                }
            }
        }
        if !colors.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/beacon_colors.json",
                &serde_json::to_value(colors)?,
            )?;
        }
        Ok(())
    }

    fn scaffolding_catalog(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let mut carriers = BTreeMap::new();
        let mut models = HashMap::new();
        for block in blocks {
            if block
                .states
                .first()
                .is_none_or(|state| state.scaffolding.is_none())
            {
                continue;
            }
            let Some(registered) = Block::from_name(&block.id) else {
                continue;
            };
            for (state, assets) in registered.states.iter().zip(&block.states) {
                let Some(bottom) = assets.scaffolding else {
                    continue;
                };
                let shifts = models
                    .entry(assets.model.as_str())
                    .or_insert_with(|| self.scaffolding_textures(&assets.model));
                carriers.insert(
                    state.id.vanilla_view().as_u16(),
                    json!([bottom, block.id, shifts]),
                );
            }
        }
        if !carriers.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/scaffolding.json",
                &serde_json::to_value(carriers)?,
            )?;
        }
        Ok(())
    }

    fn scaffolding_textures(&mut self, model: &str) -> BTreeMap<String, u8> {
        let Some((namespace, path)) = model.split_once(':') else {
            return BTreeMap::new();
        };
        let key = format!("assets/{namespace}/models/{path}.json");
        let Some(model) = self
            .files
            .get(&key)
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        else {
            return BTreeMap::new();
        };
        let mut shifts = BTreeMap::new();
        for (slot, size) in [("side", 2), ("inside", 2), ("casing", 8)] {
            let Some(id) = model["textures"][slot]
                .as_str()
                .filter(|id| valid_model(id))
            else {
                continue;
            };
            let (source, path) = id.split_once(':').unwrap_or((namespace, id));
            if !self.include_connected_texture(source, path) {
                continue;
            }
            shifts.insert(format!("{source}:{path}"), size);
        }
        shifts
    }

    fn asset(&mut self, namespace: &str, path: &str) -> Option<Vec<u8>> {
        let bytes = self.read_asset(namespace, path);
        self.missing |= bytes.is_none();
        bytes
    }

    fn read_asset(&mut self, namespace: &str, path: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.prefetched.remove(path) {
            return Some(bytes);
        }
        if self.prefetched_absent.contains(path) {
            return None;
        }
        if let Some(file) = shipped_asset(path) {
            return read_shipped_asset(&file);
        }
        self.read_jar_asset(namespace, path)
    }

    fn prefetch_keys(&mut self, keys: HashSet<String>) -> Vec<(String, Vec<u8>)> {
        if keys.is_empty() {
            return Vec::new();
        }
        let mut disk_files = Vec::new();
        let mut archive_batches: HashMap<usize, ArchiveBatch> = HashMap::new();
        let mut unshipped = BTreeMap::<String, Vec<String>>::new();
        {
            let mut roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
            for key in keys {
                if self.prefetched.contains_key(&key)
                    || self.prefetched_models.contains_key(&key)
                    || self.prefetched_absent.contains(&key)
                {
                    continue;
                }
                if let Some(asset) = roots.find(&key) {
                    match asset {
                        ShippedAsset::File(file) => disk_files.push((file, key)),
                        ShippedAsset::Archive(archive, index, size) => {
                            if size <= MAX_ASSET {
                                let ptr = Arc::as_ptr(&archive) as usize;
                                archive_batches
                                    .entry(ptr)
                                    .or_insert_with(|| (archive, Vec::new()))
                                    .1
                                    .push((key, index));
                            } else {
                                self.prefetched_absent.insert(key);
                            }
                        }
                    }
                } else if let Some((namespace, _)) = key
                    .strip_prefix("assets/")
                    .and_then(|path| path.split_once('/'))
                {
                    unshipped.entry(namespace.to_owned()).or_default().push(key);
                } else {
                    self.prefetched_absent.insert(key);
                }
            }
        }
        let mut loaded: Vec<(String, Vec<u8>)> = disk_files
            .into_par_iter()
            .filter_map(|(file, key)| Some((key, read_shipped_file(&file)?)))
            .collect();
        let archive_results: Vec<Vec<(String, Vec<u8>)>> = archive_batches
            .into_par_iter()
            .map(|(_, (archive, items))| archive.read_batch_capped(&items, MAX_ASSET))
            .collect();
        for batch in archive_results {
            loaded.extend(batch);
        }
        for (namespace, ns_keys) in unshipped {
            let Some(jar) = self.jar(&namespace) else {
                self.prefetched_absent.extend(ns_keys);
                continue;
            };
            let jar = &*jar;
            let results: Vec<(String, Option<Vec<u8>>)> = ns_keys
                .into_par_iter()
                .map_init(
                    || jar.clone(),
                    |jar, key| {
                        let bytes = read_jar_entry(jar, &key);
                        (key, bytes)
                    },
                )
                .collect();
            for (key, bytes) in results {
                if let Some(bytes) = bytes {
                    loaded.push((key, bytes));
                } else {
                    self.prefetched_absent.insert(key);
                }
            }
        }
        loaded
    }

    /// Reads, parses, and UV-normalizes block/item models, their transitive parents, and
    /// referenced textures/mcmeta in parallel so the pack build avoids serial I/O and JSON work.
    fn prefetch_models(&mut self, blocks: &[BlockAssets], items: &[ItemAssets]) {
        const MAX_PARENT_HOPS: usize = 4;

        let ids = blocks
            .iter()
            .flat_map(|block| {
                block
                    .states
                    .iter()
                    .flat_map(|state| [&state.model, &state.rotating_model, &state.overflow_body])
            })
            .chain(blocks.iter().map(|block| &block.item_model))
            .chain(items.iter().map(|item| &item.model));
        let mut model_keys = HashSet::new();
        for id in ids {
            if let Some((namespace, path)) = id.split_once(':')
                && namespace != "minecraft"
                && namespace != "moddedmc"
                && valid_model(id)
            {
                model_keys.insert(format!("assets/{namespace}/models/{path}.json"));
            }
        }

        let mut seen_models = HashSet::new();
        let mut texture_keys = HashSet::new();
        for _ in 0..MAX_PARENT_HOPS {
            model_keys.retain(|key| seen_models.insert(key.clone()));
            if model_keys.is_empty() {
                break;
            }
            let raw_models = self.prefetch_keys(std::mem::take(&mut model_keys));
            if raw_models.is_empty() {
                break;
            }
            let parsed: Vec<_> = raw_models
                .into_par_iter()
                .map(|(key, bytes)| {
                    let Ok(mut model) = serde_json::from_slice::<Value>(&bytes) else {
                        return (key, Err(bytes), None, Vec::new());
                    };
                    fit_face_uvs(&mut model);
                    let mut parent_key = None;
                    let mut tex_keys = Vec::new();
                    if let Some(parent) = model.get("parent").and_then(Value::as_str) {
                        if matches!(parent, "builtin/entity" | "minecraft:builtin/entity") {
                            if let Some(rest) = key.strip_prefix("assets/")
                                && let Some((namespace, model_rel)) = rest.split_once("/models/")
                                && let Some(path) = model_rel.strip_suffix(".json")
                                && path.starts_with("item/")
                            {
                                tex_keys.push(format!("assets/{namespace}/textures/{path}.png"));
                            }
                        } else if let Some((namespace, path)) = parent.split_once(':')
                            && namespace != "minecraft"
                            && namespace != "moddedmc"
                            && valid_model(parent)
                        {
                            parent_key = Some(format!("assets/{namespace}/models/{path}.json"));
                        }
                    }
                    if let Some(textures) = model.get("textures").and_then(Value::as_object) {
                        for value in textures.values() {
                            let Some(id) = value.as_str() else {
                                continue;
                            };
                            let Some((namespace, path)) = id.split_once(':') else {
                                continue;
                            };
                            if namespace == "minecraft" || id.starts_with('#') || !valid_model(id) {
                                continue;
                            }
                            let png = format!("assets/{namespace}/textures/{path}.png");
                            tex_keys.push(format!("{png}.mcmeta"));
                            tex_keys.push(png);
                        }
                    }
                    (key, Ok(model), parent_key, tex_keys)
                })
                .collect();

            for (key, model, parent_key, tex_keys) in parsed {
                match model {
                    Ok(model) => {
                        self.prefetched_models.insert(key, model);
                    }
                    Err(bytes) => {
                        self.prefetched.insert(key, bytes);
                    }
                }
                if let Some(parent_key) = parent_key {
                    model_keys.insert(parent_key);
                }
                texture_keys.extend(tex_keys);
            }
        }

        let loaded_textures = self.prefetch_keys(texture_keys);
        self.prefetched.extend(loaded_textures);
    }

    fn has_jar(&mut self, namespace: &str) -> bool {
        self.jar(namespace).is_some()
    }

    fn record_missing_optional(&mut self, namespace: &str, message: &str) {
        if self.has_jar(namespace) {
            tracing::warn!("{message}");
        } else {
            *self
                .missing_optional_assets
                .entry(namespace.to_owned())
                .or_default() += 1;
            tracing::debug!("{message}");
        }
    }

    fn jar(&mut self, namespace: &str) -> Option<&mut AssetJar> {
        self.jars
            .entry(namespace.to_owned())
            .or_insert_with(|| open_jar(namespace, &mut self.jar_namespaces))
            .as_mut()
    }

    fn read_jar_asset(&mut self, namespace: &str, path: &str) -> Option<Vec<u8>> {
        read_jar_entry(self.jar(namespace)?, path)
    }

    #[cfg(test)]
    fn write_zip<W: Write + Seek>(&self, writer: W) -> io::Result<W> {
        let files: Vec<(String, Vec<u8>)> = self
            .files
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let per_file: Vec<([u8; 32], usize)> = files
            .iter()
            .map(|(_, bytes)| ([0u8; 32], bytes.len()))
            .collect();
        let (writer, _) = Self::write_zip_consuming(files, per_file, writer)?;
        Ok(writer)
    }

    fn write_zip_consuming<W: Write + Seek>(
        files: Vec<(String, Vec<u8>)>,
        per_file: Vec<([u8; 32], usize)>,
        writer: W,
    ) -> io::Result<(W, Vec<HashedPackFile>)> {
        // Deflating ~100k entries is CPU bound. Contiguous slices are compressed into separate
        // archives in parallel (dropping each file's uncompressed bytes immediately after writing),
        // then merged in order directly into `writer` without buffering a full copy in RAM.
        type ChunkEntry = (String, Vec<u8>, [u8; 32], usize);
        let file_count = files.len();
        let chunk_len = file_count.div_ceil(rayon::current_num_threads()).max(1);
        let mut chunks: Vec<Vec<ChunkEntry>> = Vec::new();
        let mut iter = files
            .into_iter()
            .zip(per_file)
            .map(|((name, bytes), (digest, size))| (name, bytes, digest, size));
        loop {
            let chunk: Vec<_> = iter.by_ref().take(chunk_len).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(chunk);
        }
        let parts = chunks
            .into_par_iter()
            .map(|chunk| -> io::Result<(Vec<u8>, Vec<HashedPackFile>)> {
                let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
                let deflated = SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .compression_level(Some(1));
                let stored =
                    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
                let mut meta = Vec::with_capacity(chunk.len());
                for (name, bytes, digest, size) in chunk {
                    let options = if std::path::Path::new(&name).extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("ogg") || ext.eq_ignore_ascii_case("png")
                    }) {
                        stored
                    } else {
                        deflated
                    };
                    zip.start_file(&name, options)?;
                    zip.write_all(&bytes)?;
                    drop(bytes);
                    meta.push(HashedPackFile {
                        path: name,
                        digest,
                        size,
                    });
                }
                Ok((zip.finish()?.into_inner(), meta))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut zip = ZipWriter::new(writer);
        let mut hashed = Vec::with_capacity(file_count);
        for (part, meta) in parts {
            zip.merge_archive(ZipArchive::new(io::Cursor::new(part))?)?;
            hashed.extend(meta);
        }
        Ok((zip.finish()?, hashed))
    }

    #[cfg(test)]
    fn catalog(&self, version: &str, cache: &FilePath) -> io::Result<Option<CatalogFiles>> {
        let hashed: Vec<HashedPackFile> = self
            .files
            .iter()
            .map(|(path, bytes)| HashedPackFile {
                path: path.clone(),
                digest: Sha256::digest(bytes).into(),
                size: bytes.len(),
            })
            .collect();
        Self::catalog_from_hashed(&hashed, version, cache)
    }

    fn catalog_from_hashed(
        hashed: &[HashedPackFile],
        version: &str,
        cache: &FilePath,
    ) -> io::Result<Option<CatalogFiles>> {
        #[derive(serde::Serialize)]
        struct AssetEntry<'a> {
            path: &'a str,
            sha256: &'a str,
            size: usize,
        }
        #[derive(serde::Serialize)]
        struct Manifest<'a> {
            pack_version: &'a str,
            assets: Vec<AssetEntry<'a>>,
        }

        if hashed.len() > MAX_CATALOG_FILES
            || hashed.iter().any(|file| file.size as u64 > MAX_ASSET)
            || hashed.iter().map(|file| file.size).sum::<usize>() > 256 * 1024 * 1024
        {
            tracing::warn!("moddedmc: asset catalog exceeds companion limits");
            return Ok(None);
        }
        let file_count = hashed.len();
        let hex_digests: Vec<[u8; 64]> = hashed.iter().map(|f| hex_sha256(&f.digest)).collect();
        let mut seen_digests = HashSet::with_capacity(file_count);
        let mut blob_paths = String::new();
        let mut blob_entries = Vec::with_capacity(file_count);
        for file in hashed {
            if seen_digests.insert(file.digest)
                && let (Ok(start), Ok(len)) = (
                    u32::try_from(blob_paths.len()),
                    u32::try_from(file.path.len()),
                )
            {
                blob_paths.push_str(&file.path);
                blob_entries.push((file.digest, start, len));
            }
        }
        let assets: Vec<AssetEntry<'_>> = hashed
            .iter()
            .zip(&hex_digests)
            .map(|(file, sha256)| AssetEntry {
                path: &file.path,
                sha256: std::str::from_utf8(sha256).unwrap_or(""),
                size: file.size,
            })
            .collect();
        let manifest = serde_json::to_vec(&Manifest {
            pack_version: version,
            assets,
        })?;
        if manifest.len() > MAX_CATALOG_MANIFEST {
            tracing::warn!("moddedmc: asset catalog exceeds companion limits");
            return Ok(None);
        }
        let manifest_hash: [u8; 32] = Sha256::digest(&manifest).into();
        let manifest_size = manifest.len() as u64;
        let blob_index = BlobIndex::from_parts(blob_entries, blob_paths);
        let blob_bytes = blob_index.encode()?;
        let blob_index_size = blob_bytes.len() as u64;
        let manifest_path = cache.join(manifest_file_name(&manifest_hash));
        let blob_index_path = cache.join(blob_index_file_name(&manifest_hash));
        let (manifest_res, blob_res) = rayon::join(
            || write_atomic_file(cache, &manifest_path, &manifest),
            || write_atomic_file(cache, &blob_index_path, &blob_bytes),
        );
        manifest_res?;
        blob_res?;
        Ok(Some(CatalogFiles {
            manifest_hash,
            manifest_size,
            manifest_path,
            blob_index_path,
            blob_index_size,
        }))
    }
}

fn tint_layers(tints: &BTreeMap<u8, ModelTint>) -> Vec<Value> {
    let Some((&last, _)) = tints.last_key_value() else {
        return Vec::new();
    };
    (0..=last)
        .map(|index| {
            let color = tints.get(&index).map_or(0xFF_FFFF, |tint| tint.item_rgb);
            json!({"type": "minecraft:constant", "value": color})
        })
        .collect()
}

/// Reference the stock client's compass frames; no vanilla textures are redistributed.
fn compass_item_definition() -> Value {
    let entries: Vec<_> = (0..=32).map(|step| {
        let frame = (step + 16) % 32;
        json!({
            "threshold": if step == 0 {0.0} else {f64::from(step)-0.5},
            "model": {"type":"minecraft:model","model":format!("minecraft:item/compass_{frame:02}")}
        })
    }).collect();
    let dispatch = |target| {
        json!({
            "type": "minecraft:range_dispatch",
            "property": "minecraft:compass",
            "target": target,
            "scale": 32.0,
            "entries": entries,
        })
    };
    json!({"model": {
        "type": "minecraft:condition",
        "property": "minecraft:has_component",
        "component": "minecraft:lodestone_tracker",
        "on_true": dispatch("lodestone"),
        "on_false": dispatch("spawn"),
    }})
}

pub fn opaque_connected_textures(namespace: &str) -> BTreeMap<String, String> {
    let file = format!("assets/{namespace}/moddedmc/opaque_connected_textures.json");
    let mut bindings = shipped_asset(&file)
        .and_then(|path| read_shipped_asset(&path))
        .and_then(|data| serde_json::from_slice::<BTreeMap<String, String>>(&data).ok())
        .unwrap_or_default();
    let prefix = format!("{namespace}:block/");
    bindings.retain(|_, sprite| sprite.starts_with(&prefix) && valid_model(sprite));
    bindings
}

// Add-ons can provide display parts without adding a block or item of their own.
fn display_asset_namespaces() -> BTreeSet<String> {
    let mut namespaces = BTreeSet::new();
    let roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
    for root in &roots.all {
        match root {
            AssetRoot::Dir(dir) => {
                for entry in fs::read_dir(dir.join("assets"))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if entry.path().join("moddedmc/display_parts.json").is_file()
                        && let Ok(namespace) = entry.file_name().into_string()
                        && valid_model(&format!("{namespace}:display"))
                    {
                        namespaces.insert(namespace);
                    }
                }
            }
            AssetRoot::Mmc(archive) => {
                for path in archive.asset_paths() {
                    if let Some(rest) = path.strip_prefix("assets/")
                        && let Some((namespace, tail)) = rest.split_once('/')
                        && tail == "moddedmc/display_parts.json"
                        && valid_model(&format!("{namespace}:display"))
                    {
                        namespaces.insert(namespace.to_owned());
                    }
                }
            }
        }
    }
    namespaces
}

fn shipped_asset(path: &str) -> Option<ShippedAsset> {
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .find(path)
}

fn sound_id(id: &str) -> Option<(&str, &str)> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    valid_model(&format!("{namespace}:{path}")).then_some((namespace, path))
}

fn sound_references(event: &Value) -> impl Iterator<Item = (&str, bool)> {
    event
        .get("sounds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|sound| {
            let id = sound.as_str().or_else(|| sound.get("name")?.as_str())?;
            Some((
                id,
                sound.get("type").and_then(Value::as_str) == Some("event"),
            ))
        })
}

fn shipped_languages(directory: &str) -> BTreeSet<String> {
    let mut languages = BTreeSet::new();
    let prefix = format!("{directory}/");
    let roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
    for root in &roots.all {
        match root {
            AssetRoot::Dir(dir) => {
                for entry in fs::read_dir(dir.join(directory))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if let Ok(name) = entry.file_name().into_string()
                        && let Some(path) = language_path(directory, &name)
                    {
                        languages.insert(path);
                    }
                }
            }
            AssetRoot::Mmc(archive) => {
                for path in archive.asset_paths() {
                    if let Some(name) = path.strip_prefix(&prefix)
                        && !name.contains('/')
                        && let Some(lang) = language_path(directory, name)
                    {
                        languages.insert(lang);
                    }
                }
            }
        }
    }
    languages
}

fn valid_word_list(namespace: &str, path: &str) -> bool {
    path.len() <= 256
        && FilePath::new(path)
            .extension()
            .is_some_and(|ext| ext == "txt")
        && valid_model(&format!("{namespace}:{path}"))
}

#[test]
fn word_lists_stay_within_the_declaring_namespace() {
    assert!(valid_word_list("example", "words/es_es/treasure.txt"));
    for invalid in [
        "../other/words.txt",
        "words//x.txt",
        "other:words.txt",
        "words/data.json",
        "words/a.txt/../b.txt",
    ] {
        assert!(!valid_word_list("example", invalid));
    }
}

fn language_path(directory: &str, name: &str) -> Option<String> {
    let locale = name.strip_suffix(".json")?;
    (!locale.is_empty()
        && locale
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'))
    .then(|| format!("{directory}/{name}"))
}

pub fn read_shipped_asset(asset: &ShippedAsset) -> Option<Vec<u8>> {
    match asset {
        ShippedAsset::File(file) => read_shipped_file(file),
        ShippedAsset::Archive(archive, index, size) => {
            if *size > MAX_ASSET {
                return None;
            }
            archive.read_index_capped(*index, MAX_ASSET)
        }
    }
}

pub fn read_shipped_file(file: &std::path::Path) -> Option<Vec<u8>> {
    let file = File::open(file).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_ASSET {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).ok()?);
    file.take(MAX_ASSET).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// A local jar held in memory: the pack build reads thousands of its entries, and reading
/// each one through a file handle costs a seek and a read call.
type AssetJar = ZipArchive<io::Cursor<Arc<[u8]>>>;

fn open_asset_jar(path: &FilePath) -> Option<AssetJar> {
    let bytes: Arc<[u8]> = fs::read(path).ok()?.into();
    AssetJar::new(io::Cursor::new(bytes)).ok()
}

fn read_jar_entry(jar: &mut AssetJar, path: &str) -> Option<Vec<u8>> {
    let file = jar.by_name(path).ok()?;
    if file.size() > MAX_ASSET {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(file.size()).ok()?);
    file.take(MAX_ASSET + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_ASSET).then_some(bytes)
}

fn packaged_assets_only() -> bool {
    std::env::var_os("MODDEDMC_PACKAGED_ASSETS_ONLY").is_some_and(|value| value == "1")
}

// None means the archive itself could not be read, as distinct from a
// readable archive with no resources for this namespace.
type JarNamespaces = HashMap<PathBuf, Option<HashSet<String>>>;

fn named_jar(path: &FilePath, namespace: &str, hyphenated: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            [namespace, hyphenated].into_iter().any(|prefix| {
                name.starts_with(prefix) && name.as_bytes().get(prefix.len()) == Some(&b'-')
            }) && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
        })
}

fn damaged_jar(namespace: &str, namespaces: &JarNamespaces) -> bool {
    let hyphenated = namespace.replace('_', "-");
    namespaces
        .iter()
        .any(|(path, known)| known.is_none() && named_jar(path, namespace, &hyphenated))
}

fn open_jar(namespace: &str, namespaces: &mut JarNamespaces) -> Option<AssetJar> {
    if packaged_assets_only() {
        return None;
    }
    let mut candidates: Vec<PathBuf> = std::env::var_os("MODDEDMC_ASSET_JARS")
        .into_iter()
        .flat_map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    let directories = std::env::current_dir().map_or_else(
        |_| Vec::new(),
        |dir| {
            dir.ancestors()
                .map(|parent| parent.join("cache"))
                .collect::<Vec<_>>()
        },
    );
    let hyphenated = namespace.replace('_', "-");
    for directory in directories {
        let mut jars: Vec<_> = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.path())
            .filter(|path| named_jar(path, namespace, &hyphenated))
            .collect();
        jars.sort();
        candidates.extend(jars.into_iter().rev());
    }
    select_jar(namespace, candidates, namespaces)
}

fn select_jar(
    namespace: &str,
    candidates: Vec<PathBuf>,
    namespaces: &mut JarNamespaces,
) -> Option<AssetJar> {
    for path in candidates {
        if namespaces.get(&path).is_some_and(|known| {
            known
                .as_ref()
                .is_none_or(|names| !names.contains(namespace))
        }) {
            continue;
        }
        let Some(mut zip) = open_asset_jar(&path) else {
            tracing::warn!("moddedmc: cannot read local asset JAR {}", path.display());
            namespaces.insert(path, None);
            continue;
        };
        let known = namespaces
            .entry(path.clone())
            .or_default()
            .get_or_insert_with(|| {
                let mut known = HashSet::new();
                for name in zip.file_names().flatten() {
                    if let Some((ns, _)) =
                        name.strip_prefix("assets/").and_then(|p| p.split_once('/'))
                        && !known.contains(ns)
                    {
                        known.insert(ns.to_owned());
                    }
                }
                known
            });
        if known.contains(namespace)
            && (namespace != "minecraft" || matching_client_assets(&mut zip))
        {
            tracing::info!("moddedmc: using local {} resource assets", path.display());
            return Some(zip);
        }
    }
    None
}

#[test]
fn multipart_registered_fallback_leaves_unknown_or_broken_assets_unchanged() -> io::Result<()> {
    let present = content_multipart::Multipart::read(
        br#"{"multipart":[{"apply":{"model":"demo:block/core"}}]}"#,
    )
    .map(MultipartSource::Present)
    .ok_or_else(|| io::Error::other("valid multipart"))?;
    assert!(present.use_registered_fallback(Some(0), false));
    assert!(!present.use_registered_fallback(Some(1), false));
    assert!(present.use_registered_fallback(Some(1), true));
    assert!(!present.use_registered_fallback(None, true));
    assert!(MultipartSource::Absent.use_registered_fallback(None, false));
    assert!(!MultipartSource::Invalid.use_registered_fallback(None, false));
    Ok(())
}

#[test]
fn damaged_named_jar_is_distinct_from_absent_artwork() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test-mod-1.jar");
    fs::write(&path, b"not a zip")?;
    let mut seen = JarNamespaces::new();
    assert!(!damaged_jar("test_mod", &seen));
    assert!(select_jar("other", vec![path], &mut seen).is_none());
    assert!(damaged_jar("test_mod", &seen));
    assert!(!damaged_jar("other", &seen));
    let empty = dir.path().join("other-1.jar");
    ZipWriter::new(File::create(&empty)?).finish()?;
    assert!(select_jar("other", vec![empty], &mut seen).is_none());
    assert!(!damaged_jar("other", &seen));
    Ok(())
}

#[test]
fn item_and_tinted_item_json_match_serde_json_byte_for_byte() -> io::Result<()> {
    let mut pack = Pack::default();
    pack.prefetched.insert(
        "assets/demo/models/item/plain.json".into(),
        br#"{"parent":"minecraft:item/generated"}"#.to_vec(),
    );
    pack.prefetched.insert(
        "assets/demo/models/item/tinted.json".into(),
        br#"{"parent":"minecraft:item/generated"}"#.to_vec(),
    );
    pack.item("assets/demo/items/plain.json", "demo:item/plain")?;
    // Second call hits `resolved_models` cache directly.
    pack.item("assets/demo/items/plain2.json", "demo:item/plain")?;

    let mut tints = BTreeMap::new();
    tints.insert(
        0,
        ModelTint {
            kind: 0,
            rgb: 0x3F_76E4,
            item_rgb: 0x3F_76E4,
            position_noise: None,
        },
    );
    tints.insert(
        2,
        ModelTint {
            kind: 0,
            rgb: 0x12_3456,
            item_rgb: 0x12_3456,
            position_noise: None,
        },
    );
    pack.tinted_item("assets/demo/items/tinted.json", "demo:item/tinted", &tints)?;

    let expected_plain = serde_json::to_vec(&json!({
        "model": {
            "type": "minecraft:model",
            "model": "demo:item/plain",
        }
    }))?;
    let expected_tinted = serde_json::to_vec(&json!({
        "model": {
            "type": "minecraft:model",
            "model": "demo:item/tinted",
            "tints": [
                { "type": "minecraft:constant", "value": 0x3F_76E4 },
                { "type": "minecraft:constant", "value": 0xFF_FFFF },
                { "type": "minecraft:constant", "value": 0x12_3456 },
            ],
        }
    }))?;

    assert_eq!(
        pack.files
            .get("assets/demo/items/plain.json")
            .map(Vec::as_slice),
        Some(expected_plain.as_slice()),
    );
    assert_eq!(
        pack.files
            .get("assets/demo/items/plain2.json")
            .map(Vec::as_slice),
        Some(expected_plain.as_slice()),
    );
    assert_eq!(
        pack.files
            .get("assets/demo/items/tinted.json")
            .map(Vec::as_slice),
        Some(expected_tinted.as_slice()),
    );
    Ok(())
}

#[test]
fn previously_failed_model_lookup_sees_a_later_generated_model() -> io::Result<()> {
    let mut pack = Pack::default();
    let later = "demo:block/generated";
    let later_key = "assets/demo/models/block/generated.json";
    let missing = "demo:block/still_missing";
    let missing_key = "assets/demo/models/block/still_missing.json";
    let source = "demo:block/source";
    let source_key = "assets/demo/models/block/source.json";
    // Invalid synthetic inputs exercise the failed lookup path without
    // consulting a shipped resource or release JAR.
    pack.prefetched.insert(later_key.into(), b"{".to_vec());
    pack.prefetched.insert(missing_key.into(), b"{".to_vec());
    pack.prefetched
        .insert(source_key.into(), br#"{"elements":[]}"#.to_vec());

    let parts = [MergePart::Model(later.into())];
    assert!(pack.merge_model_elements(&parts).is_none());
    assert_eq!(pack.model(missing), PLACEHOLDER);
    assert!(!pack.files.contains_key(later_key));
    assert!(!pack.files.contains_key(missing_key));
    assert!(pack.missing);

    // Follow the existing model_merges publication path: a later merge
    // installs its target and records the visited key.
    let generated = pack
        .merge_model_elements(&[MergePart::Model(source.into())])
        .ok_or_else(|| io::Error::other("expected generated model"))?;
    pack.json(later_key, &generated)?;
    pack.visited.insert(later_key.into());
    assert!(pack.merge_model_elements(&parts).is_some());
    assert_eq!(pack.model(later), later);
    assert_eq!(pack.model(missing), PLACEHOLDER);
    assert!(pack.missing);

    let item_path = "assets/demo/items/generated.json";
    pack.item(item_path, later)?;
    let expected = serde_json::to_vec(&json!({
        "model": {"type": "minecraft:model", "model": later}
    }))?;
    assert_eq!(
        pack.files.get(item_path).map(Vec::as_slice),
        Some(expected.as_slice()),
    );
    Ok(())
}

#[test]
fn tinted_item_keeps_all_layers_at_the_highest_u8_index() -> io::Result<()> {
    let mut pack = Pack::default();
    let tints = BTreeMap::from([(
        u8::MAX,
        ModelTint {
            kind: 0,
            rgb: 0x12_3456,
            item_rgb: 0x12_3456,
            position_noise: None,
        },
    )]);
    let path = "assets/demo/items/highest_tint.json";
    let id = "minecraft:item/stick";
    pack.tinted_item(path, id, &tints)?;

    // The pre-optimization serializer expands every layer, including holes.
    let colors = tint_layers(&tints);
    assert_eq!(colors.len(), 256);
    assert_eq!(
        colors[0],
        json!({"type": "minecraft:constant", "value": 0xFF_FFFF})
    );
    assert_eq!(
        colors[254],
        json!({"type": "minecraft:constant", "value": 0xFF_FFFF})
    );
    assert_eq!(
        colors[255],
        json!({"type": "minecraft:constant", "value": 0x12_3456})
    );
    let expected = serde_json::to_vec(&json!({
        "model": {"type": "minecraft:model", "model": id, "tints": colors}
    }))?;
    assert_eq!(
        pack.files.get(path).map(Vec::as_slice),
        Some(expected.as_slice()),
    );
    Ok(())
}

#[test]
fn prepare_and_hash_streams_zip_reuses_cache_and_builds_catalog() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let make_pack = || -> io::Result<Pack> {
        let mut pack = Pack::default();
        pack.files.insert(
            "pack.mcmeta".into(),
            br#"{"pack":{"pack_format":61}}"#.to_vec(),
        );
        pack.files.insert(
            "assets/demo/models/item/widget.json".into(),
            br#"{"parent":"minecraft:item/generated"}"#.to_vec(),
        );
        pack.files.insert(
            "assets/demo/textures/item/widget.png".into(),
            PLACEHOLDER_PNG.to_vec(),
        );
        Ok(pack)
    };

    let (first, reused_first, hashed_first) =
        archive::Archive::prepare_and_hash(make_pack()?, dir.path())?;
    assert!(!reused_first);
    assert_eq!(hashed_first.len(), 3);

    let catalog = Pack::catalog_from_hashed(&hashed_first, &hex(&first.sha256), dir.path())?
        .ok_or_else(|| io::Error::other("expected catalog"))?;
    let blob_index = BlobIndex::load(&catalog.blob_index_path)?;
    let png_hash = hex(&Sha256::digest(PLACEHOLDER_PNG));
    assert_eq!(
        blob_index.get(&png_hash),
        Some("assets/demo/textures/item/widget.png")
    );

    let mut zip = open_asset_archive(&first.path(dir.path()))?;
    assert_eq!(
        read_zip_asset(&mut zip, "assets/demo/textures/item/widget.png")?.as_ref(),
        PLACEHOLDER_PNG
    );

    // Second run with identical files reuses the persisted archive and still produces hashes.
    let (second, reused_second, hashed_second) =
        archive::Archive::prepare_and_hash(make_pack()?, dir.path())?;
    assert!(reused_second);
    assert_eq!(first.sha1, second.sha1);
    assert_eq!(first.sha256, second.sha256);
    assert_eq!(hashed_second.len(), 3);
    Ok(())
}

fn matching_client_assets(zip: &mut AssetJar) -> bool {
    if zip
        .by_name("assets/minecraft/models/block/template_glass_pane_post.json")
        .is_err()
    {
        return false;
    }
    let Ok(version) = zip.by_name("version.json") else {
        return false;
    };
    let mut bytes = Vec::new();
    if version.take(4097).read_to_end(&mut bytes).is_err() || bytes.len() > 4096 {
        return false;
    }
    serde_json::from_slice::<Value>(&bytes).is_ok_and(|version| {
        version["protocol_version"].as_i64()
            == Some(i64::from(CURRENT_MC_VERSION.protocol_version()))
    })
}

// Solid 16x16 fallback sprites preserve the block atlas's four mip levels.
const TRANSPARENT_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 16, 0, 0, 0, 16, 8, 6,
    0, 0, 0, 31, 243, 255, 97, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 96, 24, 5, 163, 96, 20,
    140, 2, 8, 0, 0, 4, 16, 0, 1, 85, 55, 90, 208, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const PLACEHOLDER_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 16, 0, 0, 0, 16, 8, 2,
    0, 0, 0, 144, 145, 104, 54, 0, 0, 0, 22, 73, 68, 65, 84, 120, 156, 99, 152, 213, 146, 74, 18,
    98, 24, 213, 48, 170, 97, 248, 106, 0, 0, 242, 192, 131, 16, 158, 175, 130, 54, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];
