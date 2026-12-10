//! Ponder storyboards: mods ship `assets/<namespace>/ponder/*.json` (see docs/PONDER.md); the pack
//! carries them compiled to what a vanilla client can draw, plus one item-to-scene index.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Cursor, Read};

use flate2::read::GzDecoder;
use pumpkin_data::{Block, BlockStateId, content};
use pumpkin_nbt::{Nbt, compound::NbtCompound, deserializer::NbtReadHelperJava, tag::NbtTag};
use pumpkin_world::block::BlockStateCodec;
use serde_json::{Map, Value, json};

use super::{ASSET_ROOTS, OverlayModel, Pack, PoisonError, valid_model};

pub(super) const INDEX: &str = "assets/moddedmc/moddedmc/ponder_index.json";
const MAX_SCHEMATIC_BYTES: usize = 4 * 1024 * 1024;
/// Ponder scenes are small dioramas; the largest Create schematic is well under this.
const MAX_EDGE: i32 = 64;
const MAX_BLOCKS: usize = 64 * 64 * 32;
const MAX_STEPS: usize = 4096;

/// Compiles every loaded mod's storyboards into the pack.
pub(super) fn compile(
    pack: &mut Pack,
    namespaces: &BTreeSet<String>,
    display_models: &HashMap<u32, OverlayModel>,
) -> io::Result<()> {
    let mut index: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
    let mut navigation = Map::new();
    let mut tag_keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // An integration mod can contribute scenes to another mod's items
    // without registering a single block or item in its own namespace.
    let mut namespaces = namespaces.clone();
    namespaces.extend(
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .all
            .iter()
            .flat_map(|root| std::fs::read_dir(root.join("assets")).into_iter().flatten())
            .filter_map(Result::ok)
            .filter(|entry| entry.path().join("ponder").is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|namespace| valid_model(&format!("{namespace}:ponder"))),
    );
    for namespace in &namespaces {
        let mut keys = BTreeSet::new();
        let mut paths = ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .shipped_under(namespace, &format!("assets/{namespace}/ponder/"));
        paths.retain(|path| {
            std::path::Path::new(path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        });
        paths.sort();
        for path in paths {
            let Some(bytes) = pack.read_asset(namespace, &path) else {
                continue;
            };
            let scene = path
                .strip_prefix(&format!("assets/{namespace}/ponder/"))
                .and_then(|scene| scene.strip_suffix(".json"))
                .unwrap_or_default();
            let id = format!("{namespace}:{scene}");
            match storyboard(pack, namespace, &bytes, display_models) {
                Ok((compiled, items, order)) => {
                    text_keys(&compiled, &mut keys);
                    if let Some(tags) = compiled["tags"].as_array().filter(|tags| !tags.is_empty())
                    {
                        for tag in tags.iter().filter_map(Value::as_str) {
                            if let Some((ns, name)) = tag.split_once(':') {
                                let key = format!("{ns}.ponder.tag.{name}");
                                tag_keys
                                    .entry(ns.to_owned())
                                    .or_default()
                                    .extend([key.clone(), format!("{key}.description")]);
                            }
                        }
                        navigation.insert(
                            id.clone(),
                            json!({
                                "tags": tags,
                                "group": compiled["group"],
                            }),
                        );
                    }
                    pack.json(
                        &format!("assets/{namespace}/moddedmc/ponder/{scene}.json"),
                        &compiled,
                    )?;
                    for item in items {
                        index.entry(item).or_default().push((order, id.clone()));
                    }
                }
                Err(reason) => tracing::warn!("moddedmc: skipped Ponder scene {path}: {reason}"),
            }
        }
        if !keys.is_empty() {
            translations(pack, namespace, &keys)?;
        }
    }
    if index.is_empty() {
        return Ok(());
    }
    for (namespace, keys) in tag_keys {
        translations(pack, &namespace, &keys)?;
    }
    let index: Map<String, Value> = index
        .into_iter()
        .map(|(item, mut scenes)| {
            scenes.sort_by_key(|(order, _)| *order);
            let scenes = scenes
                .into_iter()
                .map(|(_, id)| Value::String(id))
                .collect();
            (item, Value::Array(scenes))
        })
        .collect();
    let names = registered_names(&index);
    let mut result = json!({"version": 1, "items": index});
    if !names.is_empty() {
        result["names"] = Value::Object(names);
    }
    if !navigation.is_empty() {
        result["navigation"] = Value::Object(navigation);
    }
    pack.json(INDEX, &result)
}

/// The client sees carrier items, not the server's custom item registry.
/// Preserve registered names for catalog entries without translations.
fn registered_names(index: &Map<String, Value>) -> Map<String, Value> {
    index
        .keys()
        .filter_map(|id| {
            let item = pumpkin_data::item::Item::from_registry_key(id)?;
            let entry = content::item(item.id)?;
            Some((id.clone(), Value::String(entry.display_name.to_owned())))
        })
        .collect()
}

fn text_keys(compiled: &Value, keys: &mut BTreeSet<String>) {
    keys.extend(compiled["title"].as_str().map(str::to_owned));
    keys.extend(compiled["group"]["title"].as_str().map(str::to_owned));
    for step in compiled["steps"].as_array().into_iter().flatten() {
        keys.extend(step.get("key").and_then(Value::as_str).map(str::to_owned));
    }
}

/// Copies the scene text the storyboards use from the mod's language file into the pack's, which
/// may already hold other entries for the namespace.
fn translations(pack: &mut Pack, namespace: &str, keys: &BTreeSet<String>) -> io::Result<()> {
    let path = format!("assets/{namespace}/lang/en_us.json");
    let Some(source) = pack
        .read_asset(namespace, &path)
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
    else {
        tracing::warn!("moddedmc: no {path} for Ponder text");
        return Ok(());
    };
    let mut merged = pack
        .files
        .get(&path)
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(bytes).ok())
        .unwrap_or_default();
    for key in keys {
        if let Some(text) = source.get(key) {
            merged.entry(key.clone()).or_insert_with(|| text.clone());
        }
    }
    pack.json(&path, &Value::Object(merged))
}

