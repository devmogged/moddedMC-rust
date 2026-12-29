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
    pub diode_image: Option<DiodeImage>,
}

/// A released SAFE_NBT Brass Diode's two durable behavior fields. Never
/// carry native scheduling, identity, inventory or arbitrary actor data.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiodeImage {
    #[serde(rename = "State")]
    phase: i32,
    #[serde(rename = "ScrollValue")]
    interval: i32,
}

impl DiodeImage {
    fn is_diode(id: &str) -> bool {
        matches!(
            id,
            "create:pulse_repeater" | "create:pulse_extender" | "create:pulse_timer"
        )
    }

    pub(super) fn valid_for(self, id: &str) -> bool {
        let extra = if id == "create:pulse_repeater" { 2 } else { 0 };
        Self::is_diode(id)
            && (2..=72_000).contains(&self.interval)
            && (0..=self.interval + extra).contains(&self.phase)
    }

    fn from_fields(id: &str, phase: Option<Value>, interval: Option<Value>) -> Option<Self> {
        let (Some(Value::Int(phase)), Some(Value::Int(interval))) = (phase, interval) else {
            return None;
        };
        let image = Self { phase, interval };
        image.valid_for(id).then_some(image)
    }

    fn captured(id: &str, pos: Pos, mut fields: BTreeMap<String, Value>) -> Option<Self> {
        if !matches!(fields.remove("id"), Some(Value::String(actual)) if actual == id)
            || [("x", pos.x), ("y", pos.y), ("z", pos.z)]
                .into_iter()
                .any(|(key, value)| fields.remove(key) != Some(Value::Int(value)))
            || !matches!(
                fields.remove("moddedmc:PendingInputTicks"),
                None | Some(Value::Int(0..=2))
            )
        {
            return None;
        }
        let image = Self::from_fields(id, fields.remove("State"), fields.remove("ScrollValue"))?;
        fields.is_empty().then_some(image)
    }

    fn source_nbt(self, id: &str) -> Value {
        fastnbt::nbt!({"id": id, "State": self.phase, "ScrollValue": self.interval})
    }

    pub(super) fn placement_fields(self) -> Option<Vec<u8>> {
        // The owner transition installs destination identity/coordinates, and
        // the new cell's own loaded behavior schedules any live input.
        fastnbt::to_bytes(&self).ok()
    }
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

fn word(s: &str, extras: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extras.contains(&c))
}

