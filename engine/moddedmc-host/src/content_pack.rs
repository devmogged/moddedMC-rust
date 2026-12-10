use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map::Entry},
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    net::{SocketAddr, TcpListener},
    path::{Path as FilePath, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use axum::{Router, extract::Path, http::StatusCode, routing::get};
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
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::content_walls::{self, WallSelector};
use crate::{content_multipart, content_panes};

mod advancements;
mod archive;
mod download;
mod jukebox;
mod obj_mesh;
mod ponder;
mod snapshot;

const EMPTY_MODEL: &str = "moddedmc:block/empty";
const PLACEHOLDER: &str = "moddedmc:block/placeholder";
const CREATIVE_CATALOG: &str = "assets/moddedmc/moddedmc/creative-v1.bin";
const MAX_CREATIVE_BYTES: usize = 512 * 1024;
const MAX_CREATIVE_ENTRIES: usize = 4096;
const MAX_ASSET: u64 = 8 * 1024 * 1024;
const MAX_ITEM_DEFINITION_BYTES: usize = 16 * 1024;
const MAX_ITEM_DEFINITION_DEPTH: usize = 8;
const MAX_ITEM_DEFINITION_NODES: usize = 80;

pub static CATALOG: OnceLock<Catalog> = OnceLock::new();

/// Loaded mod resources, with shipped `assets/` checked before local jars.
static ASSET_ROOTS: Mutex<AssetRoots> = Mutex::new(AssetRoots {
    all: Vec::new(),
    by_namespace: BTreeMap::new(),
});

#[derive(Default)]
struct AssetRoots {
    all: Vec<PathBuf>,
    /// Each namespace's shipped files (`assets/<namespace>/...`) and the first root holding them.
    by_namespace: BTreeMap<String, HashMap<String, usize>>,
}

impl AssetRoots {
    fn push(&mut self, root: PathBuf) {
        self.all.push(root);
        self.by_namespace.clear();
    }

    #[cfg(test)]
    fn remove(&mut self, root: &FilePath) {
        self.all.retain(|path| path != root);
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

    fn find(&mut self, path: &str) -> Option<PathBuf> {
        let Some((namespace, _)) = path
            .strip_prefix("assets/")
            .and_then(|path| path.split_once('/'))
        else {
            return self
                .all
                .iter()
                .map(|root| root.join(path))
                .find(|file| file.is_file());
        };
        // The pack build looks up about 100k paths, most of them absent. One directory walk per
        // namespace replaces a filesystem probe per lookup.
        let files = self
            .by_namespace
            .entry(namespace.to_owned())
            .or_insert_with(|| {
                let mut files = HashMap::new();
                for (index, root) in self.all.iter().enumerate() {
                    let mut prefix = format!("assets/{namespace}");
                    list_asset_files(&root.join(&prefix), &mut prefix, &mut |file| {
                        files.entry(file.to_owned()).or_insert(index);
                    });
                }
                files
            });
        files.get(path).map(|&root| self.all[root].join(path))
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

#[cfg(test)]
#[test]
fn asset_namespace_index_updates_when_sources_change() -> io::Result<()> {
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let asset = "assets/example/models/block.json";
    let mut roots = AssetRoots::default();
    roots.push(first.path().to_owned());
    assert!(roots.find(asset).is_none());

    for root in [first.path(), second.path()] {
        fs::create_dir_all(root.join("assets/example/models"))?;
        fs::write(root.join(asset), b"{}")?;
    }
    roots.push(second.path().to_owned());
    assert_eq!(roots.find(asset), Some(first.path().join(asset)));
    roots.remove(first.path());
    assert_eq!(roots.find(asset), Some(second.path().join(asset)));
    Ok(())
}

pub fn add_asset_root(root: PathBuf) {
    crate::text_localization::add_languages(&root);
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(root);
}

pub struct Catalog {
    pub manifest: Option<[u8; 32]>,
    pub zip_sha1: [u8; 20],
    pub zip_url: String,
}

type CatalogFiles = (Vec<u8>, HashMap<Box<str>, Box<str>>);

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

#[derive(Debug)]
pub struct BlockAssets {
    pub model_tints: BTreeMap<u8, ModelTint>,
    pub id: String,
    pub item_model: String,
    pub has_item: bool,
    pub states: Vec<StateAssets>,
}

#[derive(Debug)]
pub struct ItemAssets {
    pub id: String,
    pub model: String,
    pub gauge: Option<ItemGauge>,
}

/// A pack declaration, never an authoritative item component.
#[derive(Debug, serde::Serialize)]
pub struct ItemGauge {
    pub data_key: String,
    pub capacity: i32,
    pub bar_color: u32,
    pub text_color: u32,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wear: Option<ItemWear>,
}

#[derive(Debug, serde::Serialize)]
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

#[derive(Debug)]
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[test]
fn blockstate_orientation_preserves_facing() {
    for (x, y, expected) in [
        (0, 0, [0.0, 1.0, 0.0]),
        (180, 0, [0.0, -1.0, 0.0]),
        (90, 0, [0.0, 0.0, -1.0]),
        (90, 90, [1.0, 0.0, 0.0]),
        (90, 180, [0.0, 0.0, 1.0]),
        (90, 270, [-1.0, 0.0, 0.0]),
    ] {
        let [qx, qy, qz, qw] = blockstate_orientation(x, y);
        let actual = [
            2.0 * (qx * qy - qz * qw),
            1.0 - 2.0 * (qx * qx + qz * qz),
            2.0 * (qy * qz + qx * qw),
        ];
        for (a, b) in actual.into_iter().zip(expected) {
            assert!((a - b).abs() < 1e-6);
        }
    }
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

fn mesh_number(value: &Value, limit: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && n.abs() <= limit)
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
                let tints = object.get("tints")?.as_array()?;
                if tints.is_empty() || tints.len() > 16 {
                    return None;
                }
                for tint in tints {
                    let tint = tint.as_object()?;
                    if tint.get("type")?.as_str()? == "minecraft:constant" {
                        if tint.len() != 2
                            || tint
                                .get("value")?
                                .as_i64()
                                .is_none_or(|n| i32::try_from(n).is_err())
                        {
                            return None;
                        }
                        continue;
                    }
                    if tint
                        .get("default")?
                        .as_i64()
                        .is_none_or(|n| i32::try_from(n).is_err())
                    {
                        return None;
                    }
                    match tint.get("type")?.as_str()? {
                        "minecraft:dye" if tint.len() == 2 => {}
                        "minecraft:custom_model_data"
                            if tint.len() == 3 && tint.get("index")?.as_u64()? < 64 => {}
                        _ => return None,
                    }
                }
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
    if object.len() != 5
        || if compass {
            scale != 32.0 || !matches!(object.get("target")?.as_str()?, "spawn" | "lodestone")
        } else {
            !scale.is_sign_positive()
                || !matches!(
                    property,
                    "minecraft:use_duration"
                        | "minecraft:crossbow/pull"
                        | "moddedmc:configured_draw"
                )
        }
    {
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

#[cfg(test)]
mod mesh_tests {
    use super::{Pack, mesh_textures};
    use std::io::{self, Read};
    use zip::ZipArchive;

    #[test]
    fn mesh_texture_paths_are_explicit_and_safe() {
        assert_eq!(
            mesh_textures(
                br#"{"version":1,"layers":[{"texture":"example:textures/block/cage.png"}]}"#
            ),
            Some(vec!["example:textures/block/cage.png".to_owned()])
        );
        assert!(
            mesh_textures(
                br#"{"version":1,"layers":[{"texture":"example:textures/../cage.png"}]}"#
            )
            .is_none()
        );
        assert!(
            mesh_textures(br#"{"version":2,"layers":[{"texture":"example:textures/cage.png"}]}"#)
                .is_none()
        );
    }

    #[test]
    fn mesh_animation_accepts_bounded_local_rates() {
        let valid = br#"{"version":1,"layers":[{"texture":"example:textures/cage.png","rotation":{"axis":"y","pivot":[0.5,0,0.5],"degrees_per_tick":-12},"uv_scroll":[0.125,-0.25]}]}"#;
        assert_eq!(
            mesh_textures(valid),
            Some(vec!["example:textures/cage.png".to_owned()])
        );
        for invalid in [
            r#""rotation":{"axis":"w","pivot":[0,0,0],"degrees_per_tick":1}"#,
            r#""rotation":{"axis":"x","pivot":[0,0],"degrees_per_tick":1}"#,
            r#""rotation":{"axis":"z","pivot":[0,0,0],"degrees_per_tick":361}"#,
            r#""uv_scroll":[2,0]"#,
            r#""uv_scroll":["0.1",0]"#,
            r#""uv_scroll":null"#,
        ] {
            let descriptor = format!(
                r#"{{"version":1,"layers":[{{"texture":"example:textures/cage.png",{invalid}}}]}}"#
            );
            assert!(mesh_textures(descriptor.as_bytes()).is_none(), "{invalid}");
        }
    }

    #[test]
    fn animated_mesh_survives_pack_encoding() -> io::Result<()> {
        let descriptor = "assets/example/moddedmc/meshes/arm.json";
        let bytes = br#"{"version":1,"layers":[{"texture":"minecraft:textures/block/stone.png","rotation":{"axis":"y","pivot":[0.5,0,0.5],"degrees_per_tick":12},"uv_scroll":[0.125,0],"quads":[[[0,0,0,0,0],[1,0,0,1,0],[1,1,0,1,1],[0,1,0,0,1]]]}]}"#;
        let mut pack = Pack::default();
        pack.mesh_bytes(descriptor.to_owned(), bytes.to_vec());
        assert!(!pack.missing);
        let mut archive = ZipArchive::new(pack.write_zip(io::Cursor::new(Vec::new()))?)?;
        let mut encoded = Vec::new();
        archive.by_name(descriptor)?.read_to_end(&mut encoded)?;
        assert_eq!(encoded.as_slice(), bytes);
        Ok(())
    }
}

/// The resource pack outputs `configure` serves, with how long each step took.
struct PackOutput {
    resource: archive::Archive,
    reused: bool,
    display_models: HashMap<u32, OverlayModel>,
    visibility_tags: BTreeSet<String>,
    catalog: Option<CatalogFiles>,
    preparation: Duration,
    build: Duration,
    archive: Duration,
}

pub fn configure(
    address: &SocketAddr,
    config: &mut JavaResourcePackConfig,
    blocks: &[BlockAssets],
    items: &[ItemAssets],
    fluids: &[FluidAssets<'_>],
) -> io::Result<HashMap<u32, OverlayModel>> {
    let started = Instant::now();
    let cache = FilePath::new("cache/moddedmc");
    let snapshot_key = snapshot::key(blocks, items, fluids);
    let restored = snapshot::load(cache, &snapshot_key);
    let snapshot = restored.is_some();
    let output = match restored {
        Some(restored) => restore(restored, started),
        None => match build_and_snapshot(cache, &snapshot_key, blocks, items, fluids, started)? {
            Some(output) => output,
            None => return Ok(HashMap::new()),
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
    let offered_manifest = if let Some((manifest, blob_paths)) = catalog {
        let manifest_hash: [u8; 32] = Sha256::digest(&manifest).into();
        let manifest = Bytes::from(manifest);
        app = app
            .route(
                &format!("/manifest-{}.json", hex(&manifest_hash)),
                get(move || async move { ([("content-type", "application/json")], manifest) }),
            )
            .route("/assets/{hash}", asset_route(&asset_zip, blob_paths)?);
        Some(manifest_hash)
    } else {
        None
    };
    let _ = CATALOG.set(Catalog {
        manifest: offered_manifest,
        zip_sha1,
        zip_url: zip_url.clone(),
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
    Ok(display_models)
}

fn asset_route(
    zip_path: &FilePath,
    blob_paths: HashMap<Box<str>, Box<str>>,
) -> io::Result<axum::routing::MethodRouter> {
    // The generated archive is immutable for the lifetime of the listener.
    // Keep one parsed central directory rather than reopening and parsing it
    // for every blob. Waiting for the reader must not occupy blocking threads.
    let archive = Arc::new(tokio::sync::Mutex::new(open_asset_archive(zip_path)?));
    let blob_paths = Arc::new(blob_paths);
    Ok(get(move |Path(hash): Path<String>| {
        let blob_paths = Arc::clone(&blob_paths);
        let archive = Arc::clone(&archive);
        async move {
            let entry_path = blob_paths
                .get(hash.as_str())
                .cloned()
                .ok_or(StatusCode::NOT_FOUND)?;
            let mut archive = archive.lock_owned().await;
            tokio::task::spawn_blocking(move || read_zip_asset(&mut archive, &entry_path))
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
        catalog: None,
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
        pack.mob_assets();
        pack.namespace_assets(blocks, items)?;
        pack.statistic_translations();
        let roots = ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .all
            .clone();
        pack.jukebox_assets(&roots)?;
        pack.fluid_assets(fluids, blocks)?;
        if blocks.is_empty() && items.is_empty() && pack.files.is_empty() {
            return Ok(None);
        }
        let preparation = started.elapsed();
        let started_build = Instant::now();
        let (pack, display_models, visibility_tags) = build_pack(pack, blocks, items)?;
        io::Result::Ok(Some((
            pack,
            display_models,
            visibility_tags,
            preparation,
            started_build.elapsed(),
        )))
    });
    let Some((pack, display_models, visibility_tags, preparation, build)) = built? else {
        return Ok(None);
    };
    let started_archive = Instant::now();
    fs::create_dir_all(cache)?;
    let (resource, reused) = archive::Archive::prepare(&pack, cache)?;
    let archive = started_archive.elapsed();
    let (catalog, catalog_warnings) =
        snapshot::record_warnings(|| pack.catalog(&hex(&resource.sha256)));
    let catalog = catalog?;
    warnings.extend(catalog_warnings);
    // A pack small enough for the companion catalog rebuilds quickly and needs its files, so
    // only larger packs are snapshotted.
    if catalog.is_none() {
        snapshot::save(
            cache,
            snapshot_key,
            &resource,
            &display_models,
            &visibility_tags,
            &warnings,
        );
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
            "min_format": [97, 1],
            "max_format": [97, 1],
        }}),
    )?;
    pack.fallback_models()?;
    pack.custom_effect_assets();

    let mut carrier_variants = BTreeMap::new();
    let mut variant_keys = HashMap::new();
    let mut display_models = HashMap::new();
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
                pack.tinted_item(&item_path, &block.item_model, &block.model_tints)?;
            }
        }
        if let Some(first) = block.states.first().filter(|assets| assets.multipart) {
            let (id, multipart) =
                pack.multipart_item(namespace, path, &first.model, &block.model_tints)?;
            let position_tint = !block.model_tints.is_empty();
            if position_tint {
                item_tints.insert(id.clone(), &block.model_tints);
            }
            let id = ModelId::from(id);
            for state in registered.states {
                let flags = multipart.as_ref().and_then(|parts| {
                    let entry = pumpkin_data::content::state(state.id.as_u32())?;
                    Some(parts.flags(&entry.properties))
                });
                display_models.insert(
                    state.id.as_u32(),
                    OverlayModel {
                        id: id.clone(),
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        bounded: true,
                        rescaled: false,
                        fixed_context: false,
                        static_display: false,
                        selector: flags.map(OverlaySelector::Multipart),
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
                pack.model(&assets.model)
            };
            let oversized = pack.half_size_models.contains(model);
            let carrier_model = if oversized || gated {
                EMPTY_MODEL
            } else {
                model
            };
            record_carrier_model(
                &mut carrier_variants,
                carrier_block,
                key,
                carrier_model,
                assets,
            );
            let static_display = (oversized || gated) && assets.rotating_model.is_empty();
            let display_model = if static_display {
                model
            } else {
                &assets.rotating_model
            };
            if !display_model.is_empty() {
                if let Some(carrier) = assets.block_display_carrier
                    && let Some(key) = cached_variant(&mut variant_keys, carrier)
                {
                    let carrier_display_model = pack.model(if assets.overflow_body.is_empty() {
                        display_model
                    } else {
                        &assets.overflow_body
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
                        assets,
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
                    &assets.overflow_body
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
    pack.model_scale_prefixes = HashMap::new();
    pack.half_size_models = HashSet::new();
    if pack.missing {
        tracing::warn!("moddedmc: some content pack assets are missing; using a placeholder");
    }
    Ok((
        pack,
        display_models,
        display_visibility_tags.into_values().flatten().collect(),
    ))
}

/// A wire state alone identifies a profile only when every logical state using
/// that reserved carrier agrees. Shared carriers use the exact overlay model.
fn block_sound_profiles(
    blocks: &[BlockAssets],
    overlays: &HashMap<u32, OverlayModel>,
) -> io::Result<Value> {
    let mut groups = BTreeMap::<u16, Vec<_>>::new();
    for block in blocks {
        if let Some(registered) = Block::from_name(&block.id) {
            for state in registered.states {
                let profile = state.custom_sound_profile().map(|sound| {
                    json!({
                        "volume": sound.volume, "pitch": sound.pitch,
                        "break": sound.break_sound.to_name(),
                        "step": sound.step_sound.to_name(),
                        "place": sound.place_sound.to_name(),
                        "hit": sound.hit_sound.to_name(),
                        "fall": sound.fall_sound.to_name(),
                    })
                });
                groups
                    .entry(state.id.vanilla_view().as_u16())
                    .or_default()
                    .push((state.id, profile));
            }
        }
    }
    let mut direct = BTreeMap::new();
    let mut displays = BTreeMap::new();
    for (carrier, group) in groups {
        let Some((id, Some(first))) = group.iter().find(|(_, profile)| profile.is_some()) else {
            continue;
        };
        let wire = id.vanilla_view();
        if wire.vanilla_view() != wire
            && group
                .iter()
                .all(|(_, profile)| profile.as_ref() == Some(first))
        {
            direct.insert(carrier.to_string(), first.clone());
            continue;
        }
        let mut models = BTreeMap::new();
        for (id, profile) in group {
            let Some(profile) = profile else { continue };
            let model = overlays.get(&id.as_u32()).ok_or_else(|| {
                io::Error::other("ambiguous native block sound profile without an overlay")
            })?;
            if let Some(previous) = models.insert(model.id.clone(), profile.clone())
                && previous != profile
            {
                return Err(io::Error::other(
                    "conflicting native block sound profiles for an overlay",
                ));
            }
        }
        displays.insert(carrier.to_string(), models);
    }
    Ok(json!({"states": direct, "displays": displays}))
}

fn has_overlay_descriptors(namespace: &str) -> bool {
    let roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
    ["rigs", "meshes"].iter().any(|kind| {
        let directory = format!("assets/{namespace}/moddedmc/{kind}/moddedmc/display");
        roots.all.iter().any(|root| root.join(&directory).is_dir())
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

fn encode_creative_catalog(items: &[&'static Item]) -> io::Result<Option<Vec<u8>>> {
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
    for item in items {
        let stack = ItemStack::new(1, item);
        entry.clear();
        ItemStackSerializer(Cow::Borrowed(&stack))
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

fn stock_carrier_model(block: &Block, state: pumpkin_data::BlockStateId, variant: &str) -> Value {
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

#[derive(Default)]
struct Pack {
    files: BTreeMap<String, Vec<u8>>,
    jars: HashMap<String, Option<AssetJar>>,
    jar_namespaces: HashMap<PathBuf, HashSet<String>>,
    missing: bool,
    visited: HashSet<String>,
    model_scale_prefixes: HashMap<String, Vec<String>>,
    half_size_models: HashSet<String>,
    /// Shipped files read ahead of the build, taken on their first read.
    prefetched: HashMap<String, Vec<u8>>,
}

type CarrierModels<'a> = BTreeMap<Arc<str>, (&'a str, &'a StateAssets)>;

fn cached_variant(
    keys: &mut HashMap<BlockStateId, Option<Arc<str>>>,
    state: BlockStateId,
) -> Option<Arc<str>> {
    keys.entry(state)
        .or_insert_with(|| block_variant(state.to_block(), state).map(Arc::from))
        .clone()
}

type ShapeBoxes = Vec<[f64; 6]>;
const FULL_CARRIER_BOX: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
const MAX_SHAPE_BOXES: usize = 32;

#[derive(Clone, Default, Eq, Hash, PartialEq)]
struct ShapeKey {
    outline: Vec<[u64; 6]>,
    collision: Vec<[u64; 6]>,
}

impl ShapeKey {
    fn read(&mut self, state: &BlockState) -> bool {
        let bits = |b: pumpkin_util::math::boundingbox::BoundingBox| {
            [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
        };
        self.outline.clear();
        self.collision.clear();
        self.outline.extend(
            state
                .get_block_selection_shapes()
                .take(MAX_SHAPE_BOXES + 1)
                .map(bits),
        );
        self.collision.extend(
            state
                .get_block_collision_shapes()
                .take(MAX_SHAPE_BOXES + 1)
                .map(bits),
        );
        self.outline.len() <= MAX_SHAPE_BOXES && self.collision.len() <= MAX_SHAPE_BOXES
    }

    fn is_full_cube(&self) -> bool {
        let full = FULL_CARRIER_BOX.map(f64::to_bits);
        self.outline.as_slice() == [full] && self.collision.as_slice() == [full]
    }

    fn catalog_entry(&self) -> Option<Value> {
        let boxes = |bits: &[[u64; 6]]| {
            bits.iter()
                .map(|b| b.map(f64::from_bits))
                .collect::<ShapeBoxes>()
        };
        let outline = boxes(&self.outline);
        let collision = boxes(&self.collision);
        outline
            .iter()
            .chain(&collision)
            .all(|b| {
                b.iter().all(|c| c.is_finite() && (-1.0..=2.0).contains(c))
                    && (0..3).all(|i| b[i] < b[i + 3])
            })
            .then(|| json!({ "outline": outline, "collision": collision }))
    }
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
    fn record_full_cube(&mut self, entry: &pumpkin_data::content::StateEntry) {
        let boxes = |shape: &[pumpkin_util::math::boundingbox::BoundingBox]| {
            shape
                .iter()
                .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z])
                .collect::<ShapeBoxes>()
        };
        let collision = boxes(&entry.shape);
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
        let corner = |key| serde_json::from_value::<[f64; 3]>(element.get(key)?.clone()).ok();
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
    assets: &'a StateAssets,
) {
    variants
        .entry(block.name)
        .or_default()
        .insert(key, (model, assets));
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
            let Ok(mut coords) = serde_json::from_value::<[f64; 4]>(uv.clone()) else {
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
    let Some(bounds) = elements
        .iter()
        .flat_map(|element| [&element["from"], &element["to"]])
        .map(|position| serde_json::from_value::<[f64; 3]>(position.clone()).ok())
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let mut coordinates = bounds.into_iter().flatten();
    if !coordinates.clone().any(|v| !(-16.0..=32.0).contains(&v))
        || !coordinates.all(|v| (-40.0..=56.0).contains(&v))
    {
        return false;
    }

    // Scale about the item's center. Fixed item displays apply the inverse
    // scale after baking, so the original outline and explicit UVs stay intact.
    let shrink = |position: &mut Value| {
        if let Ok(coords) = serde_json::from_value::<[f64; 3]>(position.clone()) {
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

#[test]
fn oversized_cuboid_retains_its_geometry_under_the_fixed_transform() {
    let mut model = json!({"elements": [{
        "from": [-21.95, 0, 0], "to": [37.95, 4, 16],
        "rotation": {"axis": "y", "angle": 45, "origin": [6, 4, 8]},
        "faces": {"up": {"uv": [0, 0, 16, 8], "texture": "#1"}}
    }]});
    assert!(fit_oversized_model(&mut model));
    let element = &model["elements"][0];
    assert_eq!(element["rotation"]["origin"], json!([7.0, 6.0, 8.0]));
    assert_eq!(element["faces"]["up"]["uv"], json!([0, 0, 16, 8]));
    assert_eq!(model["display"]["fixed"]["scale"], json!([2, 2, 2]));
    let restored = |v: &Value| v.as_f64().map(|v| (v - 8.0) * 2.0 + 8.0);
    assert!(restored(&element["from"][0]).is_some_and(|v| (v + 21.95).abs() < 1e-9));
    assert!(restored(&element["to"][0]).is_some_and(|v| (v - 37.95).abs() < 1e-9));
}

impl Pack {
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

    fn multipart_item(
        &mut self,
        namespace: &str,
        path: &str,
        fallback: &str,
        tints: &BTreeMap<u8, ModelTint>,
    ) -> io::Result<(String, Option<content_multipart::Multipart>)> {
        let key = format!("assets/{namespace}/blockstates/{path}.json");
        let model_path = format!("moddedmc/multipart/{path}");
        let item_path = format!("assets/{namespace}/items/{model_path}.json");
        let id = format!("{namespace}:{model_path}");
        let Some(multipart) = self
            .asset(namespace, &key)
            .and_then(|bytes| content_multipart::Multipart::read(&bytes))
        else {
            self.missing = true;
            self.tinted_item(&item_path, fallback, tints)?;
            return Ok((id, None));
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
        Ok((id, Some(multipart)))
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
            .map(|(key, (model, assets))| {
                (
                    key.to_string(),
                    json!({
                        "model": model,
                        "x": assets.x.rem_euclid(360),
                        "y": assets.y.rem_euclid(360),
                        "uvlock": assets.uvlock,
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
        let namespaces: BTreeSet<_> = registered
            .iter()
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
            self.local_client_assets(namespace);
            let path = format!("assets/{namespace}/moddedmc/creative.json");
            let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file))
            else {
                continue;
            };
            let Ok(paths) = serde_json::from_slice::<Vec<String>>(&bytes) else {
                tracing::warn!("moddedmc: invalid creative catalog {path}");
                continue;
            };
            for path in paths {
                let id = format!("{namespace}:{path}");
                if registered.contains(id.as_str())
                    && seen.insert(id.clone())
                    && let Some(item) = Item::from_registry_key(&id)
                {
                    entries.push(item);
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
        for namespace in namespaces {
            self.local_sound_assets(namespace)?;
        }
        Ok(())
    }

    /// Deliver only models for registered mobs, with their complete texture sets.
    fn mob_assets(&mut self) {
        let kinds = crate::mobs::registered_kinds();
        let namespaces: BTreeSet<_> = kinds
            .iter()
            .filter_map(|id| id.split_once(':').map(|(namespace, _)| namespace))
            .collect();
        for namespace in namespaces {
            self.sounds(namespace);
        }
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
                let Some(data) = self.read_asset(source, &key) else {
                    tracing::warn!("moddedmc: missing mob texture {key}");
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
                        tracing::warn!("moddedmc: missing armor asset {key}");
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
            if let Some(texture) = layout.get("texture").and_then(Value::as_str) {
                textures.push(texture);
            } else if !layout.get("plot").is_some_and(Value::is_object) {
                return false;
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
                    tracing::warn!("moddedmc: missing screen texture {key}");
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
            tracing::warn!("moddedmc: missing gliding indicator texture {key}");
            return;
        };
        self.files.insert(key, texture);
        self.files.insert(path, bytes);
    }

    /// Include textures and translations referenced by a native mod's client renderers.
    fn local_client_assets(&mut self, namespace: &str) {
        #[derive(serde::Deserialize)]
        struct LocalAssets {
            #[serde(default)]
            textures: BTreeSet<String>,
            #[serde(default)]
            texture_aliases: BTreeMap<String, String>,
            #[serde(default)]
            atlas_sprites: BTreeMap<String, BTreeSet<String>>,
            #[serde(default)]
            translations: BTreeSet<String>,
            #[serde(default)]
            equipment_overlays: bool,
        }

        let path = format!("assets/{namespace}/moddedmc/local_client_assets.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(LocalAssets {
            textures,
            texture_aliases,
            atlas_sprites,
            translations,
            equipment_overlays,
        }) = serde_json::from_slice(&bytes)
        else {
            tracing::warn!("moddedmc: invalid local client assets {path}");
            return;
        };
        let valid_texture = |texture: &str| {
            texture.starts_with("textures/")
                && std::path::Path::new(texture)
                    .extension()
                    .is_some_and(|ext| ext == "png")
                && valid_model(&format!("{namespace}:{texture}"))
        };
        if textures.len() > 2048
            || texture_aliases.len() > 256
            || translations.len() > 256
            || textures.iter().any(|texture| !valid_texture(texture))
            || texture_aliases
                .iter()
                .any(|(target, source)| !valid_texture(target) || !valid_texture(source))
            || atlas_sprites.iter().any(|(atlas, sprites)| {
                !matches!(
                    atlas.as_str(),
                    "blocks" | "chests" | "shulker_boxes" | "decorated_pot" | "gui"
                ) || sprites.len() > 256
                    || sprites.iter().any(|sprite| {
                        !valid_model(&format!("{namespace}:{sprite}"))
                            || !textures.contains(&format!("textures/{sprite}.png"))
                    })
            })
            || translations.iter().any(|key| {
                key.len() > 128
                    || (key.split('.').nth(1) != Some(namespace)
                        && key.split('.').next() != Some(namespace))
            })
        {
            tracing::warn!("moddedmc: invalid local client assets {path}");
            return;
        }
        for texture in textures {
            let key = format!("assets/{namespace}/{texture}");
            if let Some(bytes) = self.read_asset(namespace, &key) {
                self.files.insert(key, bytes);
            }
        }
        for (target, source) in texture_aliases {
            let key = format!("assets/{namespace}/{source}");
            if let Some(bytes) = self.read_asset(namespace, &key) {
                self.files
                    .insert(format!("assets/{namespace}/{target}"), bytes);
            }
        }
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
                    tracing::warn!("moddedmc: invalid or missing display OBJ {obj}");
                    self.missing = true;
                }
                self.item(&item_path, EMPTY_MODEL)?;
            } else if part.get("model").is_some_and(Value::is_object) {
                // A tinted model descriptor references the same shipped model graph
                // as a simple string entry; collect it before emitting the item.
                if let Some(model) = part["model"].get_mut("model")
                    && let Some(id) = model.as_str()
                {
                    *model = Value::String(self.model(id).to_owned());
                }
                self.json(&item_path, &part)?;
            }
            self.mesh(namespace, &format!("moddedmc/parts/{name}"));
        }
        Ok(())
    }

    fn standalone_items(&mut self, items: &[ItemAssets]) -> io::Result<()> {
        let mut gauges = BTreeMap::new();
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
            }
        }
        if !gauges.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/item_gauges.json",
                &serde_json::to_value(gauges)?,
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
        let Some(definition) = fs::metadata(&file)
            .ok()
            .filter(|meta| meta.len() <= MAX_ITEM_DEFINITION_BYTES as u64)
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
                tracing::warn!("moddedmc: missing item definition model {model} in {descriptor}");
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
        if tool.version != 1
            || !(1..=128).contains(&tool.max_distance)
            || !valid_model(&tool.anchor_key)
            || !valid_model(&tool.model_prefix)
            || !tool.anchor_key.starts_with(&format!("{namespace}:"))
            || !tool.model_prefix.starts_with(&format!("{namespace}:"))
        {
            tracing::warn!("moddedmc: invalid measurement tool {descriptor}");
            return Ok(());
        }
        for distance in 0..=tool.max_distance {
            let model = format!("{}{distance}", tool.model_prefix);
            let path =
                format!("assets/{namespace}/items/moddedmc/measurement/{item}/{distance}.json");
            if self.model(&model) != model {
                tracing::warn!("moddedmc: missing measurement tool model {model}");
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
        let colors = tint_layers(tints);
        let model = self.model(id);
        self.json(
            path,
            &json!({"model": {"type": "minecraft:model", "model": model, "tints": colors}}),
        )
    }

    fn item(&mut self, path: &str, id: &str) -> io::Result<()> {
        if id == "minecraft:item/compass" {
            return self.json(path, &compass_item_definition());
        }
        let model = self.model(id);
        self.json(
            path,
            &json!({"model": {"type": "minecraft:model", "model": model}}),
        )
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
        let Ok(definition) = serde_json::from_slice::<Value>(&bytes) else {
            self.missing = true;
            return;
        };
        let mut assets = Vec::new();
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
        if let Some(textures) = definition.get("textures") {
            let Some(textures) = textures.as_object() else {
                self.missing = true;
                return;
            };
            resources.extend(textures.values().map(|texture| (Some(texture), "", "")));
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
            if !self.files.contains_key(&key) {
                let Some(data) = self.asset(namespace, &key) else {
                    return;
                };
                assets.push((key, data));
            }
        }
        self.files.extend(assets);
        self.files.insert(descriptor, bytes);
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

    fn fit_model_geometry(&mut self, namespace: &str, path: &str, model: &mut Value) -> bool {
        fit_face_uvs(model);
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

    fn model<'a>(&mut self, id: &'a str) -> &'a str {
        if id.is_empty() || !valid_model(id) {
            return PLACEHOLDER;
        }
        let Some((namespace, path)) = id.split_once(':') else {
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
        let Some(bytes) = self.asset(namespace, &key) else {
            return PLACEHOLDER;
        };
        let Ok(mut model) = serde_json::from_slice::<Value>(&bytes) else {
            self.missing = true;
            return PLACEHOLDER;
        };
        if !self.normalize_legacy_model(namespace, path, id, &mut model) {
            return PLACEHOLDER;
        }
        let half_size = self.fit_model_geometry(namespace, path, &mut model);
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
            self.files.insert(key, bytes);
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
        let mut inherited = BTreeMap::new();
        let mut current = model.clone();
        let mut seen = HashSet::new();
        loop {
            if let Some(textures) = current.get("textures").and_then(Value::as_object) {
                for (name, value) in textures {
                    inherited
                        .entry(name.clone())
                        .or_insert_with(|| value.clone());
                }
            }
            let Some(parent) = current.get("parent").and_then(Value::as_str) else {
                break;
            };
            if matches!(parent, "block/block" | "minecraft:block/block") {
                break;
            }
            let Some((namespace, path)) = parent.split_once(':') else {
                return; // Other vanilla templates supply their own particle slot.
            };
            if !seen.insert(parent.to_owned()) {
                return;
            }
            let key = format!("assets/{namespace}/models/{path}.json");
            let Some(next) = self
                .files
                .get(&key)
                .and_then(|bytes| serde_json::from_slice(bytes).ok())
            else {
                return;
            };
            current = next;
        }
        if inherited.contains_key("particle") {
            return;
        }
        let particle = if let Some((name, _)) = inherited.iter().find(|(_, value)| {
            value.as_str().is_some_and(|id| {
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

    /// Export logical shapes for carriers whose stock geometry can differ from native geometry.
    /// Full-cube carrier fallbacks also suppress incorrect render occlusion.
    fn carrier_shapes(&mut self, blocks: &[BlockAssets]) -> io::Result<()> {
        let pool: HashSet<_> = crate::content::full_cube_carriers()
            .map(|(carrier, _)| carrier)
            .collect();
        let mut shapes = CarrierShapeCatalog::default();
        let mut logical_states = BTreeMap::new();
        let mut hidden_carriers = BTreeMap::new();
        let mut logical_shapes = Vec::new();
        let mut logical_shape_indices = HashMap::new();
        let mut shape_key = ShapeKey::default();
        let mut liquids = Vec::new();
        for (block, assets) in blocks
            .iter()
            .filter_map(|assets| Some((Block::from_name(&assets.id)?, assets)))
        {
            for (state, assets) in block.states.iter().zip(&assets.states) {
                let Some(entry) = pumpkin_data::content::state(state.id.as_u32()) else {
                    continue;
                };
                if assets.wall.is_some() {
                    hidden_carriers.insert(state.id.as_u32(), entry.carrier.as_u16());
                }
                let full_cube = pool.contains(&entry.carrier);
                let door = crate::content_doors::CARRIERS
                    .iter()
                    .any(|(door, _)| *door == entry.carrier.to_block());
                // Comparator output uses daylight detectors as wire carriers. Their stock
                // six-sixteenths height is not the native block's selection or collision shape.
                let comparator_carrier = entry.carrier.to_block() == &Block::DAYLIGHT_DETECTOR;
                if !full_cube && !door && !assets.multipart && !comparator_carrier {
                    continue;
                }
                if !assets.multipart && pumpkin_data::content::fluid_at_state(state.id).is_some() {
                    liquids.push(entry.carrier.as_u16());
                    continue;
                }
                if full_cube {
                    shapes.record_full_cube(entry);
                }
                if !shape_key.read(state) || (!comparator_carrier && shape_key.is_full_cube()) {
                    continue;
                }
                let index = if let Some(&index) = logical_shape_indices.get(&shape_key) {
                    index
                } else {
                    let index = shape_key.catalog_entry().map(|shape| {
                        let index = logical_shapes.len();
                        logical_shapes.push(shape);
                        index
                    });
                    logical_shape_indices.insert(shape_key.clone(), index);
                    index
                };
                if let Some(index) = index {
                    logical_states.insert(
                        state.id.as_u32(),
                        [usize::from(entry.carrier.as_u16()), index],
                    );
                }
            }
        }
        let explicit: BTreeMap<_, _> = std::mem::take(&mut shapes.explicit)
            .into_iter()
            .filter_map(|(id, shape)| shape.map(|shape| (id, shape)))
            .collect();
        let shapes = shapes.finish();
        if !logical_states.is_empty() || !hidden_carriers.is_empty() {
            self.json(
                "assets/moddedmc/moddedmc/logical_block_shapes.json",
                &serde_json::json!({
                    "shapes": logical_shapes,
                    "states": logical_states,
                    "hidden_carriers": hidden_carriers,
                }),
            )?;
        }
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
        if !liquids.is_empty() {
            liquids.sort_unstable();
            self.json(
                "assets/moddedmc/moddedmc/liquid_carriers.json",
                &serde_json::to_value(liquids)?,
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
        if let Some(file) = shipped_asset(path) {
            return read_shipped_asset(&file);
        }
        self.read_jar_asset(namespace, path)
    }

    /// Reads every shipped model the content refers to on several threads. Opening tens of
    /// thousands of small files one by one dominated the pack build.
    fn prefetch_models(&mut self, blocks: &[BlockAssets], items: &[ItemAssets]) {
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
        let mut keys = HashSet::new();
        for id in ids {
            if let Some((namespace, path)) = id.split_once(':')
                && namespace != "minecraft"
                && namespace != "moddedmc"
                && valid_model(id)
            {
                keys.insert(format!("assets/{namespace}/models/{path}.json"));
            }
        }
        let mut files = Vec::new();
        let mut unshipped = BTreeMap::<String, Vec<String>>::new();
        {
            let mut roots = ASSET_ROOTS.lock().unwrap_or_else(PoisonError::into_inner);
            for key in keys {
                if let Some(file) = roots.find(&key) {
                    files.push((file, key));
                } else if let Some((namespace, _)) = key
                    .strip_prefix("assets/")
                    .and_then(|path| path.split_once('/'))
                {
                    unshipped.entry(namespace.to_owned()).or_default().push(key);
                }
            }
        }
        self.prefetched = files
            .into_par_iter()
            .filter_map(|(file, key)| Some((key, read_shipped_asset(&file)?)))
            .collect();
        for (namespace, keys) in unshipped {
            let Some(jar) = self.jar(&namespace) else {
                continue;
            };
            let jar = &*jar;
            let read: Vec<_> = keys
                .into_par_iter()
                .map_init(
                    || jar.clone(),
                    |jar, key| Some((read_jar_entry(jar, &key)?, key)),
                )
                .flatten()
                .collect();
            self.prefetched
                .extend(read.into_iter().map(|(bytes, key)| (key, bytes)));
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

    fn write_zip<W: Write + Seek>(&self, writer: W) -> io::Result<W> {
        // Deflating ~100k entries is CPU bound. Contiguous slices are compressed into separate
        // archives in parallel, then merged in order without recompressing.
        let files: Vec<_> = self.files.iter().collect();
        let chunk = files.len().div_ceil(rayon::current_num_threads()).max(1);
        let parts = files
            .par_chunks(chunk)
            .map(|files| -> io::Result<Vec<u8>> {
                let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
                let options = SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                for (name, bytes) in files {
                    let options = if std::path::Path::new(name).extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("ogg") || ext.eq_ignore_ascii_case("png")
                    }) {
                        options.compression_method(zip::CompressionMethod::Stored)
                    } else {
                        options
                    };
                    zip.start_file(*name, options)?;
                    zip.write_all(bytes)?;
                }
                Ok(zip.finish()?.into_inner())
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut zip = ZipWriter::new(writer);
        for part in parts {
            zip.merge_archive(ZipArchive::new(io::Cursor::new(part))?)?;
        }
        Ok(zip.finish()?)
    }

    fn catalog(self, version: &str) -> io::Result<Option<CatalogFiles>> {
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

        if self.files.len() > 10_000
            || self
                .files
                .values()
                .any(|bytes| bytes.len() as u64 > MAX_ASSET)
            || self.files.values().map(Vec::len).sum::<usize>() > 256 * 1024 * 1024
        {
            tracing::warn!("moddedmc: asset catalog exceeds companion limits");
            return Ok(None);
        }
        let mut entries = Vec::with_capacity(self.files.len());
        let mut blob_paths: HashMap<Box<str>, Box<str>> = HashMap::with_capacity(self.files.len());
        for (path, bytes) in self.files {
            let sha256 = hex(&Sha256::digest(&bytes));
            let size = bytes.len();
            blob_paths
                .entry(sha256.clone().into_boxed_str())
                .or_insert_with(|| path.clone().into_boxed_str());
            entries.push((path, sha256, size));
        }
        blob_paths.shrink_to_fit();
        let assets: Vec<AssetEntry<'_>> = entries
            .iter()
            .map(|(path, sha256, size)| AssetEntry {
                path,
                sha256,
                size: *size,
            })
            .collect();
        let manifest = serde_json::to_vec(&Manifest {
            pack_version: version,
            assets,
        })?;
        if manifest.len() > 2 * 1024 * 1024 {
            tracing::warn!("moddedmc: asset catalog exceeds companion limits");
            return Ok(None);
        }
        Ok(Some((manifest, blob_paths)))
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

#[cfg(test)]
#[test]
fn compass_carrier_uses_spawn_when_a_tracker_is_absent() {
    let definition = compass_item_definition();
    let model = &definition["model"];
    assert_eq!(model["type"], "minecraft:condition");
    assert_eq!(model["property"], "minecraft:has_component");
    assert_eq!(model["component"], "minecraft:lodestone_tracker");
    assert_eq!(model["on_false"]["target"], "spawn");
    assert_eq!(model["on_true"]["target"], "lodestone");
    assert_eq!(model["on_false"]["entries"], model["on_true"]["entries"]);
    assert_eq!(
        item_definition_models(&definition, "minecraft")
            .as_ref()
            .map(Vec::len),
        Some(66)
    );
    let mut invalid = definition.clone();
    invalid["model"]["on_true"]["target"] = json!("unsupported");
    assert!(item_definition_models(&invalid, "minecraft").is_none());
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
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .all
        .iter()
        .flat_map(|root| fs::read_dir(root.join("assets")).into_iter().flatten())
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("moddedmc/display_parts.json").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|namespace| valid_model(&format!("{namespace}:display")))
        .collect()
}

fn shipped_asset(path: &str) -> Option<PathBuf> {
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
    ASSET_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .all
        .iter()
        .flat_map(|root| fs::read_dir(root.join(directory)).into_iter().flatten())
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            language_path(directory, &name)
        })
        .collect()
}

fn language_path(directory: &str, name: &str) -> Option<String> {
    let locale = name.strip_suffix(".json")?;
    (!locale.is_empty()
        && locale
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'))
    .then(|| format!("{directory}/{name}"))
}

pub fn read_shipped_asset(file: &std::path::Path) -> Option<Vec<u8>> {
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

fn open_jar(
    namespace: &str,
    namespaces: &mut HashMap<PathBuf, HashSet<String>>,
) -> Option<AssetJar> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("MODDEDMC_ASSET_JARS")
        .into_iter()
        .flat_map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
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
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        [namespace, hyphenated.as_str()].into_iter().any(|prefix| {
                            name.starts_with(prefix)
                                && name.as_bytes().get(prefix.len()) == Some(&b'-')
                        }) && path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
                    })
            })
            .collect();
        jars.sort();
        candidates.extend(jars.into_iter().rev());
    }
    select_jar(namespace, candidates, namespaces)
}

fn select_jar(
    namespace: &str,
    candidates: Vec<PathBuf>,
    namespaces: &mut HashMap<PathBuf, HashSet<String>>,
) -> Option<AssetJar> {
    for path in candidates {
        if namespaces
            .get(&path)
            .is_some_and(|known| !known.contains(namespace))
        {
            continue;
        }
        let Some(mut zip) = open_asset_jar(&path) else {
            continue;
        };
        let known = namespaces.entry(path.clone()).or_insert_with(|| {
            let mut known = HashSet::new();
            for name in zip.file_names().flatten() {
                if let Some((ns, _)) = name.strip_prefix("assets/").and_then(|p| p.split_once('/'))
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

#[test]
fn jar_namespace_index_keeps_search_order_and_client_version_check() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let first = temp.path().join("first.jar");
    let second = temp.path().join("second.jar");
    for path in [&first, &second] {
        let mut pack = Pack::default();
        pack.files
            .insert("assets/shared/example".into(), Vec::new());
        pack.files
            .insert("assets/minecraft/example".into(), Vec::new());
        if path == &first {
            pack.files.insert("first".into(), Vec::new());
        } else {
            pack.files
                .insert("assets/second/example".into(), Vec::new());
            pack.files.insert(
                "assets/minecraft/models/block/template_glass_pane_post.json".into(),
                Vec::new(),
            );
            pack.json(
                "version.json",
                &json!({"protocol_version": CURRENT_MC_VERSION.protocol_version()}),
            )?;
        }
        pack.write_zip(File::create(path)?)?;
    }
    let mut namespaces = HashMap::new();
    let mut find = |name| select_jar(name, vec![first.clone(), second.clone()], &mut namespaces);
    assert!(find("missing").is_none());
    assert!(find("shared").is_some_and(|mut jar| jar.by_name("first").is_ok()));
    assert!(find("second").is_some());
    assert!(find("minecraft").is_some_and(|mut jar| jar.by_name("version.json").is_ok()));
    Ok(())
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

#[cfg(test)]
mod item_definition_tests {
    use super::{
        ASSET_ROOTS, ItemAssets, Pack, PoisonError, Value, add_asset_root, fs,
        item_definition_models, json,
    };

    fn leaf(model: &str) -> Value {
        json!({"type":"minecraft:model","model":model})
    }

    fn select(when: &Value, model: &Value, fallback: &Value) -> Value {
        json!({"type":"minecraft:select","property":"minecraft:display_context",
            "cases":[{"when":when,"model":model}],"fallback":fallback})
    }

    #[test]
    fn validates_bounded_context_tree_before_loading_assets() {
        let head = leaf("fixture:block/head");
        let gui = leaf("fixture:item/icon");
        let node = select(&json!("head"), &head, &gui);
        assert_eq!(
            item_definition_models(&json!({"model":node}), "fixture"),
            Some(vec!["fixture:block/head", "fixture:item/icon"])
        );
        assert!(
            item_definition_models(
                &json!({"model":select(&json!(["head","fixed"]),&head,&gui)}),
                "fixture"
            )
            .is_some()
        );
        for when in [
            json!("unknown"),
            json!(["head", "head"]),
            json!([]),
            json!(3),
        ] {
            assert!(
                item_definition_models(&json!({"model":select(&when,&head,&gui)}), "fixture")
                    .is_none()
            );
        }
        let mut invalid = node.clone();
        invalid["property"] = json!("minecraft:custom_model_data");
        assert!(item_definition_models(&json!({"model":invalid}), "fixture").is_none());
        assert!(
            item_definition_models(&json!({"model":leaf("fixture:../escape")}), "fixture")
                .is_none()
        );
        let mut deep = gui.clone();
        for _ in 0..9 {
            deep = select(&json!("head"), &head, &deep);
        }
        assert!(item_definition_models(&json!({"model":deep}), "fixture").is_none());
        let mut wide = gui;
        for _ in 0..6 {
            wide = select(&json!("head"), &wide, &wide);
        }
        assert!(item_definition_models(&json!({"model":wide}), "fixture").is_none());
        assert!(item_definition_models(&json!({"model":node,"extra":true}), "fixture").is_none());
    }

    #[test]
    fn own_namespace_boolean_condition_resolves_both_models() {
        let mut definition = json!({"model": {
            "type": "minecraft:condition", "property": "fixture:loaded",
            "on_true": leaf("fixture:item/loaded"), "on_false": leaf("fixture:item/empty")
        }});
        assert_eq!(
            item_definition_models(&definition, "fixture"),
            Some(vec!["fixture:item/loaded", "fixture:item/empty"])
        );
        assert!(item_definition_models(&definition, "other").is_none());
        definition["model"]["index"] = json!(0);
        assert!(item_definition_models(&definition, "fixture").is_none());
    }

    #[test]
    fn constant_item_tints_use_fixed_signed_rgb_values() {
        let mut definition = json!({"model": {
            "type": "minecraft:model", "model": "fixture:item/egg",
            "tints": [{"type":"minecraft:constant", "value":2500397}, {"type":"minecraft:constant", "value":5461356}]
        }});
        assert_eq!(
            item_definition_models(&definition, "fixture"),
            Some(vec!["fixture:item/egg"])
        );
        definition["model"]["tints"][0]["value"] = json!(i64::from(i32::MAX) + 1);
        assert!(item_definition_models(&definition, "fixture").is_none());
    }

    #[test]
    fn unresolved_legacy_special_models_use_a_valid_placeholder() {
        let mut pack = Pack::default();
        let mut model = json!({"parent":"builtin/entity"});
        assert!(!pack.normalize_legacy_model(
            "fixture",
            "item/nonexistent",
            "fixture:item/nonexistent",
            &mut model
        ));
        assert!(pack.missing);
        let mut modern = json!({"parent":"minecraft:item/generated"});
        assert!(pack.normalize_legacy_model(
            "fixture",
            "item/nonexistent",
            "fixture:item/nonexistent",
            &mut modern
        ));
        assert_eq!(modern["parent"], "minecraft:item/generated");
    }

    #[test]
    fn legacy_missing_face_is_explicit_without_replacing_defined_materials() {
        let mut pack = Pack::default();
        let mut model = json!({"parent":"block/block", "textures":{"particle":"minecraft:block/stone"},
            "elements":[{"faces":{"north":{"texture":"#missing"},"south":{"texture":"#particle"}}}]});
        pack.resolve_explicit_missing_texture("fixture:block/quarry", &mut model);
        assert_eq!(model["textures"]["missing"], super::PLACEHOLDER);
        assert_eq!(model["textures"]["particle"], "minecraft:block/stone");
        assert_eq!(
            model["elements"][0]["faces"]["south"]["texture"],
            "#particle"
        );
        assert!(pack.missing);
        model["textures"]["missing"] = json!("minecraft:block/iron_block");
        pack.resolve_explicit_missing_texture("fixture:block/quarry", &mut model);
        assert_eq!(model["textures"]["missing"], "minecraft:block/iron_block");
    }

    #[test]
    fn layered_shield_only_resolves_its_registered_base_model() {
        let definition = json!({"model": {
            "type": "minecraft:special",
            "base": "example:item/shield_blocking",
            "model": {"type": "moddedmc:layered_shield", "definition": {}}
        }});
        assert_eq!(
            super::item_definition_models(&definition, "example"),
            Some(vec!["example:item/shield_blocking"])
        );
        let mut invalid = definition;
        invalid["model"]["model"]["type"] = json!("example:external_renderer");
        assert!(super::item_definition_models(&invalid, "example").is_none());
    }

    #[test]
    fn registered_definition_resolves_all_branches_and_keeps_fallbacks() -> std::io::Result<()> {
        let namespace = format!("context_item_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let head = format!("{namespace}:block/head");
        let gui = format!("{namespace}:item/icon");
        let parent = format!("{namespace}:block/parent");
        let texture = format!("{namespace}:block/head");
        let definition = json!({"model":select(&json!("head"),&leaf(&head),&json!({
            "type": "minecraft:condition", "property": format!("{namespace}:loaded"),
            "on_true": leaf(&gui), "on_false": leaf("minecraft:item/paper")
        }))});
        let descriptors = format!("{prefix}/moddedmc/item_definitions");
        for (path, bytes) in [
            (format!("{descriptors}/hat.json"), serde_json::to_vec(&definition)?),
            (format!("{descriptors}/bad.json"), br#"{"model":{"type":"unsupported"}}"#.to_vec()),
            (format!("{descriptors}/large.json"), vec![b' '; super::MAX_ITEM_DEFINITION_BYTES + 1]),
            (format!("{descriptors}/missing.json"), serde_json::to_vec(&json!({"model":leaf(&format!("{namespace}:item/missing"))}))?),
            (format!("{prefix}/models/block/head.json"), serde_json::to_vec(&json!({"parent":parent}))?),
            (format!("{prefix}/models/block/parent.json"), serde_json::to_vec(&json!({"parent":"minecraft:block/cube_all","textures":{"all":texture}}))?),
            (format!("{prefix}/models/item/icon.json"), br#"{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/emerald"}}"#.to_vec()),
            (format!("{prefix}/textures/block/head.png"), super::PLACEHOLDER_PNG.to_vec()),
        ] {
            let file = root.join(path);
            fs::create_dir_all(file.parent().ok_or_else(|| std::io::Error::other("missing parent"))?)?;
            fs::write(file, bytes)?;
        }
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let items: Vec<_> = ["hat", "ordinary", "bad", "large", "missing"]
            .into_iter()
            .map(|path| ItemAssets {
                id: format!("{namespace}:{path}"),
                model: "minecraft:item/paper".into(),
                gauge: None,
            })
            .collect();
        let result = pack.standalone_items(&items);
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(root)?;
        result?;
        assert_eq!(
            serde_json::from_slice::<Value>(&pack.files[&format!("{prefix}/items/hat.json")])?,
            definition
        );
        for path in ["ordinary", "bad", "large", "missing"] {
            assert_eq!(
                serde_json::from_slice::<Value>(
                    &pack.files[&format!("{prefix}/items/{path}.json")]
                )?,
                json!({"model":leaf("minecraft:item/paper")})
            );
        }
        for path in [
            "models/block/head.json",
            "models/block/parent.json",
            "models/item/icon.json",
            "textures/block/head.png",
        ] {
            assert!(
                pack.files.contains_key(&format!("{prefix}/{path}")),
                "missing {path}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod item_gauge_tests {
    use super::{ItemAssets, ItemGauge, Pack, json};

    #[test]
    fn generated_gauge_catalog_preserves_configured_capacity_and_opt_in() -> std::io::Result<()> {
        let mut gauge = ItemGauge {
            data_key: "energy".into(),
            capacity: 1800,
            bar_color: 0x00bfff,
            text_color: 0x55ffff,
            unit: "âš¡".into(),
            wear: None,
        };
        assert!(gauge.valid());
        gauge.capacity = 0;
        assert!(!gauge.valid());
        gauge.capacity = 1800;
        let mut pack = Pack::default();
        pack.standalone_items(&[
            ItemAssets {
                id: "fixture:charge".into(),
                model: "minecraft:item/paper".into(),
                gauge: Some(gauge),
            },
            ItemAssets {
                id: "fixture:ordinary".into(),
                model: "minecraft:item/paper".into(),
                gauge: None,
            },
        ])?;
        let value: serde_json::Value =
            serde_json::from_slice(&pack.files["assets/moddedmc/moddedmc/item_gauges.json"])?;
        assert_eq!(
            value,
            json!({"fixture:charge": {
                "data_key": "energy", "capacity": 1800, "bar_color": 49151,
                "text_color": 5636095, "unit": "âš¡"
            }})
        );
        Ok(())
    }
}

#[cfg(test)]
mod face_uv_tests {
    use super::{fit_face_uvs, json};

    #[test]
    fn out_of_bounds_face_uvs_keep_their_extent_and_direction() {
        let mut model = json!({"elements": [{"faces": {
            "north": {"uv": [14, 4, 20, 10]},
            "south": {"uv": [20, 10, 14, 4]},
            "east": {"uv": [1, -2, 5, 4]},
            "west": {"uv": [0, 0, 16, 16]}
        }}]});
        fit_face_uvs(&mut model);
        let faces = &model["elements"][0]["faces"];
        assert_eq!(faces["north"]["uv"], json!([10.0, 4.0, 16.0, 10.0]));
        assert_eq!(faces["south"]["uv"], json!([16.0, 10.0, 10.0, 4.0]));
        assert_eq!(faces["east"]["uv"], json!([1.0, 0.0, 5.0, 6.0]));
        assert_eq!(faces["west"]["uv"], json!([0, 0, 16, 16]));
    }
}

#[cfg(test)]
mod stock_carrier_model_tests {
    use super::{
        Block, CarrierShapeCatalog, ExplicitCarrierShape, FULL_CARRIER_BOX, block_variant,
        stock_carrier_model,
    };
    use pumpkin_data::block_properties::{Half, HorizontalFacing, OakTrapdoorLikeProperties};

    #[test]
    fn shape_catalog_keeps_selection_separate_from_collision_between_states() {
        let mut key = super::ShapeKey::default();
        assert!(key.read(Block::TORCH.default_state));
        let torch = key.catalog_entry().unwrap_or_default();
        assert_eq!(torch["collision"], serde_json::json!([]));
        assert!(
            torch["outline"]
                .as_array()
                .is_some_and(|boxes| !boxes.is_empty())
        );

        assert!(key.read(Block::AIR.default_state));
        assert_eq!(
            key.catalog_entry(),
            Some(serde_json::json!({"outline": [], "collision": []}))
        );
        assert!(key.read(Block::STONE.default_state));
        assert!(key.is_full_cube());
        assert_eq!(
            key.catalog_entry(),
            Some(
                serde_json::json!({"outline": [FULL_CARRIER_BOX], "collision": [FULL_CARRIER_BOX]})
            )
        );
        assert!(key.read(Block::TORCH.default_state));
        assert_eq!(key.catalog_entry(), Some(torch));
    }

    #[test]
    fn unused_copper_trapdoor_carriers_keep_vanilla_models() -> std::io::Result<()> {
        for (carrier, model) in [
            (&Block::WAXED_COPPER_TRAPDOOR, "copper_trapdoor"),
            (
                &Block::WAXED_EXPOSED_COPPER_TRAPDOOR,
                "exposed_copper_trapdoor",
            ),
            (
                &Block::WAXED_WEATHERED_COPPER_TRAPDOOR,
                "weathered_copper_trapdoor",
            ),
            (
                &Block::WAXED_OXIDIZED_COPPER_TRAPDOOR,
                "oxidized_copper_trapdoor",
            ),
        ] {
            for state in carrier.states {
                let props = OakTrapdoorLikeProperties::from_state_id(state.id);
                let (part, y) = match (props.open, props.half, props.facing) {
                    (true, _, HorizontalFacing::North) => ("open", 0),
                    (true, _, HorizontalFacing::East) => ("open", 90),
                    (true, _, HorizontalFacing::South) => ("open", 180),
                    (true, _, HorizontalFacing::West) => ("open", 270),
                    (false, Half::Top, _) => ("top", 0),
                    (false, Half::Bottom, _) => ("bottom", 0),
                };
                let variant = block_variant(carrier, state.id)
                    .ok_or_else(|| std::io::Error::other("missing carrier properties"))?;
                let actual = stock_carrier_model(carrier, state.id, &variant);
                assert_eq!(actual["model"], format!("minecraft:block/{model}_{part}"));
                assert_eq!(actual["y"], y);
            }
        }
        Ok(())
    }

    #[test]
    fn explicit_carriers_keep_empty_collision_and_a_separate_outline() -> serde_json::Result<()> {
        let thin = [0.0, 0.0, 0.0, 1.0, 0.0625, 1.0];
        let carpet = || ExplicitCarrierShape {
            collision: Vec::new(),
            outline: vec![thin],
        };
        let mut catalog = CarrierShapeCatalog::default();
        catalog.record_explicit(1, Some(carpet()));
        catalog.record_explicit(1, Some(carpet()));
        catalog.record_explicit(2, Some(carpet()));
        catalog.record_explicit(2, None);
        catalog.record_explicit(2, Some(carpet()));
        assert_eq!(
            serde_json::to_value(&catalog.explicit[&1])?,
            serde_json::json!({ "collision": [], "outline": [thin] })
        );
        assert_eq!(catalog.explicit[&2], None);
        Ok(())
    }

    #[test]
    fn shared_carriers_do_not_inherit_an_unrelated_partial_shape() {
        let plate = [0.0, 0.0, 0.0, 1.0, 0.0625, 1.0];
        let shaft = [0.0, 0.3125, 0.3125, 1.0, 0.6875, 0.6875];
        let mut catalog = CarrierShapeCatalog::default();
        catalog.record(1, vec![plate]);
        catalog.record(1, vec![shaft]);
        catalog.record(1, vec![plate]);
        catalog.record(2, vec![shaft]);
        catalog.record(2, vec![shaft]);
        catalog.record(3, vec![]);
        catalog.record(3, vec![shaft]);
        catalog.record(4, vec![FULL_CARRIER_BOX]);
        let shapes = catalog.finish();
        assert_eq!(shapes[&1], vec![FULL_CARRIER_BOX]);
        assert_eq!(shapes[&2], vec![shaft]);
        assert_eq!(shapes[&3], vec![FULL_CARRIER_BOX]);
        assert!(!shapes.contains_key(&4));
    }
}

#[cfg(test)]
mod glass_render_tests {
    use super::{Block, BlockAssets, GlassRender, Pack, StateAssets};
    use std::{collections::BTreeMap, io};

    #[test]
    fn cull_groups_follow_registered_blocks_and_exclude_fluids() -> io::Result<()> {
        let assets = |id: &str, count, render| BlockAssets {
            model_tints: BTreeMap::new(),
            id: id.to_owned(),
            item_model: String::new(),
            has_item: false,
            states: (0..count)
                .map(|_| StateAssets {
                    model: String::new(),
                    rotating_model: String::new(),
                    overflow_body: String::new(),
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    bounded: false,
                    uvlock: false,
                    straight_stair_display: false,
                    block_display_carrier: None,
                    scaffolding: None,
                    trapdoor: false,
                    wall: None,
                    pane: false,
                    multipart: false,
                    beacon_color: None,
                    glass_render: Some(render),
                })
                .collect(),
        };
        let mut pack = Pack::default();
        pack.glass_render_catalog(&[
            assets("minecraft:glass", 1, GlassRender::Cutout),
            assets("minecraft:oak_log", 2, GlassRender::Translucent),
            assets("minecraft:birch_log", 2, GlassRender::Translucent),
            assets("minecraft:water", 2, GlassRender::Fluid),
        ])?;

        let carrier = |block: &Block, index: usize| block.states[index].id.vanilla_view().as_u16();
        let groups: BTreeMap<u16, u16> =
            serde_json::from_slice(&pack.files["assets/moddedmc/moddedmc/glass_cull_groups.json"])?;
        assert_eq!(
            groups,
            BTreeMap::from([
                (carrier(&Block::OAK_LOG, 1), carrier(&Block::OAK_LOG, 0)),
                (carrier(&Block::BIRCH_LOG, 1), carrier(&Block::BIRCH_LOG, 0)),
            ])
        );
        let layers: BTreeMap<u16, u8> =
            serde_json::from_slice(&pack.files["assets/moddedmc/moddedmc/glass_render.json"])?;
        assert_eq!(layers[&carrier(&Block::GLASS, 0)], 0);
        assert_eq!(layers[&carrier(&Block::OAK_LOG, 1)], 1);
        assert_eq!(layers[&carrier(&Block::WATER, 1)], 1);
        Ok(())
    }
}

#[cfg(test)]
mod pane_model_tests {
    use super::{Pack, Value, content_panes, json};

    #[test]
    fn pane_display_preserves_rotation_without_vanilla_client_assets() -> std::io::Result<()> {
        let mut pack = Pack::default();
        pack.jars.insert("minecraft".into(), None);
        pack.prefetched.insert(
            "assets/test/blockstates/pane.json".into(),
            serde_json::to_vec(&json!({"multipart": [
                {"when": {"east": true}, "apply": {"model": "test:block/pane", "y": 90}},
                {"when": {"west": true}, "apply": {"model": "test:block/pane", "y": 270}}
            ]}))?,
        );
        pack.prefetched.insert(
            "assets/test/models/block/pane.json".into(),
            serde_json::to_vec(&json!({
                "parent": "minecraft:block/template_glass_pane_side",
                "textures": {"pane": "minecraft:block/glass", "edge": "minecraft:block/glass_pane_top"}
            }))?,
        );
        let ids = pack.pane_models("test", "pane", content_panes::DISPLAY_CARRIER.0)?;
        assert!(ids.is_some());
        for (index, rotation) in [-90, -270].into_iter().enumerate() {
            let path = format!("assets/test/models/moddedmc/pane/pane/part_{index}.json");
            let model: Value = serde_json::from_slice(&pack.files[&path])?;
            assert_eq!(model["parent"], "test:block/pane");
            assert_eq!(
                model["display"]["fixed"]["rotation"],
                json!([0, rotation, 0])
            );
            assert_eq!(model["display"]["fixed"]["scale"], json!([1, 1, 1]));
        }
        for (mask, expected) in [(2, vec![0]), (8, vec![1]), (10, vec![0, 1])] {
            let path = format!("assets/test/items/moddedmc/pane/pane/{mask}.json");
            let item: Value = serde_json::from_slice(&pack.files[&path])?;
            let models: Vec<_> = expected
                .into_iter()
                .map(|index| json!({"type": "minecraft:model", "model": format!("test:moddedmc/pane/pane/part_{index}")}))
                .collect();
            assert_eq!(item["model"]["models"], json!(models));
        }
        assert!(!pack.missing);
        Ok(())
    }

    #[test]
    fn pane_inherits_unnamespaced_vanilla_geometry_and_rotates_it() -> std::io::Result<()> {
        let mut pack = Pack::default();
        pack.json(
            "assets/test/models/block/pane.json",
            &json!({"parent": "block/pane_template", "textures": {"pane": "test:block/pane"}}),
        )?;
        pack.json(
            "assets/minecraft/models/block/pane_template.json",
            &json!({"parent": "minecraft:block/pane_geometry"}),
        )?;
        pack.json(
            "assets/minecraft/models/block/pane_geometry.json",
            &json!({"elements": [{"from": [7, 0, 0], "to": [9, 16, 7], "faces": {
                "north": {"texture": "#pane", "cullface": "north"}
            }}]}),
        )?;
        let model = pack.oriented_pane_model("test:block/pane", 90);
        assert_eq!(
            model,
            Some(json!({"parent": "test:block/pane", "elements": [{
                "from": [9.0, 0.0, 7.0], "to": [16.0, 16.0, 9.0],
                "faces": {"east": {"texture": "#pane"}}
            }]}))
        );
        pack.json(
            "assets/minecraft/models/block/pane_geometry.json",
            &json!({"parent": "block/pane_template"}),
        )?;
        assert!(pack.oriented_pane_model("test:block/pane", 0).is_none());
        Ok(())
    }
}

#[cfg(test)]
mod model_merge_tests {
    use super::{ModelFace, Pack, TRANSPARENT_PNG, Value, json};

    #[test]
    fn invisible_carrier_has_a_particle_sprite_without_geometry() -> std::io::Result<()> {
        let mut pack = Pack::default();
        pack.fallback_models()?;
        let path = "assets/moddedmc/models/block/empty.json";
        let model: Value = serde_json::from_slice(&pack.files[path])?;
        assert_eq!(
            model,
            json!({"elements": [], "textures": {"particle": "moddedmc:block/empty"}})
        );
        assert_eq!(
            pack.files["assets/moddedmc/textures/block/empty.png"],
            TRANSPARENT_PNG
        );
        assert!(!pack.missing);
        let mut legacy_empty = json!({"elements": [], "textures": {}});
        pack.ensure_model_particle(&mut legacy_empty);
        assert_eq!(legacy_empty, model);
        assert_eq!(pack.merge_model_elements(&[]), Some(model));
        Ok(())
    }

    #[test]
    fn legacy_particle_accepts_default_minecraft_namespace() {
        let pack = Pack::default();
        let mut model = json!({"textures": {"blade": "block/stonecutter_saw"}});
        pack.ensure_model_particle(&mut model);
        assert_eq!(model["textures"]["particle"], "#blade");
    }

    #[test]
    fn south_panel_turns_up_with_the_released_face_uv_order() {
        let mut panel = json!({
            "from": [0, 0, 15], "to": [16, 16, 16],
            "faces": {"south": {"texture": "#face", "uv": [1, 2, 3, 4], "cullface": "south"}}
        });
        assert_eq!(ModelFace::Up.orient(&mut panel), Some(()));
        assert_eq!(
            panel,
            json!({
                "from": [0.0, 15.0, 0.0], "to": [16.0, 16.0, 16.0],
                "faces": {"up": {"texture": "#face", "uv": [1, 2, 3, 4], "cullface": "up"}}
            })
        );
    }

    #[test]
    fn merged_elements_keep_their_own_inherited_textures() -> std::io::Result<()> {
        let mut pack = Pack::default();
        for (name, model) in [
            (
                "parent",
                json!({"textures": {"face": "test:block/first", "particle": "#face"}}),
            ),
            (
                "first",
                json!({
                    "parent": "test:block/parent",
                    "elements": [{"faces": {"north": {"texture": "#face"}}}]
                }),
            ),
            (
                "second",
                json!({
                    "textures": {"face": "test:block/second"},
                    "elements": [{"faces": {"south": {"texture": "#face"}}}]
                }),
            ),
        ] {
            let path = format!("assets/test/models/block/{name}.json");
            pack.json(&path, &model)?;
            pack.visited.insert(path);
        }
        let parts =
            serde_json::from_value::<Vec<_>>(json!(["test:block/first", "test:block/second"]))?;
        let model = pack.merge_model_elements(&parts);
        assert_eq!(
            model,
            Some(json!({
                "elements": [
                    {"faces": {"north": {"texture": "#part_0_face"}}},
                    {"faces": {"south": {"texture": "#part_1_face"}}}
                ],
                "textures": {
                    "part_0_face": "test:block/first",
                    "part_0_particle": "#part_0_face",
                    "part_1_face": "test:block/second",
                    "particle": "#part_0_face"
                }
            }))
        );
        Ok(())
    }
}

#[cfg(test)]
mod sound_volume_tests {
    use super::{ASSET_ROOTS, ItemAssets, Pack, PoisonError, add_asset_root, fs};

    #[test]
    fn legacy_model_sprites_share_an_atlas_and_get_a_particle() -> std::io::Result<()> {
        let namespace = format!("model_atlas_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let model_path = format!("{prefix}/models/block/model.json");
        let parent_path = format!("{prefix}/models/block/parent.json");
        let entity = format!("{prefix}/textures/entity/hat.png");
        let item = format!("{prefix}/textures/item/button.png");
        let block = format!("{prefix}/textures/block/lamp.png");
        let alias = format!("{prefix}/textures/block/moddedmc/atlas/entity/hat.png");
        let metadata = br#"{"animation":{"frametime":3}}"#;
        for (path, bytes) in [
            (
                model_path.clone(),
                serde_json::to_vec(&super::json!({
                    "parent": format!("{namespace}:block/parent"),
                    "elements": [{"faces": {"north": {"texture": "#hat"}}}]
                }))?,
            ),
            (
                parent_path,
                serde_json::to_vec(&super::json!({
                    "parent": "block/block",
                    "textures": {
                        "hat": format!("{namespace}:entity/hat"),
                        "button": format!("{namespace}:item/button"),
                        "lamp": format!("{namespace}:block/lamp")
                    }
                }))?,
            ),
            (entity.clone(), super::TRANSPARENT_PNG.to_vec()),
            (item.clone(), super::TRANSPARENT_PNG.to_vec()),
            (format!("{entity}.mcmeta"), metadata.to_vec()),
            (block.clone(), super::TRANSPARENT_PNG.to_vec()),
            (format!("{block}.mcmeta"), metadata.to_vec()),
        ] {
            let file = root.join(path);
            fs::create_dir_all(
                file.parent()
                    .ok_or_else(|| std::io::Error::other("missing asset parent"))?,
            )?;
            fs::write(file, bytes)?;
        }
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let id = format!("{namespace}:block/model");
        let result = pack.model(&id);
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        assert_eq!(result, id);
        let parent: super::Value =
            serde_json::from_slice(&pack.files[&format!("{prefix}/models/block/parent.json")])?;
        assert_eq!(
            parent["textures"]["hat"],
            format!("{namespace}:block/moddedmc/atlas/entity/hat")
        );
        assert_eq!(
            parent["textures"]["button"],
            format!("{namespace}:block/moddedmc/atlas/item/button")
        );
        assert_eq!(parent["textures"]["particle"], "#button");
        let child: super::Value = serde_json::from_slice(&pack.files[&model_path])?;
        assert!(child.get("textures").is_none());
        assert_eq!(pack.files[&alias], pack.files[&entity]);
        assert_eq!(pack.files[&format!("{alias}.mcmeta")], metadata);
        assert_eq!(pack.files[&format!("{block}.mcmeta")], metadata);
        assert!(pack.files.contains_key(&item));
        assert!(!pack.files.contains_key(&format!("{item}.mcmeta")));
        assert!(!pack.missing);
        Ok(())
    }

    #[test]
    fn custom_particle_assets_preserve_optional_animation_metadata() -> std::io::Result<()> {
        let namespace = format!("particle_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let definition = format!("{prefix}/particles/smoke.json");
        let catalog = format!("{prefix}/moddedmc/particles.json");
        let sprite = format!("{prefix}/textures/particle/smoke.png");
        let metadata = format!("{sprite}.mcmeta");
        let animation = br#"{"animation":{"frametime":3,"interpolate":true}}"#;
        for (path, bytes) in [
            (
                &definition,
                serde_json::to_vec(&serde_json::json!({
                    "textures": [format!("{namespace}:smoke")]
                }))?,
            ),
            (&catalog, br#"{"smoke":{}}"#.to_vec()),
            (&sprite, super::TRANSPARENT_PNG.to_vec()),
            (&metadata, animation.to_vec()),
        ] {
            let file = root.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, bytes)?;
        }
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let result = pack.custom_particle_assets(&namespace);
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        result?;
        assert_eq!(
            pack.files.get(&metadata).map(Vec::as_slice),
            Some(animation.as_slice())
        );
        assert!(pack.files.contains_key(&sprite));
        assert!(pack.files.contains_key(&catalog));
        Ok(())
    }

    #[test]
    fn custom_particles_can_reference_client_owned_vanilla_sprites() -> std::io::Result<()> {
        let namespace = format!("particle_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let definition = format!("{prefix}/particles/breath.json");
        let missing = format!("{prefix}/particles/missing.json");
        let catalog = format!("{prefix}/moddedmc/particles.json");
        // An absent server-side path in the vanilla namespace is deliberately
        // deferred to the client. Non-vanilla dependencies must still exist.
        let vanilla_sprite = format!("minecraft:{namespace}/client_sprite");
        for (path, bytes) in [
            (
                &definition,
                serde_json::to_vec(&serde_json::json!({"textures": [vanilla_sprite]}))?,
            ),
            (
                &missing,
                serde_json::to_vec(
                    &serde_json::json!({"textures": [format!("{namespace}:absent")]}),
                )?,
            ),
            (&catalog, br#"{"breath":{},"missing":{}}"#.to_vec()),
        ] {
            let file = root.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, bytes)?;
        }
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let result = pack.custom_particle_assets(&namespace);
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        result?;
        assert!(pack.files.contains_key(&definition));
        assert!(!pack.files.contains_key(&missing));
        assert!(!pack.files.contains_key(&format!(
            "assets/minecraft/textures/particle/{namespace}/client_sprite.png"
        )));
        let profiles: super::Value = serde_json::from_slice(&pack.files[&catalog])?;
        assert_eq!(profiles, serde_json::json!({"breath": {}}));
        Ok(())
    }

    #[test]
    fn custom_effect_glow_assets_are_bounded_json_objects() -> std::io::Result<()> {
        let namespace = format!("effect_glow_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}/moddedmc/effect_glows");
        let valid = format!("{prefix}/valid.json");
        let array = format!("{prefix}/array.json");
        let oversized = format!("{prefix}/oversized.json");
        let data = br#"{"high_amplifier":3}"#;
        fs::create_dir_all(root.join(&prefix))?;
        fs::write(root.join(&valid), data)?;
        fs::write(root.join(&array), b"[]")?;
        let mut large = data.to_vec();
        large.resize(4097, b' ');
        fs::write(root.join(&oversized), large)?;
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        for name in ["valid", "array", "oversized", "missing"] {
            pack.custom_effect_glow_asset(&namespace, name);
        }
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        assert_eq!(
            pack.files.get(&valid).map(Vec::as_slice),
            Some(data.as_slice())
        );
        assert!(!pack.files.contains_key(&array));
        assert!(!pack.files.contains_key(&oversized));
        assert!(!pack.files.contains_key(&format!("{prefix}/missing.json")));
        Ok(())
    }

    #[test]
    fn wall_arms_resolve_the_placeholder_texture_when_the_post_is_missing() -> std::io::Result<()> {
        let mut pack = Pack::default();
        pack.fallback_models()?;
        let post = "missing_wall_test:block/example_wall_post";
        pack.wall_item(
            "missing_wall_test",
            "example_wall",
            post,
            &super::BTreeMap::new(),
        )?;
        let placeholder: super::Value =
            serde_json::from_slice(&pack.files["assets/moddedmc/models/block/placeholder.json"])?;
        for (shape, top) in [("low", 14), ("tall", 16)] {
            for side in crate::content_walls::SIDES {
                let model: super::Value = serde_json::from_slice(
                    &pack.files[&format!(
                        "assets/missing_wall_test/models/moddedmc/wall/example_wall_{side}_{shape}.json"
                    )],
                )?;
                assert_eq!(model["parent"], super::PLACEHOLDER);
                assert_eq!(model["elements"][0]["to"][1], top);
                let faces = model["elements"][0]["faces"]
                    .as_object()
                    .ok_or_else(|| std::io::Error::other("generated wall arm has no faces"))?;
                assert_eq!(faces.len(), 5);
                for face in faces.values() {
                    let key = face["texture"]
                        .as_str()
                        .and_then(|texture| texture.strip_prefix('#'))
                        .ok_or_else(|| {
                            std::io::Error::other("wall face has no texture reference")
                        })?;
                    assert_eq!(placeholder["textures"][key], super::PLACEHOLDER);
                }
            }
        }
        assert!(pack.missing);
        Ok(())
    }

    #[test]
    fn wall_arms_retain_the_source_models_directional_textures() -> std::io::Result<()> {
        let mut pack = Pack::default();
        let stem = "assets/test/models/block/directional_wall";
        let post_path = format!("{stem}_post.json");
        let post = "test:block/directional_wall_post";
        pack.visited.insert(post_path.clone());
        pack.json(
            &post_path,
            &super::json!({"textures": {"north": "minecraft:block/bricks"}}),
        )?;
        for (suffix, height) in [("_side", 14), ("_side_tall", 16)] {
            let path = format!("{stem}{suffix}.json");
            pack.visited.insert(path.clone());
            pack.json(&path, &super::json!({
                "textures": {"outer": "minecraft:block/bricks", "edge": "minecraft:block/smooth_stone"},
                "elements": [{
                    "from": [5, 0, 0], "to": [11, height, 8],
                    "faces": {
                        "north": {"texture": "#outer", "cullface": "north"},
                        "west": {"texture": "#edge"}
                    }
                }]
            }))?;
        }

        pack.wall_item("test", "directional_wall", post, &super::BTreeMap::new())?;
        let model: super::Value = serde_json::from_slice(
            &pack.files["assets/test/models/moddedmc/wall/directional_wall_east_low.json"],
        )?;
        assert_eq!(model["parent"], "test:block/directional_wall_side");
        assert_eq!(
            model["elements"][0]["faces"]["east"],
            super::json!({"texture": "#outer"})
        );
        assert_eq!(
            model["elements"][0]["faces"]["north"],
            super::json!({"texture": "#edge"})
        );
        assert!(!pack.missing);
        Ok(())
    }

    #[test]
    fn local_client_assets_select_textures_and_translations_from_release_jar() -> std::io::Result<()>
    {
        let namespace = format!("client_assets_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let texture = format!("{prefix}/textures/misc/tile.png");
        let language = format!("{prefix}/lang/en_us.json");
        let biome = format!("biome.{namespace}.example");
        let mut release = Pack::default();
        release
            .files
            .insert(texture.clone(), super::TRANSPARENT_PNG.to_vec());
        release.json(
            &language,
            &super::json!({&biome: "Example Cave", "unrelated": "Hidden"}),
        )?;
        fs::create_dir_all(root.join(format!("{prefix}/moddedmc")))?;
        let archive = root.join("release.jar");
        release.write_zip(fs::File::create(&archive)?)?;
        fs::write(
            root.join(format!("{prefix}/moddedmc/local_client_assets.json")),
            serde_json::to_vec(&super::json!({
                "textures": ["textures/misc/tile.png"],
                "texture_aliases": {"textures/block/tile.png": "textures/misc/tile.png"},
                "atlas_sprites": {"chests": ["misc/tile"]},
                "translations": [&biome],
                "equipment_overlays": true,
            }))?,
        )?;
        let overlays = format!("{prefix}/moddedmc/equipment_overlays.json");
        fs::write(root.join(&overlays), b"{}")?;
        let mut pack = Pack::default();
        pack.add_atlas_sprites("chests", vec!["other:entity/chest/custom".into()])?;
        pack.jars.insert(
            namespace.clone(),
            Some(super::AssetJar::new(std::io::Cursor::new(
                std::sync::Arc::from(fs::read(archive)?),
            ))?),
        );
        add_asset_root(root.clone());
        pack.local_client_assets(&namespace);
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        pack.jars.clear();
        fs::remove_dir_all(root)?;
        assert_eq!(pack.files[&texture], super::TRANSPARENT_PNG);
        let atlas: serde_json::Value =
            serde_json::from_slice(&pack.files["assets/minecraft/atlases/chests.json"])?;
        let sources = atlas["sources"]
            .as_array()
            .ok_or_else(|| std::io::Error::other("missing atlas sources"))?;
        assert!(
            sources
                .iter()
                .any(|source| source["resource"] == format!("{namespace}:misc/tile"))
        );
        assert!(
            sources
                .iter()
                .any(|source| source["resource"] == "other:entity/chest/custom")
        );
        assert_eq!(pack.files[&overlays], b"{}");
        assert_eq!(
            pack.files[&format!("{prefix}/textures/block/tile.png")],
            super::TRANSPARENT_PNG
        );
        let actual: serde_json::Value = serde_json::from_slice(&pack.files[&language])?;
        assert_eq!(actual, super::json!({biome: "Example Cave"}));
        Ok(())
    }

    #[test]
    fn namespace_assets_include_custom_sound_subtitle_translations() -> std::io::Result<()> {
        let namespace = format!("subtitle_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let assets = root.join("assets").join(&namespace);
        fs::create_dir_all(assets.join("lang"))?;
        fs::write(
            assets.join("sounds.json"),
            br#"{"click":{"subtitle":"subtitle.test.click","sounds":[]}}"#,
        )?;
        for (locale, label) in [("en_us", "Click"), ("de_de", "Klick")] {
            fs::write(
                assets.join("lang").join(format!("{locale}.json")),
                serde_json::to_vec(&serde_json::json!({
                    "subtitle.test.click": label,
                    "item.test.unrelated": "Unrelated"
                }))?,
            )?;
        }
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let result = pack.namespace_assets(
            &[],
            &[ItemAssets {
                id: format!("{namespace}:machine"),
                model: "minecraft:item/paper".into(),
                gauge: None,
            }],
        );
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        result?;
        assert!(
            pack.files
                .contains_key(&format!("assets/{namespace}/sounds.json"))
        );
        for (locale, label) in [("en_us", "Click"), ("de_de", "Klick")] {
            let path = format!("assets/{namespace}/lang/{locale}.json");
            let actual: serde_json::Value = serde_json::from_slice(&pack.files[&path])?;
            assert_eq!(actual, serde_json::json!({"subtitle.test.click": label}));
        }
        Ok(())
    }

    #[test]
    fn namespace_assets_include_the_gliding_indicator_and_its_texture() -> std::io::Result<()> {
        let namespace = format!("gliding_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let prefix = format!("assets/{namespace}");
        let config = format!("{prefix}/moddedmc/gliding_indicator.json");
        let texture = format!("{prefix}/textures/gui/icon.png");
        let config_bytes =
            br#"{"texture":"textures/gui/icon.png","origin":[247,0],"atlas_size":[256,64]}"#;
        fs::create_dir_all(root.join(format!("{prefix}/moddedmc")))?;
        fs::create_dir_all(root.join(format!("{prefix}/textures/gui")))?;
        fs::write(root.join(&config), config_bytes)?;
        fs::write(root.join(&texture), b"atlas bytes")?;
        add_asset_root(root.clone());

        let mut pack = Pack::default();
        let result = pack.namespace_assets(
            &[],
            &[ItemAssets {
                id: format!("{namespace}:example"),
                model: "minecraft:item/paper".into(),
                gauge: None,
            }],
        );

        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_file(root.join(&config))?;
        fs::remove_file(root.join(&texture))?;
        fs::remove_dir(root.join(format!("{prefix}/moddedmc")))?;
        fs::remove_dir(root.join(format!("{prefix}/textures/gui")))?;
        fs::remove_dir(root.join(format!("{prefix}/textures")))?;
        fs::remove_dir(root.join(&prefix))?;
        fs::remove_dir(root.join("assets"))?;
        fs::remove_dir(&root)?;

        result?;
        assert_eq!(pack.files[&config], config_bytes);
        assert_eq!(pack.files[&texture], b"atlas bytes");
        Ok(())
    }

    #[test]
    fn namespace_assets_include_sound_volume_catalog_without_custom_sounds() -> std::io::Result<()>
    {
        let namespace = format!("volume_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let path = format!("assets/{namespace}/moddedmc/sound_volumes.json");
        let file = root.join(&path);
        let directory = root.join("assets").join(&namespace).join("moddedmc");
        fs::create_dir_all(&directory)?;
        let catalog = br#"{"noise":["minecraft:block.stone.hit"]}"#;
        fs::write(&file, catalog)?;
        add_asset_root(root.clone());
        let mut pack = Pack::default();
        let result = pack.namespace_assets(
            &[],
            &[ItemAssets {
                id: format!("{namespace}:machine"),
                model: "minecraft:item/paper".into(),
                gauge: None,
            }],
        );
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_file(&file)?;
        fs::remove_dir(directory)?;
        fs::remove_dir(root.join("assets").join(&namespace))?;
        fs::remove_dir(root.join("assets"))?;
        fs::remove_dir(&root)?;
        result?;
        assert_eq!(
            pack.files.get(&path).map(Vec::as_slice),
            Some(catalog.as_slice())
        );
        Ok(())
    }
}