struct Palette<'a> {
    display_models: &'a HashMap<u32, OverlayModel>,
    entries: Vec<Value>,
    by_state: HashMap<BlockStateId, usize>,
}

impl Palette<'_> {
    /// The client draws the carrier state (whose model the pack replaces) and any rotating overlay.
    fn index(&mut self, state: BlockStateId) -> usize {
        if let Some(&index) = self.by_state.get(&state) {
            return index;
        }
        let mut entry = json!({"state": state.vanilla_view().as_u32()});
        if let Some(overlay) = self.display_models.get(&state.as_u32()) {
            // A rescaled model relies on its Fixed display transform, as the world overlay does.
            entry["overlay"] = json!({
                "model": overlay.id,
                "orientation": overlay.orientation,
                "fixed": overlay.rescaled,
            });
            if let Some(body) = &overlay.body {
                entry["body"] = json!({
                    "model": body.id,
                    "orientation": body.orientation,
                    "fixed": body.rescaled,
                });
            }
        }
        if let Some(axis) = kinetic_axis(state) {
            entry["axis"] = Value::String(axis.to_owned());
        }
        self.entries.push(entry);
        self.by_state.insert(state, self.entries.len() - 1);
        self.entries.len() - 1
    }
}

/// The axis a kinetic overlay spins around, from the block's `axis` or `facing` property.
fn kinetic_axis(state: BlockStateId) -> Option<&'static str> {
    let nbt = BlockStateCodec::state_to_nbt(state);
    let properties = nbt.get_compound("Properties")?;
    if let Some(axis) = properties.get_string("axis") {
        return ["x", "y", "z"]
            .into_iter()
            .find(|candidate| *candidate == axis);
    }
    match properties.get_string("facing")? {
        "north" | "south" => Some("z"),
        "east" | "west" => Some("x"),
        "up" | "down" => Some("y"),
        _ => None,
    }
}

type Compiled = (Value, Vec<String>, i64);

