//! Create 6.0.10 Nixie Tubes: attached states, analogue input and row text.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock},
    services::create_tracks::SignalAspect,
    stacks::ItemDisplay,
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
                    // The release's shape starts on axis Z and is selected
                    // using facing.clockwise().axis; the tube row follows facing.
                    if self.facing >= 4 {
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

    fn support(self, pos: Pos) -> Pos {
        shift(
            pos,
            match self.face {
                0 => 0,
                3 => 1,
                _ => self.facing ^ 1,
            },
        )
    }

    // NixieTubeRenderer uses Y then Z rotation around the block centre.
    fn signal_rotation(self) -> [f32; 4] {
        let yaw = match self.facing {
            2 => 180.0,
            3 => 0.0,
            4 => 90.0,
            _ => 270.0,
        } - 90.0
            + if self.face == 2 { 180.0 } else { 0.0 };
        let roll: f32 = match self.face {
            1 => -90.0,
            2 => 90.0,
            3 => 180.0,
            _ => 0.0,
        };
        let (sy, cy) = (yaw * std::f32::consts::PI / 360.0).sin_cos();
        let (sz, cz) = (roll * std::f32::consts::PI / 360.0).sin_cos();
        [sy * sz, sy * cz, cy * sz, cy * cz]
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
                    model: "moddedmc:block/empty",
                    rotating_model: "",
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

pub(crate) fn literal_text(value: &serde_json::Value) -> String {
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

pub(crate) fn display_from_link(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    text: &str,
    active: &mut Active,
) {
    let Some(&nixie) = states.nixies.get(&read(world, pos)) else {
        return;
    };
    for (index, (pos, _)) in row(world, states, pos, nixie).into_iter().enumerate() {
        let Some(mut data) = Data::load(world, pos) else {
            continue;
        };
        if data.raw_custom_text.as_deref() != Some(text) {
            data.set_text(text, index as i32);
            if data.save(world, pos) {
                active.pending.insert(pos);
            }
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
    overrides: HashMap<Pos, SignalOverride>,
    local: HashSet<Pos>,
    visuals: HashMap<Pos, SignalVisual>,
    bodies: HashMap<Pos, BodyVisual>,
}

// Create DyeHelper's released front and rear electrode colours, in dye order.
const ELECTRODES: [[i32; 2]; 16] = [
    [0xEDEAE5, 0xBBB6B0],
    [0xEE9246, 0xD94927],
    [0xF062B0, 0xC04488],
    [0x69CED2, 0x508AA5],
    [0xE6D756, 0xE9AC29],
    [0xA3DF55, 0x4FB16F],
    [0xD5A8CB, 0xB86B95],
    [0x5D666F, 0x313538],
    [0x95969B, 0x707070],
    [0x3EABB4, 0x3C7872],
    [0x9F54AE, 0x63366C],
    [0x5391E1, 0x504B90],
    [0xAC855C, 0x68533E],
    [0x208A46, 0x1D6045],
    [0xB13937, 0x632737],
    [0x45403B, 0x21201F],
];

pub(crate) fn illuminated_dye_color(name: &str) -> Option<u32> {
    let index = COLORS
        .iter()
        .position(|dye| dye.eq_ignore_ascii_case(name))?;
    Some(ELECTRODES[index][0] as u32)
}

#[derive(Default)]
struct BodyVisual {
    shown: Option<(Nixie, String)>,
    display: crate::display_model::ModelDisplay,
}

impl BodyVisual {
    fn show(&mut self, world: World<'_>, pos: Pos, nixie: Nixie, digits: &str) {
        if self
            .shown
            .as_ref()
            .is_some_and(|(n, s)| *n == nixie && s == digits)
        {
            return;
        }
        let [bright, dark] = ELECTRODES[nixie.color];
        let ceiling = nixie.face == 3;
        let glyphs: Vec<Value> = digits
            .chars()
            .take(2)
            .enumerate()
            .filter_map(|(i, c)| {
                if c.is_whitespace() || c.is_control() {
                    return None;
                }
                let x = if (i == 0) ^ ceiling {
                    -0.25f32
                } else {
                    0.25f32
                };
                Some(
                    fastnbt::nbt!({"text":c.to_string(),"x":x,"y":0.0f32,"z":0.0f32,
                "scale":0.05f32,"height":if ceiling {5.0f32} else {3.0f32},
                "roll":if ceiling {180.0f32} else {0.0f32},"bright":bright,"dark":dark}),
                )
            })
            .collect();
        let model = "create:moddedmc/parts/nixie/body";
        let stack = fastnbt::nbt!({"id":"minecraft:paper","count":1i32,"components":{
            "minecraft:item_model": model,
            "minecraft:custom_data": {"moddedmc:display_light_exterior":1i8,"moddedmc:display_glyphs":Value::List(glyphs)}
        }});
        if let Ok(stack) = fastnbt::to_bytes(&stack) {
            // The cache key includes the glyph content, not only the body model.
            self.display.show_stack(
                world,
                &format!("{model}:{}:{}:{digits}", nixie.color, nixie.face),
                &stack,
                &ItemDisplay {
                    position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                    rotation: nixie.signal_rotation(),
                    scale: 1.0,
                    context: 0,
                    interpolation: 0,
                },
            );
            if self.display.entity_id().is_some() {
                self.shown = Some((nixie, digits.to_owned()));
            }
        }
    }
    fn clear(&mut self, world: World<'_>) {
        self.display.clear(world);
    }
}

#[derive(Clone, Copy, Debug)]
struct SignalOverride {
    source: Option<Pos>,
    aspect: SignalAspect,
    expires: u64,
}

impl SignalOverride {
    fn new(source: Option<Pos>, aspect: SignalAspect, time: u64) -> Self {
        Self {
            source,
            aspect,
            expires: time.saturating_add(if source.is_some() { 43 } else { 103 }),
        }
    }
    fn live(self, time: u64) -> bool {
        time < self.expires
    }
}

#[derive(Default)]
struct SignalVisual {
    shown: Option<(Nixie, Option<&'static str>)>,
    panel: crate::display_model::ModelDisplay,
    lamp: crate::display_model::ModelDisplay,
}

fn lamp(aspect: SignalAspect, time: u64) -> Option<&'static str> {
    match aspect {
        SignalAspect::Red => Some("red"),
        SignalAspect::Green => Some("white"),
        SignalAspect::Yellow => Some("yellow"),
        SignalAspect::Invalid if time % 40 < 3 => Some("red"),
        SignalAspect::Invalid => None,
    }
}

impl SignalVisual {
    fn show(&mut self, world: World<'_>, pos: Pos, nixie: Nixie, aspect: SignalAspect, time: u64) {
        let lamp = lamp(aspect, time);
        if self.shown == Some((nixie, lamp)) {
            return;
        }
        let origin = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let rotation = nixie.signal_rotation();
        let base = ItemDisplay {
            position: origin,
            rotation,
            scale: 1.0,
            context: 0,
            interpolation: 0,
        };
        self.panel
            .show(world, "create:moddedmc/parts/nixie/signal_panel", &base);
        if let Some(color) = lamp {
            let first = color == "red";
            let invert = matches!(nixie.face, 2 | 3);
            let x = if first == invert { 0.25 } else { -0.25 };
            let offset = crate::steam_engine::rotate_vector(rotation, [x, -0.5 / 16.0, 0.0]);
            let horizontal = matches!(nixie.face, 1 | 2);
            let axis = if first ^ horizontal { "x" } else { "y" };
            self.lamp.show(
                world,
                &format!("create:moddedmc/parts/nixie/signal_{color}_{axis}"),
                &ItemDisplay {
                    position: std::array::from_fn(|i| origin[i] + f64::from(offset[i])),
                    ..base
                },
            );
        } else {
            self.lamp.clear(world);
        }
        self.shown = (self.panel.entity_id().is_some()
            && (lamp.is_none() || self.lamp.entity_id().is_some()))
        .then_some((nixie, lamp));
    }
    fn clear(&mut self, world: World<'_>) {
        self.panel.clear(world);
        self.lamp.clear(world);
    }
}

impl Active {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if !states.nixies.contains_key(&event.state) && !states.nixies.contains_key(&event.previous)
        {
            return;
        }
        if event.reason == content::UNLOADED || !states.nixies.contains_key(&event.state) {
            self.pending.remove(&event.position);
            self.overrides.remove(&event.position);
            self.local.remove(&event.position);
            if let Some(mut visual) = self.visuals.remove(&event.position) {
                visual.clear(world);
            }
            if let Some(mut body) = self.bodies.remove(&event.position) {
                body.clear(world);
            }
        } else if states.nixies.contains_key(&event.state) {
            self.pending.insert(event.position);
        }
    }
    pub(crate) fn refresh(
        &mut self,
        pos: Pos,
        source: Option<Pos>,
        aspect: SignalAspect,
        time: u64,
    ) {
        self.overrides
            .insert(pos, SignalOverride::new(source, aspect, time));
        self.pending.insert(pos);
    }
    pub(crate) fn overridden(&self, pos: Pos) -> Option<SignalAspect> {
        self.overrides.get(&pos).map(|signal| signal.aspect)
    }
    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        signals: &crate::trains::signal::SignalUpdates,
        time: u64,
    ) {
        let Some(content) = CONTENT.get().copied() else {
            return;
        };
        // Only existing signal receivers need ticking. Ordinary text and analogue
        // tubes remain event-driven rather than scanning every registered tube.
        self.pending.extend(self.overrides.keys().copied());
        self.pending.extend(self.local.iter().copied());
        for pos in self.pending.drain() {
            let Some(&n) = states.nixies.get(&read(world, pos)) else {
                self.overrides.remove(&pos);
                self.local.remove(&pos);
                if let Some(mut visual) = self.visuals.remove(&pos) {
                    visual.clear(world);
                }
                if let Some(mut body) = self.bodies.remove(&pos) {
                    body.clear(world);
                }
                continue;
            };
            let mut aspect = None;
            if let Some(signal) = self.overrides.get_mut(&pos) {
                if signal.live(time) {
                    if let Some(source) = signal.source
                        && crate::trains::signal::has_state(content, read(world, source))
                    {
                        signal.aspect = signals.aspect_at(source);
                    }
                    aspect = Some(signal.aspect);
                } else {
                    self.overrides.remove(&pos);
                }
            }
            let support = n.support(pos);
            if aspect.is_none() && crate::trains::signal::has_state(content, read(world, support)) {
                self.local.insert(pos);
                aspect = Some(signals.aspect_at(support));
            } else {
                self.local.remove(&pos);
            }
            if let Some(aspect) = aspect {
                self.bodies.entry(pos).or_default().show(world, pos, n, "");
                self.visuals
                    .entry(pos)
                    .or_default()
                    .show(world, pos, n, aspect, time);
                continue;
            }
            if let Some(mut visual) = self.visuals.remove(&pos) {
                visual.clear(world);
            }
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
            self.bodies
                .entry(pos)
                .or_default()
                .show(world, pos, n, &data.digits());
        }
    }
}

pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    states: &StateIds,
    nixie: Nixie,
    active: &mut Active,
) -> BlockUseResult {
    if context.sneaking || !context.player.is_some_and(|p| p.may_build()) {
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
            active.pending.insert(pos);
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
            if data.save(world, pos) {
                active.pending.insert(pos);
                success = true;
            }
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
    fn signal_lifetimes_and_invalid_flash_are_exact() {
        let pos = Pos { x: 0, y: 0, z: 0 };
        let direct = SignalOverride::new(Some(pos), SignalAspect::Green, 100);
        assert!(direct.live(142));
        assert!(!direct.live(143));
        let relay = SignalOverride::new(None, SignalAspect::Yellow, 100);
        assert!(relay.live(202));
        assert!(!relay.live(203));
        assert_eq!(lamp(SignalAspect::Invalid, 42), Some("red"));
        assert_eq!(lamp(SignalAspect::Invalid, 43), None);
        assert_eq!(lamp(SignalAspect::Green, 43), Some("white"));
        assert_eq!(lamp(SignalAspect::Yellow, 43), Some("yellow"));
    }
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
        assert_eq!(n.shape()[0].min, [5, 0, 1]);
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