impl PaletteBlock {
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
            let Some(native) = world.block_entity(pos) else {
                if DiodeImage::is_diode(&block.id) {
                    return None;
                }
                continue;
            };
            if block.is_bed() && plain_bed_actor(&native, pos) {
                continue;
            }
            let id = &block.id;
            if id != crate::cart_assembler_rail::ID && !DiodeImage::is_diode(id) {
                return None;
            }
            let snapshot = world.entity_snapshot(pos)?;
            let fields: BTreeMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
            let nbt = if id == crate::cart_assembler_rail::ID {
                let mode = match fields.get("ScrollValue") {
                    None => 0,
                    Some(Value::Int(value @ 0..=2)) => *value,
                    _ => return None,
                };
                fastnbt::nbt!({"id": id.as_str(), "ScrollValue": mode})
            } else {
                let content = crate::CONTENT.get()?;
                let captured_state = if block.properties.is_empty() {
                    content.state(id)?
                } else {
                    let properties = block
                        .properties
                        .iter()
                        .map(|(key, value)| format!("{key}={value}"))
                        .collect::<Vec<_>>()
                        .join(",");
                    content.state(&format!("{id}[{properties}]"))?
                };
                if world.block_state(pos) != Some(snapshot.state)
                    || snapshot.state != captured_state
                {
                    return None;
                }
                DiodeImage::captured(id, pos, fields)?.source_nbt(id)
            };
            additions.insert(cell.at, nbt);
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
            let (assembler_mode, diode_image) = if let Some(nbt) = cell.nbt {
                let block_id = &src.palette[state].id;
                let Value::Compound(mut fields) = nbt else {
                    return None;
                };
                if !matches!(fields.remove("id"), Some(Value::String(id)) if &id == block_id) {
                    return None;
                }
                let data = if block_id == crate::cart_assembler_rail::ID {
                    let mode = match fields.remove("ScrollValue") {
                        None => 0,
                        Some(Value::Int(value @ 0..=2)) => value,
                        _ => return None,
                    };
                    (Some(mode), None)
                } else if DiodeImage::is_diode(block_id) {
                    let image = DiodeImage::from_fields(
                        block_id,
                        fields.remove("State"),
                        fields.remove("ScrollValue"),
                    )?;
                    (None, Some(image))
                } else {
                    return None;
                };
                if !fields.is_empty() {
                    return None;
                }
                data
            } else {
                (None, None)
            };
            cells.push(Cell {
                at: cell.pos,
                state,
                assembler_mode,
                diode_image,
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
                    diode_image: None,
                },
                Cell {
                    at: [1, 1, 0],
                    state: 1,
                    assembler_mode: None,
                    diode_image: None,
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
        let template = Template::read(&pack(palette.clone(), blocks, nbt!([]))).unwrap();
        assert_eq!(template.cells[0].assembler_mode, Some(2));
        let foreign = nbt!([
            {"state": 0, "pos": [0_i32, 0_i32, 0_i32],
             "nbt": {"id": "minecraft:chest", "ScrollValue": 2}}
        ]);
        assert!(Template::read(&pack(palette, foreign, nbt!([]))).is_none());
    }

    #[test]
    fn brass_diodes_keep_only_the_two_typed_release_fields() {
        for (id, phase, interval) in [
            ("create:pulse_repeater", 9, 7),
            ("create:pulse_extender", 11, 11),
            ("create:pulse_timer", 8, 37),
        ] {
            let palette = nbt!([{"Name": id}]);
            let source = nbt!([
                {"state": 0, "pos": [0_i32, 0_i32, 0_i32],
                 "nbt": {"id": id, "State": phase, "ScrollValue": interval}}
            ]);
            let template = Template::read(&pack(palette.clone(), source, nbt!([]))).unwrap();
            let cell = &template.cells[0];
            assert_eq!(cell.assembler_mode, None);
            let image = cell.diode_image.unwrap();
            assert_eq!(image, DiodeImage { phase, interval });
            assert_eq!(
                fastnbt::from_bytes::<Value>(&image.placement_fields().unwrap()).unwrap(),
                nbt!({"State": phase, "ScrollValue": interval})
            );
            let pos = Pos { x: 2, y: 5, z: -3 };
            let fields = BTreeMap::from([
                ("id".into(), Value::String(id.into())),
                ("x".into(), Value::Int(2)),
                ("y".into(), Value::Int(5)),
                ("z".into(), Value::Int(-3)),
                ("State".into(), Value::Int(phase)),
                ("ScrollValue".into(), Value::Int(interval)),
                ("moddedmc:PendingInputTicks".into(), Value::Int(2)),
            ]);
            assert_eq!(DiodeImage::captured(id, pos, fields.clone()), Some(image));
            assert_eq!(
                image.source_nbt(id),
                nbt!({"id": id, "State": phase, "ScrollValue": interval})
            );
            let mut foreign = fields;
            foreign.insert("Items".into(), nbt!([]));
            assert!(DiodeImage::captured(id, pos, foreign).is_none());

            for nbt in [
                nbt!({"id": "minecraft:chest", "State": phase, "ScrollValue": interval}),
                nbt!({"id": id, "State": 0, "ScrollValue": 1}),
                nbt!({"id": id, "State": interval + 3, "ScrollValue": interval}),
                nbt!({"id": id, "State": 0, "ScrollValue": 72_001}),
                nbt!({"id": id, "State": 0_i16, "ScrollValue": interval}),
                nbt!({"id": id, "ScrollValue": interval}),
                nbt!({"id": id, "State": phase, "ScrollValue": interval, "Items": []}),
                nbt!({"id": id, "State": phase, "ScrollValue": interval, "moddedmc:PendingInputTicks": 1}),
            ] {
                let cells = nbt!([{"state": 0, "pos": [0_i32, 0_i32, 0_i32], "nbt": nbt}]);
                assert!(Template::read(&pack(palette.clone(), cells, nbt!([]))).is_none());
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