fn storyboard(
    pack: &mut Pack,
    namespace: &str,
    bytes: &[u8],
    display_models: &HashMap<u32, OverlayModel>,
) -> Result<Compiled, String> {
    let board: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let items: Vec<String> = board
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|item| pumpkin_data::item::Item::from_registry_key(item).is_some())
        .map(str::to_owned)
        .collect();
    if items.is_empty() {
        return Err("no registered item opens it".into());
    }
    let title = board
        .get("title")
        .and_then(Value::as_str)
        .ok_or("missing title")?;
    let schematic = board
        .get("schematic")
        .and_then(Value::as_str)
        .ok_or("missing schematic")?;
    let (schematic_namespace, schematic_path) =
        schematic.split_once(':').unwrap_or((namespace, schematic));
    let nbt_path = format!("assets/{schematic_namespace}/ponder/{schematic_path}.nbt");
    let nbt = pack
        .read_asset(schematic_namespace, &nbt_path)
        .ok_or_else(|| format!("{nbt_path} not found"))?;
    let structure = read_structure(&nbt).ok_or_else(|| format!("{nbt_path} is not a structure"))?;

    let mut palette = Palette {
        display_models,
        entries: Vec::new(),
        by_state: HashMap::new(),
    };
    let (size, blocks, mut cells) = schematic_blocks(&structure, &mut palette)?;

    let steps = compile_steps(&board, &mut palette, &mut cells)?;
    let order = board.get("order").and_then(Value::as_i64).unwrap_or(0);
    let tags: Vec<_> = board["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| id.contains(':') && valid_model(id))
        .take(32)
        .collect();
    let group = board["group"].as_object().and_then(|group| {
        let id = group.get("id")?.as_str()?;
        let title = group.get("title")?.as_str()?;
        if !id.contains(':') || !valid_model(id) || title.is_empty() {
            return None;
        }
        Some(json!({"id": id, "title": title, "order": group.get("order").and_then(Value::as_i64).unwrap_or(0)}))
    });
    // A scene can reference release textures used by its local visual effects.
    // Resolve only bounded, valid PNG paths; original binaries remain in local jars.
    if let Some(textures) = board["textures"].as_array() {
        for texture in textures.iter().filter_map(Value::as_str).take(64) {
            let Some((ns, path)) = texture.split_once(':') else {
                continue;
            };
            if !valid_model(texture)
                || !path.starts_with("textures/")
                || !std::path::Path::new(path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            {
                continue;
            }
            let file = format!("assets/{ns}/{path}");
            if let Some(bytes) = pack.read_asset(ns, &file) {
                pack.files.entry(file).or_insert(bytes);
            }
        }
    }
    let compiled = json!({
        "version": 1,
        "title": title,
        "size": size,
        "base_plate": board.get("base_plate").cloned().unwrap_or(Value::Null),
        "scale": board.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
        "offset_y": board.get("offset_y").and_then(Value::as_f64).unwrap_or(0.0),
        "palette": palette.entries,
        "blocks": blocks,
        "steps": steps,
        "tags": tags,
        "group": group,
    });
    Ok((compiled, items, order))
}

/// The schematic's non-air blocks as `[x, y, z, palette]`, plus `speed` for spinning kinetics.
fn schematic_blocks(
    structure: &NbtCompound,
    palette: &mut Palette<'_>,
) -> Result<([i32; 3], Vec<Value>, Cells), String> {
    let saved = structure
        .get_list("palette")
        .ok_or("structure has no palette")?;
    let mut states = Vec::with_capacity(saved.len());
    for tag in saved {
        let NbtTag::Compound(entry) = tag else {
            return Err("invalid palette entry".into());
        };
        let state = palette_state(entry).ok_or_else(|| {
            format!(
                "unknown block or state {}",
                entry.get_string("Name").unwrap_or("<unnamed>")
            )
        })?;
        states.push(state);
    }
    let size = structure_size(structure).ok_or("invalid structure size")?;
    let mut blocks = Vec::new();
    let mut cells = Cells::new();
    for tag in structure
        .get_list("blocks")
        .ok_or("structure has no blocks")?
    {
        let NbtTag::Compound(block) = tag else {
            return Err("invalid block entry".into());
        };
        let pos = block
            .get_list("pos")
            .and_then(int_triple)
            .filter(|pos| pos.iter().all(|axis| (0..MAX_EDGE).contains(axis)))
            .ok_or("invalid block position")?;
        let state = usize::try_from(block.get_int("state").ok_or("block without state")?)
            .ok()
            .and_then(|index| states.get(index))
            .ok_or("block state out of range")?;
        if state.to_block().is_air() {
            continue;
        }
        if blocks.len() == MAX_BLOCKS {
            return Err("too many blocks".into());
        }
        let index = palette.index(*state);
        cells.insert(pos, *state);
        // Kinetic block entities carry their starting speed in the schematic.
        let speed = block
            .get_compound("nbt")
            .and_then(|nbt| nbt.get("Speed"))
            .and_then(NbtTag::as_numeric_float)
            .filter(|speed| speed.is_finite() && *speed != 0.0);
        blocks.push(speed.map_or_else(
            || json!([pos[0], pos[1], pos[2], index]),
            |speed| json!([pos[0], pos[1], pos[2], index, speed]),
        ));
    }
    Ok((size, blocks, cells))
}

/// The board's steps with states turned into palette indices and redstone toggles resolved.
fn compile_steps(
    board: &Value,
    palette: &mut Palette<'_>,
    cells: &mut Cells,
) -> Result<Vec<Value>, String> {
    let mut steps = Vec::new();
    for step in board
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("missing steps")?
    {
        if steps.len() == MAX_STEPS {
            return Err("too many steps".into());
        }
        let mut step = step.as_object().ok_or("step is not an object")?.clone();
        let pos = step.get("pos").and_then(json_triple);
        if let Some(state) = step.remove("state") {
            let state = state
                .as_str()
                .and_then(parse_state)
                .ok_or_else(|| format!("unknown state {state}"))?;
            step.insert("palette".into(), json!(palette.index(state)));
            if let Some(pos) = pos {
                cells.insert(pos, state);
            }
        }
        match step.get("op").and_then(Value::as_str) {
            Some("destroy_block") => {
                if let Some(pos) = pos {
                    cells.remove(&pos);
                }
            }
            // Ponder's toggleRedstonePower flips the cells' state as they are at that point.
            Some("toggle_redstone") => {
                let (Some(from), Some(to)) = (
                    step.get("from").and_then(json_triple),
                    step.get("to").and_then(json_triple),
                ) else {
                    return Err("toggle_redstone needs from and to".into());
                };
                let mut changed = Vec::new();
                for (cell, state) in cells.iter_mut() {
                    if (0..3).all(|axis| {
                        (from[axis].min(to[axis])..=from[axis].max(to[axis])).contains(&cell[axis])
                    }) && let Some(toggled) = toggle_redstone(*state)
                    {
                        *state = toggled;
                        changed.push(json!([cell[0], cell[1], cell[2], palette.index(toggled)]));
                    }
                }
                step = Map::from_iter([
                    ("op".to_owned(), json!("set_blocks")),
                    ("blocks".to_owned(), Value::Array(changed)),
                ]);
            }
            _ => {}
        }
        steps.push(Value::Object(step));
    }
    Ok(steps)
}

/// Schematic cells by position, followed through the steps that change them.
type Cells = BTreeMap<[i32; 3], BlockStateId>;

fn json_triple(value: &Value) -> Option<[i32; 3]> {
    let values = value.as_array()?;
    let axis = |index: usize| i32::try_from(values.get(index)?.as_i64()?).ok();
    Some([axis(0)?, axis(1)?, axis(2)?])
}

/// The state with its redstone power flipped: `powered` and `lit` toggle, `power` swaps 0 and 15.
fn toggle_redstone(state: BlockStateId) -> Option<BlockStateId> {
    let mut nbt = BlockStateCodec::state_to_nbt(state);
    let mut properties = nbt.get_compound("Properties")?.clone();
    let mut toggled = false;
    for key in ["powered", "lit"] {
        if let Some(value) = properties.get_string(key) {
            let flipped = if value == "true" { "false" } else { "true" };
            properties.put_string(key, flipped.to_owned());
            toggled = true;
        }
    }
    if let Some(power) = properties.get_string("power") {
        let flipped = if power == "0" { "15" } else { "0" };
        properties.put_string("power", flipped.to_owned());
        toggled = true;
    }
    if !toggled {
        return None;
    }
    nbt.put_compound("Properties", properties);
    palette_state(&nbt)
}

fn read_structure(bytes: &[u8]) -> Option<NbtCompound> {
    let mut raw = Vec::new();
    let read = if bytes.starts_with(&[0x1f, 0x8b]) {
        GzDecoder::new(bytes)
            .take(MAX_SCHEMATIC_BYTES as u64 + 1)
            .read_to_end(&mut raw)
            .ok()?
    } else {
        raw.extend_from_slice(bytes);
        raw.len()
    };
    if read > MAX_SCHEMATIC_BYTES {
        return None;
    }
    let mut cursor = Cursor::new(raw.as_slice());
    Nbt::read(&mut NbtReadHelperJava::new(&mut cursor))
        .ok()
        .map(|nbt| nbt.root_tag)
}

fn int_triple(tags: &[NbtTag]) -> Option<[i32; 3]> {
    let int = |tag: &NbtTag| match tag {
        NbtTag::Int(value) => Some(*value),
        _ => None,
    };
    let [x, y, z] = tags else { return None };
    Some([int(x)?, int(y)?, int(z)?])
}

fn structure_size(structure: &NbtCompound) -> Option<[i32; 3]> {
    int_triple(structure.get_list("size")?)
        .filter(|size| size.iter().all(|edge| (1..=MAX_EDGE).contains(edge)))
}

/// Parses `namespace:block[key=value,...]`.
fn parse_state(text: &str) -> Option<BlockStateId> {
    let (name, properties) = match text.split_once('[') {
        Some((name, rest)) => (name, Some(rest.strip_suffix(']')?)),
        None => (text, None),
    };
    let mut nbt = NbtCompound::new();
    nbt.put_string("Name", name.to_owned());
    if let Some(properties) = properties.filter(|properties| !properties.is_empty()) {
        let mut map = NbtCompound::new();
        for pair in properties.split(',') {
            let (key, value) = pair.split_once('=')?;
            map.put_string(key.trim(), value.trim().to_owned());
        }
        nbt.put_compound("Properties", map);
    }
    palette_state(&nbt)
}

/// Resolves a saved state. Release schematics omit properties our ports add, so a content block
/// keeps the listed values it has and takes its default state's values for the rest.
fn palette_state(nbt: &NbtCompound) -> Option<BlockStateId> {
    BlockStateCodec::state_from_nbt(nbt).or_else(|| {
        let block = Block::from_name(nbt.get_string("Name")?)?;
        let given: Vec<(&str, &str)> = nbt
            .get_compound("Properties")?
            .child_tags
            .iter()
            .filter_map(|(key, value)| Some((key.as_ref(), value.extract_string()?)))
            .collect();
        let default = &content::state(block.default_state.id.as_u32())?.properties;
        block
            .states
            .iter()
            .filter_map(|candidate| {
                let properties = &content::state(candidate.id.as_u32())?.properties;
                given
                    .iter()
                    .all(|(key, wanted)| properties.get(*key).is_none_or(|value| value == wanted))
                    .then(|| {
                        let defaults = properties
                            .iter()
                            .filter(|(key, value)| default.get(*key) == Some(value))
                            .count();
                        (defaults, candidate.id)
                    })
            })
            .rev()
            .max_by_key(|(score, _)| *score)
            .map(|(_, id)| id)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
    use serde_json::{Value, json};

    use super::super::{ASSET_ROOTS, Pack, PoisonError, add_asset_root};

    fn ints(values: [i32; 3]) -> NbtTag {
        NbtTag::List(values.into_iter().map(NbtTag::Int).collect())
    }

    fn structure() -> Vec<u8> {
        let mut stone = NbtCompound::new();
        stone.put_string("Name", "minecraft:stone".into());
        let mut air = NbtCompound::new();
        air.put_string("Name", "minecraft:air".into());
        let block = |pos: [i32; 3], state: i32, speed: Option<f32>| {
            let mut block = NbtCompound::new();
            block.put("pos", ints(pos));
            block.put_int("state", state);
            if let Some(speed) = speed {
                let mut nbt = NbtCompound::new();
                nbt.put_float("Speed", speed);
                block.put_compound("nbt", nbt);
            }
            NbtTag::Compound(block)
        };
        let mut root = NbtCompound::new();
        root.put("size", ints([3, 2, 3]));
        root.put_list(
            "palette",
            vec![NbtTag::Compound(stone), NbtTag::Compound(air)],
        );
        root.put_list(
            "blocks",
            vec![block([0, 0, 0], 0, Some(16.0)), block([1, 1, 1], 1, None)],
        );
        Nbt::new(String::new(), root).write().to_vec()
    }

    #[test]
    fn storyboards_compile_to_client_states_text_and_an_item_index() -> std::io::Result<()> {
        let namespace = format!("ponder_test_{}", uuid::Uuid::new_v4().simple());
        let root = std::env::temp_dir().join(&namespace);
        let ponder = root.join(format!("assets/{namespace}/ponder"));
        let lang = root.join(format!("assets/{namespace}/lang"));
        fs::create_dir_all(&ponder)?;
        fs::create_dir_all(&lang)?;
        let texture = root.join(format!("assets/{namespace}/textures/particle"));
        fs::create_dir_all(&texture)?;
        fs::write(texture.join("test.png"), b"asset bytes")?;
        fs::write(ponder.join("base.nbt"), structure())?;
        let board = json!({
            "items": ["minecraft:stone", "minecraft:not_an_item"],
            "title": format!("{namespace}.ponder.base.header"),
            "schematic": format!("{namespace}:base"),
            "tags": [format!("{namespace}:targets")],
            "group": {"id": format!("{namespace}:foods"), "title": format!("{namespace}.ponder.group.foods"), "order": -100},
            "textures": [format!("{namespace}:textures/particle/test.png")],
            "steps": [
                {"op": "show_section", "from": [0, 0, 0], "to": [2, 0, 2], "dir": "up"},
                {"op": "set_block", "pos": [1, 1, 1], "state": "minecraft:oak_log[axis=x]"},
                {"op": "text", "ticks": 40, "key": format!("{namespace}.ponder.base.text_1")},
                {"op": "set_block", "pos": [2, 0, 2], "state": "minecraft:redstone_lamp[lit=false]"},
                {"op": "toggle_redstone", "from": [0, 0, 0], "to": [2, 1, 2]},
                {"op": "toggle_redstone", "from": [2, 0, 2], "to": [2, 0, 2]}
            ]
        });
        fs::write(ponder.join("base.json"), serde_json::to_vec(&board)?)?;
        fs::write(
            ponder.join("broken.json"),
            br#"{"items":["minecraft:stone"]}"#,
        )?;
        fs::write(
            lang.join("en_us.json"),
            serde_json::to_vec(&json!({
                format!("{namespace}.ponder.base.header"): "Basics",
                format!("{namespace}.ponder.base.text_1"): "First",
                format!("{namespace}.ponder.tag.targets"): "Targets",
                format!("{namespace}.ponder.tag.targets.description"): "Target description",
                format!("{namespace}.ponder.group.foods"): "Foods",
                "block.unrelated": "Not copied",
            }))?,
        )?;
        add_asset_root(root.clone());

        let mut pack = Pack::default();
        let result = super::compile(
            &mut pack,
            // A storyboard-only add-on has no registered namespace of its own.
            &std::collections::BTreeSet::new(),
            &std::collections::HashMap::new(),
        );
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        fs::remove_dir_all(&root)?;
        result?;

        let scene: Value = serde_json::from_slice(
            &pack.files[&format!("assets/{namespace}/moddedmc/ponder/base.json")],
        )?;
        let stone = pumpkin_data::Block::STONE.default_state.id.as_u32();
        assert_eq!(scene["size"], json!([3, 2, 3]));
        assert_eq!(scene["palette"][0], json!({"state": stone}));
        // Air is left out; the stone keeps its saved kinetic speed.
        assert_eq!(scene["blocks"], json!([[0, 0, 0, 0, 16.0]]));
        assert_eq!(scene["palette"][1]["axis"], "x");
        assert_eq!(scene["steps"][1]["palette"], 1);
        assert!(scene["steps"][1].get("state").is_none());
        // Toggles follow the lamp placed by an earlier step and leave the stone and log alone.
        assert_eq!(
            scene["steps"][4],
            json!({"op": "set_blocks", "blocks": [[2, 0, 2, 3]]})
        );
        assert_eq!(
            scene["steps"][5],
            json!({"op": "set_blocks", "blocks": [[2, 0, 2, 2]]})
        );
        assert!(
            !pack
                .files
                .contains_key(&format!("assets/{namespace}/moddedmc/ponder/broken.json"))
        );

        let index: Value = serde_json::from_slice(&pack.files[super::INDEX])?;
        assert_eq!(
            index,
            json!({"version": 1, "items": {"minecraft:stone": [format!("{namespace}:base")]},
            "navigation": {format!("{namespace}:base"): {
                "tags": [format!("{namespace}:targets")],
                "group": {"id": format!("{namespace}:foods"), "title": format!("{namespace}.ponder.group.foods"), "order": -100}
            }}})
        );
        let text: Value =
            serde_json::from_slice(&pack.files[&format!("assets/{namespace}/lang/en_us.json")])?;
        assert_eq!(text.as_object().map(serde_json::Map::len), Some(5));
        assert_eq!(
            pack.files[&format!("assets/{namespace}/textures/particle/test.png")],
            b"asset bytes"
        );
        Ok(())
    }
}
