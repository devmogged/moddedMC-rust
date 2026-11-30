//! Create 6.0.10 Nixie Tubes: attached states, analogue input and row text.
use std::collections::HashSet;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, StateIds,
    belt_tunnel::{read, shift},
    filtering::compound,
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:nixie_tube";
const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const IDS: [&str; 16] = [
    "create:white_nixie_tube",
    ID,
    "create:magenta_nixie_tube",
    "create:light_blue_nixie_tube",
    "create:yellow_nixie_tube",
    "create:lime_nixie_tube",
    "create:pink_nixie_tube",
    "create:gray_nixie_tube",
    "create:light_gray_nixie_tube",
    "create:cyan_nixie_tube",
    "create:purple_nixie_tube",
    "create:blue_nixie_tube",
    "create:brown_nixie_tube",
    "create:green_nixie_tube",
    "create:red_nixie_tube",
    "create:black_nixie_tube",
];
const FACES: [&str; 4] = ["floor", "wall", "wall_reversed", "ceiling"];
const ROW_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Nixie {
    color: usize,
    face: usize,
    facing: u8,
    wet: bool,
}

fn clockwise(dir: u8) -> u8 {
    match dir {
        2 => 5,
        5 => 3,
        3 => 4,
        _ => 2,
    }
}

impl Nixie {
    fn all(color: usize) -> impl Iterator<Item = Self> {
        (0..4).flat_map(move |face| {
            (2..6).flat_map(move |facing| {
                [false, true].map(move |wet| Self {
                    color,
                    face,
                    facing,
                    wet,
                })
            })
        })
    }
    fn props(self) -> String {
        format!(
            "double_face={},facing={},waterlogged={}",
            FACES[self.face], DIRECTIONS[self.facing as usize], self.wet
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", IDS[self.color], self.props()))
    }
    fn rotations(self) -> (i16, i16) {
        let horizontal = match self.facing {
            2 => 180,
            3 => 0,
            4 => 90,
            _ => 270,
        };
        match self.face {
            0 => (0, horizontal),
            3 => (180, horizontal),
            _ => (90, (horizontal + 180) % 360),
        }
    }
    fn shape(self) -> [ShapeBox; 2] {
        [1, 9].map(|start| {
            let end = start + 6;
            let (min, max) = match self.face {
                0 | 3 => {
                    let (bottom, top) = if self.face == 0 { (0, 12) } else { (4, 16) };
                    if self.facing < 4 {
                        ([start, bottom, 5], [end, top, 11])
                    } else {
                        ([5, bottom, start], [11, top, end])
                    }
                }
                _ => match self.facing {
                    2 => ([5, start, 4], [11, end, 16]),
                    3 => ([5, start, 0], [11, end, 12]),
                    4 => ([4, start, 5], [16, end, 11]),
                    _ => ([0, start, 5], [12, end, 11]),
                },
            };
            ShapeBox { min, max }
        })
    }
    fn left(self) -> u8 {
        match self.face {
            1 => 1,
            2 => 0,
            _ => self.facing ^ 1,
        }
    }
    fn row_matches(self, other: Self) -> bool {
        Self {
            color: other.color,
            ..self
        } == other
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (color, id) in IDS.into_iter().enumerate() {
        let name = COLORS[color]
            .split('_')
            .map(|word| {
                let mut name = word.to_owned();
                name[..1].make_ascii_uppercase();
                name
            })
            .collect::<Vec<_>>()
            .join(" ");
        let rows: Vec<_> = Nixie::all(color)
            .map(|n| {
                (
                    n,
                    n.props(),
                    format!("minecraft:iron_chain[axis=y,waterlogged={}]", n.wet),
                    n.shape(),
                )
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(n, properties, physical, shape)| {
                let (x, y) = n.rotations();
                State {
                    properties,
                    physical,
                    model: "",
                    rotating_model: "create:block/nixie_tube/block",
                    x: 0,
                    y: 0,
                    orientation: crate::directed_detector::orientation(x, y),
                    shape,
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: &format!("{name} Nixie Tube"),
                entity: ID,
                item_model: if color == 1 {
                    "create:item/nixie_tube"
                } else {
                    ""
                },
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for (color, id) in IDS.into_iter().enumerate() {
        for n in Nixie::all(color) {
            states.add(content, id, &n.props(), None);
            if let Some(id) = n.id(content) {
                states.nixies.insert(id, n);
            }
        }
    }
}

pub(crate) fn place(args: Placement<'_>, state: Nixie) -> Option<u32> {
    let horizontal = crate::nearest_looking_direction(args.yaw, 0.0);
    let (face, facing) = match args.face {
        0 => (0, clockwise(horizontal)),
        1 => (3, clockwise(horizontal)),
        2..=5 => {
            let direction = args.face;
            let yaw = f64::from(args.yaw).to_radians();
            let look = [-yaw.sin(), 0.0, yaw.cos()];
            let normal = crate::kinetics::FACES[clockwise(direction) as usize];
            let reversed = look[0] * f64::from(normal[0]) + look[2] * f64::from(normal[2]) < 0.0;
            (if reversed { 2 } else { 1 }, direction ^ 1)
        }
        _ => return None,
    };
    Nixie {
        face,
        facing,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
        ..state
    }
    .id(*CONTENT.get()?)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Data {
    #[serde(skip_serializing_if = "Option::is_none")]
    redstone_strength: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_custom_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_text_index: Option<i32>,
}
impl Data {
    fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        fastnbt::from_bytes(&world.entity(pos)?).ok()
    }
    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }
    fn set_text(&mut self, raw: &str, index: i32) {
        if self.raw_custom_text.as_deref() == Some(raw) {
            return;
        }
        self.raw_custom_text = Some(raw.to_owned());
        self.custom_text = Some(raw.to_owned());
        self.custom_text_index = Some(index);
        self.redstone_strength = None;
    }
    fn clear(&mut self) {
        self.raw_custom_text = None;
        self.custom_text = None;
        self.custom_text_index = None;
    }
    fn power(&mut self, strength: i32) {
        self.clear();
        self.redstone_strength = Some(strength.clamp(0, 15));
    }
    #[cfg(test)]
    fn digits(&self) -> String {
        if let Some(text) = &self.custom_text {
            let text = serde_json::from_str::<serde_json::Value>(text)
                .ok()
                .map(|v| literal_text(&v))
                .unwrap_or_default();
            let i = self.custom_text_index.unwrap_or_default().max(0) as usize;
            let mut chars = text.chars().skip(i.saturating_mul(2));
            return [chars.next().unwrap_or(' '), chars.next().unwrap_or(' ')]
                .into_iter()
                .collect();
        }
        format!("{:02}", self.redstone_strength.unwrap_or_default())
    }
}

// Keep the complete component, including styling. Dynamic score/selector resolution
// and the release's font renderer require the shared text interface.
pub(crate) fn name_component(item: &Value) -> Option<String> {
    let components = compound(compound(item)?.get("components")?)?;
    let name = components.get("minecraft:custom_name")?;
    match name {
        Value::String(s) => {
            let json = serde_json::from_str::<serde_json::Value>(s)
                .unwrap_or_else(|_| serde_json::Value::String(s.clone()));
            serde_json::to_string(&json).ok()
        }
        _ => serde_json::to_string(name).ok(),
    }
    .filter(|text| text.len() <= 8192)
}

#[cfg(test)]
fn literal_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(values) => values.iter().map(literal_text).collect(),
        serde_json::Value::Object(fields) => {
            let mut text = fields
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            if let Some(extra) = fields.get("extra") {
                text.push_str(&literal_text(extra));
            }
            text
        }
        _ => String::new(),
    }
}

fn row(world: World<'_>, states: &StateIds, pos: Pos, nixie: Nixie) -> Vec<(Pos, Nixie)> {
    let left = nixie.left();
    let mut start = pos;
    for _ in 0..ROW_LIMIT {
        let next = shift(start, left);
        if !states
            .nixies
            .get(&read(world, next))
            .is_some_and(|&n| nixie.row_matches(n))
        {
            break;
        }
        start = next;
    }
    let mut result = Vec::new();
    let mut current = start;
    for _ in 0..ROW_LIMIT {
        let Some(&n) = states
            .nixies
            .get(&read(world, current))
            .filter(|&&n| nixie.row_matches(n))
        else {
            break;
        };
        result.push((current, n));
        current = shift(current, left ^ 1);
    }
    result
}

pub(crate) fn source_text(world: World<'_>, pos: Pos) -> Option<String> {
    let data = Data::load(world, pos)?;
    data.custom_text.or_else(|| {
        serde_json::to_string(&data.redstone_strength.unwrap_or_default().to_string()).ok()
    })
}

pub(crate) fn target_width(world: World<'_>, states: &StateIds, pos: Pos) -> Option<usize> {
    let &nixie = states.nixies.get(&read(world, pos))?;
    Some(row(world, states, pos, nixie).len() * 2)
}

pub(crate) fn display_from_link(world: World<'_>, states: &StateIds, pos: Pos, text: &str) {
    let Some(&nixie) = states.nixies.get(&read(world, pos)) else {
        return;
    };
    for (index, (pos, _)) in row(world, states, pos, nixie).into_iter().enumerate() {
        let Some(mut data) = Data::load(world, pos) else {
            continue;
        };
        if data.raw_custom_text.as_deref() != Some(text) {
            data.set_text(text, index as i32);
            data.save(world, pos);
        }
    }
}

fn power(world: World<'_>, pos: Pos, nixie: Nixie) -> i32 {
    let mut signal = 0;
    for dir in 0..6 {
        let neighbor = shift(pos, dir);
        signal = signal.max(world.signal(neighbor, dir));
        if dir != nixie.facing ^ 1 {
            signal = signal.max(world.signal(neighbor, 1));
        }
    }
    i32::from(signal.min(15))
}

#[derive(Default)]
pub(crate) struct Active {
    pending: HashSet<Pos>,
}

impl Active {
    pub(crate) fn event(&mut self, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::UNLOADED {
            self.pending.remove(&event.position);
        } else if states.nixies.contains_key(&event.state) {
            self.pending.insert(event.position);
        }
    }
    pub(crate) fn tick(&mut self, world: World<'_>, states: &StateIds) {
        for pos in self.pending.drain() {
            let Some(&n) = states.nixies.get(&read(world, pos)) else {
                continue;
            };
            let Some(mut data) = Data::load(world, pos) else {
                continue;
            };
            if data.custom_text.is_none() {
                let strength = power(world, pos, n);
                if Some(strength) != data.redstone_strength {
                    data.power(strength);
                    data.save(world, pos);
                }
            }
        }
    }
}

pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    states: &StateIds,
    nixie: Nixie,
) -> BlockUseResult {
    if context.sneaking || !context.main_hand || !context.player.is_some_and(|p| p.may_build()) {
        return BlockUseResult::Pass;
    }
    let world = context.world;
    let pos = context.position;
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let id = item
        .as_ref()
        .and_then(item_id)
        .filter(|&id| id != "minecraft:air");
    if id.is_none() {
        let Some(mut data) = Data::load(world, pos) else {
            return BlockUseResult::Fail;
        };
        if data.custom_text.is_none() {
            return BlockUseResult::Pass;
        }
        data.power(power(world, pos, nixie));
        return if data.save(world, pos) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    let dye = id
        .and_then(|id| id.strip_prefix("minecraft:")?.strip_suffix("_dye"))
        .and_then(|name| COLORS.iter().position(|&color| color == name));
    let text = if id == Some("minecraft:name_tag") {
        item.as_ref().and_then(name_component)
    } else if id == Some(crate::clipboard::ID) {
        item.as_ref()
            .and_then(crate::clipboard::first_text)
            .or_else(|| item.as_ref().and_then(name_component))
            .or_else(|| Some("\"\"".into()))
    } else {
        None
    };
    if dye.is_none() && text.is_none() {
        return BlockUseResult::Pass;
    }
    let mut success = false;
    for (index, (pos, n)) in row(world, states, pos, nixie).into_iter().enumerate() {
        if let Some(color) = dye {
            if color == n.color {
                success = true;
                continue;
            }
            let Some(snapshot) = world.entity_snapshot(pos) else {
                continue;
            };
            let Some(target) = CONTENT.get().and_then(|&c| Nixie { color, ..n }.id(c)) else {
                continue;
            };
            success |= world.compare_replace_entity(pos, &snapshot, target, Some(&snapshot.nbt));
        } else if let Some(text) = &text {
            let Some(mut data) = Data::load(world, pos) else {
                continue;
            };
            data.set_text(text, index as i32);
            success |= data.save(world, pos);
        }
    }
    if success {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_states_shape_and_row_matching() {
        let states: Vec<_> = (0..16).flat_map(Nixie::all).collect();
        assert_eq!(states.len(), 512);
        let n = Nixie {
            color: 1,
            face: 0,
            facing: 3,
            wet: false,
        };
        assert_eq!(n.left(), 2);
        assert!(n.row_matches(Nixie { color: 6, ..n }));
        assert!(!n.row_matches(Nixie { wet: true, ..n }));
        assert_eq!(Nixie { face: 1, ..n }.left(), 1);
        assert_eq!(Nixie { face: 2, ..n }.left(), 0);
        assert_eq!(n.shape()[0].min, [1, 0, 5]);
    }
    #[test]
    fn exact_row_text_and_analogue_fallback() {
        let mut data = Data::default();
        data.power(7);
        assert_eq!(data.digits(), "07");
        data.set_text(r#"{"text":"AB","extra":[{"text":"CD"}]}"#, 1);
        assert_eq!(data.digits(), "CD");
        let saved = fastnbt::to_bytes(&data).unwrap();
        assert_eq!(fastnbt::from_bytes::<Data>(&saved).unwrap(), data);
        data.power(15);
        assert_eq!(data.digits(), "15");
        assert!(data.custom_text.is_none());
    }
}
