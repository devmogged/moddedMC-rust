use std::collections::{BTreeMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use serde::{Deserialize, Serialize};

/// Leave room for the schematic's own typed item data within MAX_STACK_DATA.
const MAX_TEMPLATE_BYTES: usize = 120 * 1024;
const MAX_CELLS: usize = 65_536;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PaletteBlock {
    #[serde(rename = "Name", alias = "id")]
    pub id: String,
    #[serde(default, rename = "Properties", alias = "properties")]
    pub properties: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub at: [i32; 3],
    pub state: usize,
    pub assembler_mode: Option<i32>,
    pub scroll_value: Option<i32>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SourceCell {
    pos: [i32; 3],
    state: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nbt: Option<Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SourceTemplate {
    #[serde(rename = "DataVersion")]
    version: i32,
    size: [i32; 3],
    palette: Vec<PaletteBlock>,
    blocks: Vec<SourceCell>,
    entities: Vec<fastnbt::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Template {
    pub size: [i32; 3],
    pub palette: Vec<PaletteBlock>,
    pub cells: Vec<Cell>,
}

/// Released SAFE_NBT blocks with typed ScrollValueBehaviour settings.
/// Admit only that scalar, not their broader saved block-entity payload.
pub(super) fn scalar_default(id: &str) -> Option<i32> {
    match id {
        "create:pulse_repeater" | "create:pulse_extender" => Some(2),
        "create:pulse_timer" => Some(20),
        crate::speed_controller::ID => Some(crate::speed_controller::DEFAULT_SPEED),
        _ if crate::chassis::is_chassis(id) => Some(crate::chassis::default_range()),
        _ => None,
    }
}

fn scalar_entity_id(id: &str) -> Option<&str> {
    if crate::chassis::is_chassis(id) {
        Some("create:chassis")
    } else {
        scalar_default(id).map(|_| id)
    }
}

pub(super) fn valid_scalar(id: &str, value: i32) -> bool {
    match id {
        "create:pulse_repeater" | "create:pulse_extender" | "create:pulse_timer" => {
            (2..=72_000).contains(&value)
        }
        crate::speed_controller::ID => (-crate::MAX_SPEED..=crate::MAX_SPEED).contains(&value),
        _ if crate::chassis::is_chassis(id) => {
            (1..=crate::server_settings::contraption_limits().chassis_range).contains(&value)
        }
        _ => false,
    }
}

/// Bind a saved flight to its exact existing registered scalar type. This
/// scope never publishes pre-glued Chassis states from a stored scalar blueprint.
pub(super) fn valid_scalar_selector(selector: &str, value: i32) -> bool {
    let (id, props) = if let Some((id, props)) = selector.split_once('[') {
        let Some(props) = props.strip_suffix(']') else {
            return false;
        };
        (id, props)
    } else {
        (selector, "")
    };
    valid_scalar(id, value)
        && (!crate::chassis::is_chassis(id) || props.is_empty()
            || props.split(',').all(|property| {
                property.split_once('=').is_some_and(|(name, value)| {
                    !name.starts_with("sticky_") || value == "false"
                })
            }))
}

fn captured_scalar(
    id: &str,
    pos: Pos,
    fields: &BTreeMap<String, Value>,
) -> Option<Value> {
    let entity_id = scalar_entity_id(id)?;
    if fields.get("id") != Some(&Value::String(entity_id.into()))
        || [("x", pos.x), ("y", pos.y), ("z", pos.z)]
            .into_iter()
            .any(|(key, value)| fields.get(key) != Some(&Value::Int(value)))
    {
        return None;
    }
    let value = match fields.get("ScrollValue") {
        None => scalar_default(id)?,
        Some(Value::Int(value)) if valid_scalar(id, *value) => *value,
        _ => return None,
    };
    Some(fastnbt::nbt!({"id": entity_id, "ScrollValue": value}))
}

fn word(s: &str, extras: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extras.contains(&c))
}

impl PaletteBlock {
    fn scalar_allowed(&self) -> bool {
        scalar_entity_id(&self.id).is_some()
            && (!crate::chassis::is_chassis(&self.id)
                || self.properties.iter().all(|(name, value)| {
                    !name.starts_with("sticky_") || value == "false"
                }))
    }

    fn exact_state(&self, content: moddedmc_api::content::Content) -> Option<u32> {
        if self.properties.is_empty() {
            return content.state(&self.id);
        }
        let properties = self.properties.iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join(",");
        content.state(&format!("{}[{properties}]", self.id))
    }

    pub(super) fn is_bed(&self) -> bool {
        let Some(color) = self
            .id
            .strip_prefix("minecraft:")
            .and_then(|name| name.strip_suffix("_bed"))
        else {
            return false;
        };
        matches!(
            color,
            "white"
                | "orange"
                | "magenta"
                | "light_blue"
                | "yellow"
                | "lime"
                | "pink"
                | "gray"
                | "light_gray"
                | "cyan"
                | "purple"
                | "blue"
                | "brown"
                | "green"
                | "red"
                | "black"
        ) && matches!(
            self.properties.get("part").map(String::as_str),
            Some("foot" | "head")
        )
    }

    pub(super) fn bed_foot_offset(&self) -> Option<[i32; 3]> {
        if !self.is_bed() || self.properties.get("part").map(String::as_str) != Some("foot") {
            return None;
        }
        Some(match self.properties.get("facing")?.as_str() {
            "north" => [0, 0, -1],
            "east" => [1, 0, 0],
            "south" => [0, 0, 1],
            "west" => [-1, 0, 0],
            _ => return None,
        })
    }

    fn valid(&self) -> bool {
        self.id
            .split_once(':')
            .is_some_and(|(domain, path)| word(domain, b"_.-") && word(path, b"_.-/"))
            && self.properties.len() <= 32
            && self
                .properties
                .iter()
                .all(|(name, value)| word(name, b"_") && word(value, b"_.-"))
    }
}

// Java's modern Bed is entirely palette state. Native legacy actors on
// normally placed Beds may expose position/identity only; never copy their NBT.
fn plain_bed_actor(bytes: &[u8], pos: Pos) -> bool {
    let Ok(Value::Compound(fields)) = fastnbt::from_bytes::<Value>(bytes) else {
        return false;
    };
    fields.len() == 4
        && matches!(fields.get("id"), Some(Value::String(id)) if id == "minecraft:bed")
        && [("x", pos.x), ("y", pos.y), ("z", pos.z)]
            .into_iter()
            .all(|(key, value)| fields.get(key) == Some(&Value::Int(value)))
}

impl Template {
    /// Ground point used by the release's Deploy tool for an unturned template.
    pub(super) fn anchor_for(&self, selected: [i32; 3]) -> Option<[i32; 3]> {
        Some([
            selected[0].checked_sub(self.size[0] / 2)?,
            selected[1],
            selected[2].checked_sub(self.size[2] / 2)?,
        ])
    }

    /// Add only supported block data to a freshly captured host palette.
    /// Other entities still refuse the whole capture.
    pub(super) fn from_world(
        mut data: Vec<u8>,
        world: World<'_>,
        min: Pos,
    ) -> Option<(Self, Vec<u8>)> {
        let template = Self::read(&data)?;
        let mut additions = BTreeMap::new();
        for cell in &template.cells {
            let pos = crate::offset(min, cell.at);
            let block = template.palette.get(cell.state)?;
            if scalar_default(&block.id).is_some() {
                if !block.scalar_allowed() {
                    return None;
                }
                let snapshot = world.entity_snapshot(pos)?;
                let content = *crate::CONTENT.get()?;
                if block.exact_state(content) != Some(snapshot.state)
                    || world.block_state(pos) != Some(snapshot.state)
                {
                    return None;
                }
                let fields: BTreeMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
                additions.insert(cell.at, captured_scalar(&block.id, pos, &fields)?);
                continue;
            }
            let Some(native) = world.block_entity(pos) else {
                continue;
            };
            if block.is_bed() && plain_bed_actor(&native, pos) {
                continue;
            }
            let id = &block.id;
            if id != crate::cart_assembler_rail::ID {
                return None;
            }
            let snapshot = world.entity_snapshot(pos)?;
            let fields: BTreeMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
            let mode = match fields.get("ScrollValue") {
                None => 0,
                Some(Value::Int(value @ 0..=2)) => *value,
                _ => return None,
            };
            additions.insert(
                cell.at,
                fastnbt::nbt!({"id": id.as_str(), "ScrollValue": mode}),
            );
        }
        let explicit_air = template
            .palette
            .iter()
            .any(|block| block.id == "minecraft:structure_void");
        if additions.is_empty() && !explicit_air {
            return Some((template, data));
        }
        let mut source: SourceTemplate = fastnbt::from_bytes(&data).ok()?;
        // SchematicExport ignores ordinary air but keeps Structure Void
        // positions, converting precisely those exported palette entries to air.
        for block in &mut source.palette {
            if block.id == "minecraft:structure_void" {
                block.id = "minecraft:air".into();
                block.properties.clear();
            }
        }
        for cell in &mut source.blocks {
            cell.nbt = additions.remove(&cell.pos);
        }
        if !additions.is_empty() {
            return None;
        }
        data = fastnbt::to_bytes(&source).ok()?;
        Some((Self::read(&data)?, data))
    }

    /// The existing client-file Table admission remains unchanged: only
    /// authoritative server capture may issue these new typed settings.
    pub(super) fn read_local(bytes: &[u8]) -> Option<Self> {
        let template = Self::read(bytes)?;
        template.cells.iter().all(|cell| cell.scroll_value.is_none()).then_some(template)
    }

    /// Read a supported palette without erasing entities or inventory data.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_TEMPLATE_BYTES {
            return None;
        }
        let src: SourceTemplate = fastnbt::from_bytes(bytes).ok()?;
        let volume = src.size.into_iter().try_fold(1usize, |n, side| {
            n.checked_mul(usize::try_from(side).ok()?)
                .filter(|n| (1..=MAX_CELLS).contains(n))
        })?;
        if src.version <= 0
            || !src.entities.is_empty()
            || src.blocks.len() > volume
            || src.blocks.is_empty() != src.palette.is_empty()
            || src.palette.len() > volume
            || !src.palette.iter().all(PaletteBlock::valid)
        {
            return None;
        }
        let mut seen = HashSet::with_capacity(src.blocks.len());
        let mut cells = Vec::with_capacity(src.blocks.len());
        for cell in src.blocks {
            let state = usize::try_from(cell.state).ok()?;
            if state >= src.palette.len()
                || cell
                    .pos
                    .into_iter()
                    .zip(src.size)
                    .any(|(at, side)| at < 0 || at >= side)
                || !seen.insert(cell.pos)
            {
                return None;
            }
            let mut assembler_mode = None;
            let mut scroll_value = None;
            if let Some(nbt) = cell.nbt {
                let block = &src.palette[state];
                let id = block.id.as_str();
                let entity_id = if id == crate::cart_assembler_rail::ID {
                    id
                } else if block.scalar_allowed() {
                    scalar_entity_id(id)?
                } else {
                    return None;
                };
                let Value::Compound(mut fields) = nbt else {
                    return None;
                };
                if !matches!(fields.remove("id"), Some(Value::String(actual)) if actual == entity_id) {
                    return None;
                }
                if id == crate::cart_assembler_rail::ID {
                    assembler_mode = Some(match fields.remove("ScrollValue") {
                        None => 0,
                        Some(Value::Int(value @ 0..=2)) => value,
                        _ => return None,
                    });
                } else {
                    scroll_value = Some(match fields.remove("ScrollValue") {
                        None => scalar_default(id)?,
                        Some(Value::Int(value)) if valid_scalar(id, value) => value,
                        _ => return None,
                    });
                }
                if !fields.is_empty() {
                    return None;
                }
            }
            cells.push(Cell {
                at: cell.pos,
                state,
                assembler_mode,
                scroll_value,
            });
        }
        cells.sort_unstable_by_key(|cell| [cell.at[1], cell.at[2], cell.at[0]]);
        Some(Self {
            size: src.size,
            palette: src.palette,
            cells,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::{Value, nbt};

    fn pack(palette: Value, blocks: Value, entities: Value) -> Vec<u8> {
        fastnbt::to_bytes(&nbt!({
            "DataVersion": 3955,
            "size": [3_i32, 2_i32, 1_i32],
            "palette": palette,
            "blocks": blocks,
            "entities": entities,
        }))
        .unwrap()
    }

    #[test]
    fn only_a_plain_current_native_bed_actor_can_be_omitted_from_capture() {
        let position = Pos {
            x: 7,
            y: 100,
            z: -3,
        };
        let exact =
            fastnbt::to_bytes(&nbt!({"id": "minecraft:bed", "x": 7, "y": 100, "z": -3})).unwrap();
        let altered = fastnbt::to_bytes(
            &nbt!({"id": "minecraft:bed", "x": 7, "y": 100, "z": -3, "future_field": 1}),
        )
        .unwrap();
        assert!(plain_bed_actor(&exact, position));
        assert!(!plain_bed_actor(&altered, position));
        assert!(!plain_bed_actor(&exact, Pos { x: 8, ..position }));
    }

    #[test]
    fn captured_and_original_structure_states_have_the_same_ordinary_printing_cells() {
        let capture = nbt!([
            {"id": "minecraft:stone"},
            {"id": "create:cart_assembler", "properties": {"rail_type": "powered_rail", "shape": "east_west"}},
        ]);
        let released = nbt!([
            {"Name": "minecraft:stone"},
            {"Name": "create:cart_assembler", "Properties": {"rail_type": "powered_rail", "shape": "east_west"}},
        ]);
        let blocks = nbt!([
            {"state": 1, "pos": [1_i32, 1_i32, 0_i32]},
            {"state": 0, "pos": [0_i32, 0_i32, 0_i32]},
        ]);
        let expected = Template {
            size: [3, 2, 1],
            palette: vec![
                PaletteBlock {
                    id: "minecraft:stone".into(),
                    properties: BTreeMap::new(),
                },
                PaletteBlock {
                    id: "create:cart_assembler".into(),
                    properties: BTreeMap::from([
                        ("rail_type".into(), "powered_rail".into()),
                        ("shape".into(), "east_west".into()),
                    ]),
                },
            ],
            cells: vec![
                Cell {
                    at: [0, 0, 0],
                    state: 0,
                    assembler_mode: None,
                    scroll_value: None,
                },
                Cell {
                    at: [1, 1, 0],
                    state: 1,
                    assembler_mode: None,
                    scroll_value: None,
                },
            ],
        };
        for palette in [capture, released] {
            assert_eq!(
                Template::read(&pack(palette, blocks.clone(), nbt!([]))),
                Some(expected.clone())
            );
        }
    }

    #[test]
    fn accepts_only_typed_cart_assembler_configuration() {
        let palette = nbt!([{"Name": "create:cart_assembler"}]);
        let blocks = nbt!([
            {"state": 0, "pos": [0_i32, 0_i32, 0_i32],
             "nbt": {"id": "create:cart_assembler", "ScrollValue": 2}}
        ]);
        let raw = pack(palette.clone(), blocks, nbt!([]));
        let template = Template::read(&raw).unwrap();
        assert_eq!(template.cells[0].assembler_mode, Some(2));
        assert_eq!(Template::read_local(&raw), Some(template));
        let foreign = nbt!([
            {"state": 0, "pos": [0_i32, 0_i32, 0_i32],
             "nbt": {"id": "minecraft:chest", "ScrollValue": 2}}
        ]);
        assert!(Template::read(&pack(palette, foreign, nbt!([]))).is_none());
    }

    #[test]
    fn captures_only_the_four_released_scalar_settings() {
        let pos = Pos { x: 7, y: 100, z: -3 };
        for (id, value) in [
            ("create:pulse_repeater", 17),
            ("create:pulse_extender", 120),
            ("create:pulse_timer", 72_000),
            ("create:rotation_speed_controller", -64),
        ] {
            let native = BTreeMap::from([
                ("id".into(), Value::String(id.into())),
                ("x".into(), Value::Int(pos.x)),
                ("y".into(), Value::Int(pos.y)),
                ("z".into(), Value::Int(pos.z)),
                ("ScrollValue".into(), Value::Int(value)),
                ("State".into(), Value::Int(1)),
                ("Speed".into(), Value::Float(99.0)),
            ]);
            let setting = captured_scalar(id, pos, &native).unwrap();
            assert_eq!(setting, nbt!({"id": id, "ScrollValue": value}));
            let palette = nbt!([{"Name": id}]);
            let cells = nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 0, "nbt": setting}]);
            let raw = pack(palette.clone(), cells, nbt!([]));
            let template = Template::read(&raw).unwrap();
            assert!(Template::read_local(&raw).is_none());
            assert_eq!(template.cells[0].scroll_value, Some(value));
            assert_eq!(template.cells[0].assembler_mode, None);
            let extra = nbt!([{"pos":[0_i32,0_i32,0_i32],"state":0,
                "nbt":{"id":id,"ScrollValue":value,"State":1}}]);
            assert!(Template::read(&pack(palette.clone(), extra, nbt!([]))).is_none());
            let plain = nbt!([{"pos":[0_i32,0_i32,0_i32],"state":0}]);
            let plain = Template::read_local(&pack(palette, plain, nbt!([]))).unwrap();
            assert_eq!(plain.cells[0].scroll_value, None);
        }
        assert!(!valid_scalar("create:pulse_timer", 1));
        assert!(!valid_scalar("create:pulse_timer", 72_001));
        assert!(!valid_scalar("create:rotation_speed_controller", 257));
        assert!(!valid_scalar("create:creative_motor", 16));
        assert_eq!(scalar_default("create:pulse_repeater"), Some(2));
        assert_eq!(scalar_default("create:pulse_timer"), Some(20));
        assert_eq!(scalar_default("create:rotation_speed_controller"), Some(16));
    }

    #[test]
    fn captures_the_shared_chassis_entity_range_without_preapplied_glue_or_local_upload() {
        let pos = Pos { x: 7, y: 100, z: -3 };
        let max = crate::server_settings::contraption_limits().chassis_range;
        for (id, sticky, value) in [
            ("create:linear_chassis", "sticky_top", 1),
            ("create:secondary_linear_chassis", "sticky_top", crate::chassis::default_range()),
            ("create:radial_chassis", "sticky_east", max),
        ] {
            let mut native = BTreeMap::from([
                ("id".into(), Value::String("create:chassis".into())),
                ("x".into(), Value::Int(pos.x)),
                ("y".into(), Value::Int(pos.y)),
                ("z".into(), Value::Int(pos.z)),
                ("ScrollValue".into(), Value::Int(value)),
                ("Unrelated".into(), Value::Int(99)),
            ]);
            let setting = captured_scalar(id, pos, &native).unwrap();
            assert_eq!(setting, nbt!({"id":"create:chassis","ScrollValue":value}));
            native.insert("id".into(), Value::String(id.into()));
            assert!(captured_scalar(id, pos, &native).is_none());
            let palette = nbt!([{"Name": id}]);
            let cells = nbt!([{"pos":[0_i32,0_i32,0_i32],"state":0,"nbt":setting}]);
            let bytes = pack(palette.clone(), cells, nbt!([]));
            assert_eq!(Template::read(&bytes).unwrap().cells[0].scroll_value, Some(value));
            assert!(Template::read_local(&bytes).is_none());
            let wrong = nbt!([{"pos":[0_i32,0_i32,0_i32],"state":0,
                "nbt":{"id":id,"ScrollValue":value}}]);
            assert!(Template::read(&pack(palette, wrong, nbt!([]))).is_none());
            let mut glued = PaletteBlock {
                id: id.into(),
                properties: BTreeMap::from([(sticky.into(), "true".into())]),
            };
            assert!(!glued.scalar_allowed());
            let props = Value::Compound(std::collections::HashMap::from([
                (sticky.into(), Value::String("true".into())),
            ]));
            let glued_palette = nbt!([{"Name":id,"Properties":props}]);
            let glued_cells = nbt!([{"pos":[0_i32,0_i32,0_i32],"state":0,
                "nbt":{"id":"create:chassis","ScrollValue":value}}]);
            assert!(Template::read(&pack(glued_palette, glued_cells, nbt!([]))).is_none());
            glued.properties.insert(sticky.into(), "false".into());
            assert!(glued.scalar_allowed());
            assert!(!valid_scalar_selector(&format!("{id}[{sticky}=true]"), value));
            assert!(valid_scalar_selector(&format!("{id}[{sticky}=false]"), value));
            assert!(!valid_scalar(id, 0));
            if let Some(too_big) = max.checked_add(1) {
                assert!(!valid_scalar(id, too_big));
            }
        }
    }

    #[test]
    fn deployed_position_centers_x_and_z_and_keeps_the_selected_floor_height() {
        let plan = Template {
            size: [3, 7, 4],
            palette: vec![],
            cells: vec![],
        };
        assert_eq!(plan.anchor_for([68, 115, -25]), Some([67, 115, -27]));
        assert_eq!(plan.anchor_for([i32::MIN, 115, -25]), None);
    }

    #[test]
    fn structurally_empty_export_does_not_hide_an_explicit_air_cell() {
        let empty = Template::read(&pack(nbt!([]), nbt!([]), nbt!([]))).unwrap();
        assert!(empty.cells.is_empty());
        assert!(empty.palette.is_empty());
        let palette = nbt!([{"Name": "minecraft:air"}]);
        let cells = nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 0}]);
        let stencil = Template::read(&pack(palette.clone(), cells, nbt!([]))).unwrap();
        assert_eq!(stencil.cells.len(), 1);
        assert_eq!(stencil.palette[stencil.cells[0].state].id, "minecraft:air");
        assert!(Template::read(&pack(palette, nbt!([]), nbt!([]))).is_none());
    }

    #[test]
    fn repeated_outside_and_payload_cells_do_not_claim_material_or_change_the_world() {
        let palette = nbt!([{"Name": "minecraft:stone"}]);
        for blocks in [
            nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 0}, {"pos": [0_i32, 0_i32, 0_i32], "state": 0}]),
            nbt!([{"pos": [3_i32, 0_i32, 0_i32], "state": 0}]),
            nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 1}]),
            nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 0, "nbt":{"id":"minecraft:chest"}}]),
        ] {
            assert!(Template::read(&pack(palette.clone(), blocks, nbt!([]))).is_none());
        }
        let blocks = nbt!([{"pos": [0_i32, 0_i32, 0_i32], "state": 0}]);
        assert!(Template::read(&pack(palette, blocks, nbt!([{"pos":[1.0, 0.0, 0.5]}]))).is_none());
    }
}
