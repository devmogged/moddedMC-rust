//! Create 6.0.10 flap display board: small-cog drive, rectangular rows and line data.
mod readout;

use crate::{
    CONTENT, DIRECTIONS, KineticData, Kinetics, StateIds,
    belt_tunnel::{read, shift},
    filtering::Compound,
    kinetics::Kind,
    processing_recipes::item_id,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock},
};
use std::collections::{HashMap, HashSet};
pub(crate) const ID: &str = "create:display_board";
const MAX_ROW: usize = 1000;
const MAX_DIM: i32 = 32;
const MIN_SPEED: f32 = 20.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Board {
    facing: u8,
    up: bool,
    down: bool,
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
impl Board {
    fn all() -> impl Iterator<Item = Self> {
        (2..6).flat_map(|facing| {
            (0..8).map(move |bits| Self {
                facing,
                up: bits & 1 != 0,
                down: bits & 2 != 0,
                wet: bits & 4 != 0,
            })
        })
    }
    fn props(self) -> String {
        format!(
            "down={},facing={},up={},waterlogged={}",
            self.down, DIRECTIONS[self.facing as usize], self.up, self.wet
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.props()))
    }
    fn shape(self) -> ShapeBox {
        if self.facing < 4 {
            ShapeBox {
                min: [0, 0, 3],
                max: [16, 16, 13],
            }
        } else {
            ShapeBox {
                min: [3, 0, 0],
                max: [13, 16, 16],
            }
        }
    }
    fn yaw(self) -> i16 {
        [0, 180, 270, 90][(self.facing - 2) as usize]
    }
    fn left(self) -> u8 {
        clockwise(self.facing)
    }
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Board::all()
        .map(|s| {
            (
                s,
                s.props(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", s.wet),
                s.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(s, properties, physical, shape)| State {
            properties,
            physical,
            model: "create:block/display_board/block",
            rotating_model: "",
            x: 0,
            y: s.yaw(),
            orientation: [0., 0., 0., 1.],
            shape: std::slice::from_ref(shape),
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Display Board",
            entity: "create:flap_display",
            item_model: "create:item/display_board",
            states: &states,
        },
        Some(crate::placed_state),
    )
}
pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for s in Board::all() {
        states.add(content, ID, &s.props(), Some(Kind::DisplayBoard(s.facing)));
        if let Some(id) = s.id(content) {
            states.display_boards.insert(id, s);
        }
    }
}
fn at(world: World<'_>, states: &StateIds, pos: Pos) -> Option<Board> {
    states.display_boards.get(&read(world, pos)).copied()
}
pub(crate) fn place(args: Placement<'_>, states: &StateIds) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    let facing = if !args.sneak {
        at(args.world, states, shift(args.position, args.face)).map(|s| s.facing)
    } else {
        None
    }
    .unwrap_or_else(|| crate::nearest_looking_direction(args.yaw, 0.) ^ 1);
    Board {
        facing,
        up: false,
        down: false,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    }
    .id(*CONTENT.get()?)
}
fn same_row(world: World<'_>, states: &StateIds, pos: Pos, facing: u8) -> bool {
    at(world, states, pos).is_some_and(|s| s.facing == facing)
}
fn row(world: World<'_>, states: &StateIds, pos: Pos, board: Board) -> Option<Vec<Pos>> {
    let left = board.left();
    let mut start = pos;
    for _ in 0..MAX_ROW {
        let next = shift(start, left);
        if read(world, next) == content::UNLOADED_STATE {
            return None;
        }
        if !same_row(world, states, next, board.facing) {
            break;
        }
        start = next;
    }
    let mut result = Vec::new();
    let mut pos = start;
    for _ in 0..MAX_ROW {
        if read(world, pos) == content::UNLOADED_STATE {
            return None;
        }
        if !same_row(world, states, pos, board.facing) {
            return Some(result);
        }
        result.push(pos);
        pos = shift(pos, left ^ 1);
    }
    None
}
fn row_connects(
    world: World<'_>,
    states: &StateIds,
    positions: &[Pos],
    board: Board,
    dir: u8,
) -> bool {
    if positions.is_empty() {
        return false;
    }
    let start = shift(positions[0], dir);
    let end = shift(*positions.last().unwrap(), dir);
    !same_row(world, states, shift(start, board.left()), board.facing)
        && !same_row(world, states, shift(end, board.left() ^ 1), board.facing)
        && positions
            .iter()
            .all(|&pos| same_row(world, states, shift(pos, dir), board.facing))
}
pub(crate) fn controller(world: World<'_>, states: &StateIds, mut pos: Pos) -> Option<Pos> {
    let facing = at(world, states, pos)?.facing;
    for _ in 0..64 {
        let s = at(world, states, pos).filter(|s| s.facing == facing)?;
        if s.up {
            pos = shift(pos, 1);
            continue;
        }
        let left = shift(pos, s.left());
        if at(world, states, left) == Some(s) {
            pos = left;
            continue;
        }
        return Some(pos);
    }
    None
}
fn dimensions(world: World<'_>, states: &StateIds, pos: Pos, board: Board) -> (i32, i32) {
    let mut width = 1;
    let mut cursor = pos;
    for _ in 1..MAX_DIM {
        cursor = shift(cursor, board.left() ^ 1);
        if at(world, states, cursor) != Some(board) {
            break;
        }
        width += 1;
    }
    let mut height = 1;
    cursor = pos;
    for _ in 1..MAX_DIM {
        if !at(world, states, cursor).is_some_and(|s| s.down) {
            break;
        }
        cursor = shift(cursor, 0);
        height += 1;
    }
    (width, height)
}
fn int(fields: &Compound, key: &str, default: i32) -> i32 {
    match fields.get(key) {
        Some(Value::Int(v)) => *v,
        _ => default,
    }
}
fn flag(fields: &Compound, key: &str) -> bool {
    matches!(fields.get(key), Some(Value::Byte(1)))
}
fn marker(fields: &mut Compound, key: &str, value: bool) {
    if value {
        fields.insert(key.into(), Value::Byte(1));
    } else {
        fields.remove(key);
    }
}
fn max_chars(width: i32) -> i32 {
    (width * 16 - 2) * 2 / 7
}
fn line_data(width: i32, text: Option<&str>) -> Value {
    let mut section = HashMap::from([
        ("Width".into(), Value::Float((max_chars(width) * 7) as f32)),
        ("Cycle".into(), Value::String("alphabet".into())),
    ]);
    if let Some(text) = text {
        section.insert("Text".into(), Value::String(text.into()));
    }
    Value::Compound(HashMap::from([
        ("Key".into(), Value::String("Default".into())),
        (
            "Sections".into(),
            Value::List(vec![Value::Compound(section)]),
        ),
    ]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SingleLayout {
    Default,
    Instant,
    Number,
    Progress,
}

pub(crate) struct LinkedLine<'a> {
    pub source: Pos,
    pub value: &'a str,
    pub label: &'a str,
    pub layout: SingleLayout,
}

fn single_line_data(width: i32, line: &LinkedLine<'_>) -> Value {
    let (key, cycle) = match line.layout {
        SingleLayout::Default => ("Default", "alphabet"),
        SingleLayout::Instant => ("Instant", "instant"),
        SingleLayout::Number => ("Number", "numeric"),
        SingleLayout::Progress => ("Progress", "pixel"),
    };
    let max_chars = max_chars(width);
    let mut sections = Vec::with_capacity(2);
    let section = |chars: i32, cycle: &str, text: &str, wide: bool| {
        let mut fields = HashMap::from([
            ("Width".into(), Value::Float((chars * 7) as f32)),
            ("Cycle".into(), Value::String(cycle.into())),
            ("Text".into(), Value::String(text.into())),
        ]);
        if wide {
            fields.insert("Wide".into(), Value::Byte(1));
        }
        Value::Compound(fields)
    };
    let label_chars = line.label.encode_utf16().count() as i32;
    let label_width = if label_chars == 0 {
        0
    } else {
        (label_chars + 1).min(max_chars)
    };
    if label_width > 0 {
        let text = serde_json::Value::String(format!("{} ", line.label)).to_string();
        sections.push(section(label_width, "alphabet", &text, false));
    }
    if label_width < max_chars {
        sections.push(section(
            max_chars - label_width,
            cycle,
            line.value,
            line.layout == SingleLayout::Progress,
        ));
    }
    let key = if label_chars == 0 {
        key.to_owned()
    } else {
        format!("{label_chars}_Labeled_{key}")
    };
    Value::Compound(HashMap::from([
        ("Key".into(), Value::String(key)),
        ("Sections".into(), Value::List(sections)),
    ]))
}
fn boiler_line_data(width: i32, row: usize, text: &str) -> Value {
    let label = ["Size", "Water", "Heat"][row - 1];
    let label_text = serde_json::Value::String(format!("{label:>5}")).to_string();
    let label_width = 5.0 * 7.0;
    let bar_width = (((width * 16 - 6) * 2 / 7) * 7) as f32 - label_width;
    let label = Value::Compound(HashMap::from([
        ("Width".into(), Value::Float(label_width)),
        ("Cycle".into(), Value::String("alphabet".into())),
        ("Gap".into(), Value::Byte(1)),
        ("Text".into(), Value::String(label_text)),
    ]));
    let bar = Value::Compound(HashMap::from([
        ("Width".into(), Value::Float(bar_width)),
        ("Cycle".into(), Value::String("pixel".into())),
        ("Wide".into(), Value::Byte(1)),
        ("Text".into(), Value::String(text.into())),
    ]));
    Value::Compound(HashMap::from([
        ("Key".into(), Value::String("Boiler".into())),
        ("Sections".into(), Value::List(vec![label, bar])),
    ]))
}
fn is_indexed(key: &str, prefix: &str) -> bool {
    key.strip_prefix(prefix)
        .and_then(|n| n.parse::<i32>().ok())
        .is_some()
}
fn board_field(key: &str) -> bool {
    matches!(
        key,
        "Controller" | "XSize" | "YSize" | "moddedmc:Running" | "DisplayLink"
    ) || ["Display", "CustomLine", "GlowingLine", "Dye"]
        .iter()
        .any(|p| is_indexed(key, p))
}
pub(crate) fn load_kinetics(bytes: &[u8]) -> Option<KineticData> {
    let mut fields = fastnbt::from_bytes::<Compound>(bytes).ok()?;
    fields.retain(|key, _| !board_field(key));
    fastnbt::from_bytes(&fastnbt::to_bytes(&fields).ok()?).ok()
}
pub(crate) fn save_kinetics(world: World<'_>, pos: Pos, kinetic: &KineticData) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(old) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(kinetic) else {
        return false;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&bytes) else {
        return false;
    };
    fields.extend(
        old.into_iter()
            .filter(|(k, _)| board_field(k) || matches!(k.as_str(), "id" | "x" | "y" | "z")),
    );
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
}
fn update_data(world: World<'_>, pos: Pos, update: impl FnOnce(&mut Compound) -> bool) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return false;
    };
    if !update(&mut fields) {
        return true;
    }
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
}
fn reconcile_data(world: World<'_>, states: &StateIds, pos: Pos, running: bool) -> Option<Board> {
    let s = at(world, states, pos)?;
    let is_controller = !s.up && at(world, states, shift(pos, s.left())) != Some(s);
    let (width, height) = if is_controller {
        dimensions(world, states, pos, s)
    } else {
        (1, 1)
    };
    update_data(world, pos, |fields| {
        let changed = flag(fields, "Controller") != is_controller
            || int(fields, "XSize", 0) != width
            || int(fields, "YSize", 0) != height;
        let changed_speed = flag(fields, "moddedmc:Running") != running;
        if changed {
            fields.insert("Controller".into(), Value::Byte(i8::from(is_controller)));
            fields.insert("XSize".into(), Value::Int(width));
            fields.insert("YSize".into(), Value::Int(height));
            fields.retain(|key, _| !is_indexed(key, "Display") && !is_indexed(key, "CustomLine"));
            for i in 0..height * 2 {
                fields.insert(format!("Display{i}"), line_data(width, None));
            }
            fields.retain(|key, _| {
                ["Dye", "GlowingLine"].iter().all(|p| {
                    key.strip_prefix(p)
                        .and_then(|s| s.parse::<i32>().ok())
                        .is_none_or(|i| i < height * 2)
                })
            });
        }
        if changed_speed {
            marker(fields, "moddedmc:Running", running);
        }
        changed || changed_speed
    });
    is_controller.then_some(s)
}
#[derive(Default)]
pub(crate) struct Active {
    boards: HashSet<Pos>,
    pending: HashSet<Pos>,
    readouts: HashMap<Pos, readout::BoardReadout>,
}
impl Active {
    pub(crate) fn event(&mut self, states: &StateIds, event: &ContentEvent) {
        let old = states.display_boards.get(&event.previous);
        let current = states.display_boards.get(&event.state);
        if old.is_none() && current.is_none() {
            return;
        }
        if event.reason == content::UNLOADED || current.is_none() {
            self.boards.remove(&event.position);
        } else {
            self.boards.insert(event.position);
        }
        self.pending.insert(event.position);
        for dir in 0..6 {
            self.pending.insert(shift(event.position, dir));
        }
    }
    fn reconcile(&mut self, world: World<'_>, states: &StateIds) {
        let Some(content) = CONTENT.get().copied() else {
            return;
        };
        let mut visited = HashSet::new();
        let pending: Vec<_> = self.pending.drain().collect();
        for pos in pending {
            let Some(s) = at(world, states, pos) else {
                continue;
            };
            if visited.contains(&pos) {
                continue;
            }
            let Some(positions) = row(world, states, pos, s) else {
                continue;
            };
            let up = row_connects(world, states, &positions, s, 1);
            let down = row_connects(world, states, &positions, s, 0);
            for pos in positions {
                visited.insert(pos);
                let Some(current) = at(world, states, pos) else {
                    continue;
                };
                let next = Board {
                    up,
                    down,
                    ..current
                };
                if current != next
                    && let Some(state) = next.id(content)
                {
                    world.write(&[BlockUpdate {
                        position: pos,
                        state,
                        flags: content::UPDATE_ALL,
                    }]);
                }
            }
        }
    }
}
pub(crate) fn tick(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, time: u64) {
    let dirty = !kinetics.display_boards.pending.is_empty();
    kinetics.display_boards.reconcile(world, states);
    if !dirty && !time.is_multiple_of(10) {
        return;
    }
    let active = &mut kinetics.display_boards;
    active.readouts.retain(|&pos, readout| {
        if active.boards.contains(&pos) {
            return true;
        }
        readout.clear(world);
        false
    });
    let positions: Vec<_> = active.boards.iter().copied().collect();
    for pos in positions {
        let running = kinetics
            .get(pos)
            .is_some_and(|be| be.get_speed().abs() >= MIN_SPEED);
        if let Some(board) = reconcile_data(world, states, pos, running) {
            kinetics
                .display_boards
                .readouts
                .entry(pos)
                .or_default()
                .sync(world, pos, board);
        } else if let Some(mut readout) = kinetics.display_boards.readouts.remove(&pos) {
            readout.clear(world);
        }
    }
}
// Java BlockPos.asLong: 26 signed X bits, 26 signed Z bits, 12 signed Y bits.
fn packed_position(pos: Pos) -> i64 {
    ((i64::from(pos.x) & 0x3ff_ffff) << 38)
        | ((i64::from(pos.z) & 0x3ff_ffff) << 12)
        | (i64::from(pos.y) & 0xfff)
}

fn unpacked_position(packed: i64) -> Pos {
    Pos {
        x: (packed >> 38) as i32,
        y: (packed << 52 >> 52) as i32,
        z: (packed << 26 >> 38) as i32,
    }
}

fn reserve(fields: &mut Compound, line: i32, source: Pos) -> bool {
    if line == 0 {
        return false;
    }
    let reservations = fields
        .entry("DisplayLink".into())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    if !matches!(reservations, Value::Compound(_)) {
        *reservations = Value::Compound(HashMap::new());
    }
    let Value::Compound(reservations) = reservations else {
        unreachable!()
    };
    let key = format!("Line{line}");
    let value = Value::Long(packed_position(source));
    if reservations.get(&key) == Some(&value) {
        return false;
    }
    reservations.insert(key, value);
    true
}

/// Return (reserved by another link, modified). An unloaded position is unknown,
/// not evidence that its link was removed. Keep its reservation until loaded.
fn reservation(
    fields: &mut Compound,
    line: i32,
    source: Pos,
    exists: impl FnOnce(Pos) -> bool,
) -> (bool, bool) {
    let Some(Value::Compound(reservations)) = fields.get_mut("DisplayLink") else {
        return (false, false);
    };
    let key = format!("Line{line}");
    let Some(Value::Long(packed)) = reservations.get(&key) else {
        return (false, false);
    };
    let owner = unpacked_position(*packed);
    if owner != source && exists(owner) {
        return (true, false);
    }
    reservations.remove(&key);
    if reservations.is_empty() {
        fields.remove("DisplayLink");
    }
    (false, true)
}

enum LineContent<'a> {
    Manual(Option<&'a str>),
    Link(LinkedLine<'a>),
}

fn update_line(world: World<'_>, pos: Pos, line: i32, content: LineContent<'_>) -> bool {
    update_data(world, pos, |fields| {
        let width = int(fields, "XSize", 1).clamp(1, MAX_DIM);
        let height = int(fields, "YSize", 1).clamp(1, MAX_DIM);
        if !flag(fields, "Controller")
            || !flag(fields, "moddedmc:Running")
            || !(0..height * 2).contains(&line)
        {
            return false;
        }
        let (value, changed, manual) = match content {
            LineContent::Manual(text) => (line_data(width, text), false, Some(text.is_some())),
            LineContent::Link(ref input) => (
                single_line_data(width, input),
                reserve(fields, line, input.source),
                None,
            ),
        };
        let key = format!("Display{line}");
        if fields.get(&key) == Some(&value)
            && manual.is_none_or(|enabled| flag(fields, &format!("CustomLine{line}")) == enabled)
        {
            return changed;
        }
        fields.insert(key, value);
        if let Some(enabled) = manual {
            marker(fields, &format!("CustomLine{line}"), enabled);
        }
        true
    })
}
fn import_clipboard(world: World<'_>, pos: Pos, start: i32, item: &Value) -> bool {
    update_data(world, pos, |fields| {
        let width = int(fields, "XSize", 1).clamp(1, MAX_DIM);
        let height = int(fields, "YSize", 1).clamp(1, MAX_DIM);
        if !flag(fields, "Controller")
            || !flag(fields, "moddedmc:Running")
            || !(0..height * 2).contains(&start)
        {
            return false;
        }
        let mut changed = false;
        for (offset, text) in crate::clipboard::display_lines(item, (height * 2 - start) as usize)
            .into_iter()
            .enumerate()
        {
            let line = start + offset as i32;
            let key = format!("Display{line}");
            let marker_key = format!("CustomLine{line}");
            let value = line_data(width, Some(&text));
            if fields.get(&key) != Some(&value) || !flag(fields, &marker_key) {
                fields.insert(key, value);
                marker(fields, &marker_key, true);
                changed = true;
            }
        }
        changed
    })
}
pub(crate) fn display_from_link(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    line: i32,
    input: LinkedLine<'_>,
) {
    if let Some(pos) = controller(world, states, pos) {
        update_line(world, pos, line, LineContent::Link(input));
    }
}
pub(crate) enum ListLayout<'a> {
    Plain,
    Boiler,
    Values(&'a crate::display_value_list::ValueList),
}

pub(crate) fn display_list_from_link(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    start: i32,
    rows: &[String],
    source: Pos,
    layout: ListLayout<'_>,
) {
    let Some(pos) = controller(world, states, pos) else {
        return;
    };
    update_data(world, pos, |fields| {
        let width = int(fields, "XSize", 1).clamp(1, MAX_DIM);
        let height = int(fields, "YSize", 1).clamp(1, MAX_DIM);
        if !flag(fields, "Controller")
            || !flag(fields, "moddedmc:Running")
            || !(0..height * 2).contains(&start)
        {
            return false;
        }
        let value_rows = match layout {
            ListLayout::Values(list) => Some(list.board_rows(width)),
            _ => None,
        };
        let mut changed = reserve(fields, start, source);
        for line in start..height * 2 {
            if line != start {
                let (reserved, removed) = reservation(fields, line, source, |owner| {
                    let state = read(world, owner);
                    state == content::UNLOADED_STATE || states.display_links.contains_key(&state)
                });
                changed |= removed;
                if reserved || flag(fields, &format!("CustomLine{line}")) {
                    break;
                }
            }
            let key = format!("Display{line}");
            let row = (line - start) as usize;
            let text = rows.get(row).map(String::as_str);
            let value = if let Some(rows) = &value_rows {
                rows.get(row)
                    .cloned()
                    .unwrap_or_else(|| line_data(width, None))
            } else if matches!(layout, ListLayout::Boiler) && (1..=3).contains(&row) {
                text.map_or_else(
                    || line_data(width, None),
                    |text| boiler_line_data(width, row, text),
                )
            } else {
                line_data(width, text)
            };
            if fields.get(&key) != Some(&value) {
                fields.insert(key, value);
                changed = true;
            }
        }
        changed
    });
}
pub(crate) fn target_lines(world: World<'_>, states: &StateIds, pos: Pos) -> Option<i32> {
    let pos = controller(world, states, pos)?;
    let fields = fastnbt::from_bytes::<Compound>(&world.entity(pos)?).ok()?;
    flag(&fields, "Controller").then(|| int(&fields, "YSize", 1).clamp(1, MAX_DIM) * 2)
}
pub(crate) fn target_width(world: World<'_>, states: &StateIds, pos: Pos) -> Option<usize> {
    let pos = controller(world, states, pos)?;
    let fields = fastnbt::from_bytes::<Compound>(&world.entity(pos)?).ok()?;
    flag(&fields, "Controller")
        .then(|| max_chars(int(&fields, "XSize", 1).clamp(1, MAX_DIM)) as usize)
}
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let states = crate::states()?;
    states.display_boards.get(&ctx.state)?;
    if ctx.sneaking || !ctx.player.is_some_and(|p| p.may_build()) {
        return None;
    }
    let Some(pos) = controller(ctx.world, states, ctx.position) else {
        return Some(BlockUseResult::Fail);
    };
    let item = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok());
    let id = item
        .as_ref()
        .and_then(item_id)
        .filter(|id| *id != "minecraft:air");
    let Some(fields) = ctx
        .world
        .entity(pos)
        .and_then(|b| fastnbt::from_bytes::<Compound>(&b).ok())
    else {
        return Some(BlockUseResult::Fail);
    };
    let height = int(&fields, "YSize", 1).clamp(1, MAX_DIM);
    let hit_y = f64::from(ctx.position.y) + f64::from(ctx.hit[1])
        - f64::from(crate::kinetics::FACES[ctx.face.min(5) as usize][1]) * 0.125;
    let line = (2.0 * (f64::from(pos.y) - hit_y + 1.0)).floor() as i32;
    if !(0..height * 2).contains(&line) {
        return None;
    }
    let dye = id
        .and_then(|s| s.strip_prefix("minecraft:")?.strip_suffix("_dye"))
        .filter(|s| {
            [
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
            ]
            .contains(s)
        });
    let changed = if let Some(dye) = dye {
        update_data(ctx.world, pos, |fields| {
            let key = format!("Dye{line}");
            if dye == "white" {
                fields.remove(&key).is_some()
            } else {
                fields.insert(key, Value::String(dye.to_ascii_uppercase()));
                true
            }
        })
    } else if id == Some("minecraft:glow_ink_sac") {
        update_data(ctx.world, pos, |fields| {
            marker(fields, &format!("GlowingLine{line}"), true);
            true
        })
    } else {
        if !flag(&fields, "moddedmc:Running") {
            return None;
        }
        if id == Some(crate::clipboard::ID) {
            return Some(if import_clipboard(ctx.world, pos, line, item.as_ref()?) {
                BlockUseResult::Success
            } else {
                BlockUseResult::Fail
            });
        }
        let text = match id {
            None => None,
            Some("minecraft:name_tag") => Some(crate::nixie_tube::name_component(item.as_ref()?)?),
            _ => return None,
        };
        update_line(ctx.world, pos, line, LineContent::Manual(text.as_deref()))
    };
    Some(if changed {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labeled_layout_uses_remaining_width_and_wide_progress_flaps() {
        let input = LinkedLine {
            source: Pos { x: 0, y: 0, z: 0 },
            value: "\"7\"",
            label: "P",
            layout: SingleLayout::Number,
        };
        let Value::Compound(data) = single_line_data(2, &input) else {
            panic!()
        };
        assert_eq!(data["Key"], Value::String("1_Labeled_Number".into()));
        let Value::List(sections) = &data["Sections"] else {
            panic!()
        };
        let Value::Compound(label) = &sections[0] else {
            panic!()
        };
        let Value::Compound(value) = &sections[1] else {
            panic!()
        };
        assert_eq!(label["Width"], Value::Float(14.0));
        assert_eq!(value["Width"], Value::Float(42.0));
        assert_eq!(value["Cycle"], Value::String("numeric".into()));
        let progress = LinkedLine {
            layout: SingleLayout::Progress,
            ..input
        };
        let Value::Compound(data) = single_line_data(2, &progress) else {
            panic!()
        };
        let Value::List(sections) = &data["Sections"] else {
            panic!()
        };
        let Value::Compound(value) = &sections[1] else {
            panic!()
        };
        assert_eq!(value["Wide"], Value::Byte(1));
        assert_eq!(value["Cycle"], Value::String("pixel".into()));
        let long = LinkedLine {
            label: "LongLabel",
            ..progress
        };
        let Value::Compound(data) = single_line_data(1, &long) else {
            panic!()
        };
        let Value::List(sections) = &data["Sections"] else {
            panic!()
        };
        assert_eq!(sections.len(), 1);
    }
    #[test]
    fn release_states_and_line_width() {
        assert_eq!(
            Board::all().map(Board::props).collect::<HashSet<_>>().len(),
            32
        );
        assert_eq!(max_chars(1), 4);
        assert_eq!(max_chars(2), 8);
        assert_eq!(max_chars(32), 145);
        assert!(board_field("Display31"));
        assert!(board_field("DisplayLink"));
        assert!(!board_field("Speed"));
    }

    #[test]
    fn target_reservations_survive_serialization_and_lazy_owner_cleanup() {
        let owner = Pos {
            x: -123,
            y: -64,
            z: 321,
        };
        let other = Pos {
            x: 20,
            y: 100,
            z: -20,
        };
        assert_eq!(unpacked_position(packed_position(owner)), owner);
        assert_eq!(unpacked_position(packed_position(other)), other);
        let mut fields = Compound::new();
        assert!(!reserve(&mut fields, 0, owner));
        assert!(reserve(&mut fields, 2, owner));
        assert!(!reserve(&mut fields, 2, owner));
        let mut fields: Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        assert_eq!(
            reservation(&mut fields, 2, other, |pos| pos == owner),
            (true, false)
        );
        assert_eq!(reservation(&mut fields, 2, other, |_| false), (false, true));
        assert!(!fields.contains_key("DisplayLink"));
        assert!(reserve(&mut fields, 3, owner));
        assert_eq!(
            reservation(&mut fields, 3, owner, |_| panic!("same owner")),
            (false, true)
        );
    }
}
