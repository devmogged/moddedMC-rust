//! Create 6.0.10 Display Link: target selection, source configuration and refresh.
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{
    CONTENT, DIRECTIONS, StateIds,
    belt_tunnel::{read, shift},
    filtering::Compound,
};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry, abi,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    services::create_display_sources as external_display_sources,
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "create:display_link";
const RANGE: i64 = 64;
const PREFIX: &str = "create:display_link/";
const REFRESH: u64 = 100;

#[derive(Clone, Copy)]
struct ExternalSource {
    block_id: &'static str,
    source_id: &'static str,
    mode: i32,
    label: &'static str,
    flags: u32,
    read: external_display_sources::Read,
}

static EXTERNAL_SOURCES: LazyLock<Mutex<Vec<ExternalSource>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));
static EXTERNAL_SOURCE_TABLE: external_display_sources::Table = external_display_sources::Table {
    size: std::mem::size_of::<external_display_sources::Table>(),
    register: register_external_source,
};

fn valid_external_flags(flags: u32) -> bool {
    use external_display_sources::{ALLOW_LABEL, MULTI_LINE, NUMERIC_LAYOUT, PROGRESS_LAYOUT};
    let layout = flags & (NUMERIC_LAYOUT | PROGRESS_LAYOUT);
    flags & !(ALLOW_LABEL | MULTI_LINE | NUMERIC_LAYOUT | PROGRESS_LAYOUT) == 0
        && layout != NUMERIC_LAYOUT | PROGRESS_LAYOUT
        && (layout == 0 || flags & MULTI_LINE == 0)
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services =
        moddedmc_api::services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: EXTERNAL_SOURCE_TABLE is immutable and has process lifetime.
    unsafe {
        services.publish(
            registry,
            external_display_sources::NAME,
            external_display_sources::VERSION,
            (&raw const EXTERNAL_SOURCE_TABLE).cast(),
        )
    }
}

pub(crate) fn valid_resource_id(value: &str) -> bool {
    let Some((namespace, path)) = value.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && namespace.len() <= 64
        && namespace.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
        })
        && !path.is_empty()
        && path.len() <= 128
        && path.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_./-".contains(&byte)
        })
}

unsafe extern "C" fn register_external_source(
    registration: abi::Reg,
    block_id: abi::Str,
    source_id: abi::Str,
    mode: i32,
    label: abi::Str,
    flags: u32,
    read: external_display_sources::Read,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if registration.is_null() || !valid_external_flags(flags) || !(0..=255).contains(&mode) {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the service table caller supplies borrowed strings valid for this call.
        let (block_id, source_id, label) =
            unsafe { (block_id.str(), source_id.str(), label.str()) };
        if !valid_resource_id(block_id)
            || !valid_resource_id(source_id)
            || block_id.split_once(':').map(|part| part.0)
                != source_id.split_once(':').map(|part| part.0)
            || label.is_empty()
            || label.len() > 128
            || label.chars().any(char::is_control)
        {
            return abi::code::INVALID_DEFINITION;
        }
        let mut sources = EXTERNAL_SOURCES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if sources.len() >= 64 {
            return abi::code::INVALID_DEFINITION;
        }
        if sources.iter().any(|entry| {
            entry.block_id == block_id && entry.source_id == source_id && entry.mode == mode
        }) {
            return abi::code::DUPLICATE_ID;
        }
        let block_id: &'static str = match sources.iter().find(|entry| entry.block_id == block_id) {
            Some(entry) => entry.block_id,
            None => Box::leak(block_id.to_owned().into_boxed_str()),
        };
        let source_id: &'static str =
            match sources.iter().find(|entry| entry.source_id == source_id) {
                Some(entry) => entry.source_id,
                None => Box::leak(source_id.to_owned().into_boxed_str()),
            };
        let label = Box::leak(label.to_owned().into_boxed_str());
        sources.push(ExternalSource {
            block_id,
            source_id,
            mode,
            label,
            flags,
            read,
        });
        abi::code::OK
    }))
    .unwrap_or(abi::code::PANICKED)
}

fn external_source(primary: &str, id: &str, mode: i32) -> Option<ExternalSource> {
    EXTERNAL_SOURCES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|entry| entry.block_id == primary && entry.source_id == id && entry.mode == mode)
        .copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) facing: u8,
    powered: bool,
}
impl Link {
    fn all() -> impl Iterator<Item = Self> {
        (0..6).flat_map(|facing| [false, true].map(move |powered| Self { facing, powered }))
    }
    fn props(self) -> String {
        format!(
            "facing={},powered={}",
            DIRECTIONS[self.facing as usize], self.powered
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.props()))
    }
    fn rotations(self) -> (i16, i16) {
        [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)][self.facing as usize]
    }
    fn shape(self) -> [ShapeBox; 2] {
        [([1, 0, 1], [15, 6, 15]), ([3, 5, 3], [13, 9, 13])].map(|(min, max)| {
            let (a, b) = match self.facing {
                0 => ([min[0], 16 - max[1], min[2]], [max[0], 16 - min[1], max[2]]),
                1 => (min, max),
                2 => ([min[0], min[2], 16 - max[1]], [max[0], max[2], 16 - min[1]]),
                3 => ([min[0], min[2], min[1]], [max[0], max[2], max[1]]),
                4 => ([16 - max[1], min[0], min[2]], [16 - min[1], max[0], max[2]]),
                _ => ([min[1], min[0], min[2]], [max[1], max[0], max[2]]),
            };
            ShapeBox { min: a, max: b }
        })
    }
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Link::all().map(|s| (s, s.props(), s.shape())).collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(s, properties, shape)| {
            let (x, y) = s.rotations();
            State {
                properties,
                physical: "minecraft:iron_chain[axis=y,waterlogged=false]",
                model: "",
                rotating_model: if s.powered {
                    "create:block/display_link/block_powered"
                } else {
                    "create:block/display_link/block"
                },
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
            id: ID,
            display_name: "Display Link",
            entity: ID,
            item_model: "create:item/display_link",
            states: &states,
        },
        Some(crate::placed_state),
    )
}
pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for s in Link::all() {
        states.add(content, ID, &s.props(), None);
        if let Some(id) = s.id(content) {
            states.display_links.insert(id, s);
        }
    }
}
fn powered(world: World<'_>, pos: Pos, facing: u8) -> bool {
    (0..6).any(|d| d != facing ^ 1 && world.signal(shift(pos, d), d) > 0)
}
pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    // The host passes the face pointing toward the clicked support.
    let facing = args.face ^ 1;
    Link {
        facing,
        powered: powered(args.world, args.position, facing),
    }
    .id(*CONTENT.get()?)
}
fn delta(a: Pos, b: Pos) -> Option<[i32; 3]> {
    Some([
        a.x.checked_sub(b.x)?,
        a.y.checked_sub(b.y)?,
        a.z.checked_sub(b.z)?,
    ])
}
fn within(offset: [i32; 3]) -> bool {
    offset != [0; 3]
        && offset.iter().all(|v| i64::from(*v).abs() < RANGE)
        && offset.iter().map(|v| i64::from(*v).pow(2)).sum::<i64>() < RANGE * RANGE
}
fn target(pos: Pos, offset: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: pos.x.checked_add(offset[0])?,
        y: pos.y.checked_add(offset[1])?,
        z: pos.z.checked_add(offset[2])?,
    })
}
#[derive(Serialize, Deserialize)]
struct Selection {
    dimension: String,
    pos: [i32; 3],
}
#[derive(Default)]
pub(crate) struct Active {
    links: HashMap<Pos, u64>,
    dirty: HashSet<Pos>,
}
type Pending = HashMap<(usize, i32, Pos), ([i32; 3], u64)>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

pub(crate) fn pre_use(ctx: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item != ID {
        return None;
    }
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return Some(UseResult::Fail);
    };
    let Some(dimension) = ctx.world.dimension_id() else {
        return Some(UseResult::Fail);
    };
    let selected = ctx
        .stack
        .data()
        .and_then(|b| serde_json::from_slice::<Selection>(&b).ok());
    if let Some(selected) = selected {
        if ctx.sneaking {
            return Some(if ctx.stack.set_data(&[]) {
                ctx.action_bar("Display Link target cleared");
                UseResult::Success
            } else {
                UseResult::Fail
            });
        }
        let Some(states) = crate::states() else {
            return Some(UseResult::Fail);
        };
        if ctx.face >= 6 {
            return Some(UseResult::Fail);
        }
        let pos = if states.replaceable.contains(&read(ctx.world, ctx.position)) {
            ctx.position
        } else {
            shift(ctx.position, ctx.face)
        };
        let [x, y, z] = selected.pos;
        let Some(offset) = delta(Pos { x, y, z }, pos).filter(|o| within(*o)) else {
            ctx.action_bar("Display Link target is too far away");
            return Some(UseResult::Fail);
        };
        if selected.dimension != dimension {
            return Some(UseResult::Fail);
        }
        if !states.replaceable.contains(&read(ctx.world, pos)) {
            return Some(UseResult::Fail);
        }
        let now = moddedmc_api::tick_count();
        let mut pending = PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|_, (_, expires)| *expires > now);
        pending.insert(
            (ctx.world.id(), player.id(), pos),
            (offset, now.saturating_add(20)),
        );
        // Placement itself is delegated to the host's usual collision and permission checks.
        return Some(UseResult::Pass);
    }
    let selection = Selection {
        dimension: dimension.into(),
        pos: [ctx.position.x, ctx.position.y, ctx.position.z],
    };
    let Ok(bytes) = serde_json::to_vec(&selection) else {
        return Some(UseResult::Fail);
    };
    Some(if ctx.stack.set_data(&bytes) {
        ctx.action_bar("Display Link target selected");
        UseResult::Success
    } else {
        UseResult::Fail
    })
}
pub(crate) fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    if !crate::states().is_some_and(|s| s.display_links.contains_key(&state)) {
        return;
    }
    let Some((offset, expires)) = PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(world.id(), player.id(), pos))
    else {
        return;
    };
    if expires <= moddedmc_api::tick_count() {
        return;
    }
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return;
    };
    fields.insert(
        "TargetOffset".into(),
        Value::IntArray(IntArray::new(offset.to_vec())),
    );
    fields.insert("TargetLine".into(), Value::Int(0));
    if let Ok(bytes) = fastnbt::to_bytes(&fields) {
        world.compare_entity(pos, &before, &bytes);
    }
}
fn offset(fields: &Compound) -> Option<[i32; 3]> {
    let Value::IntArray(a) = fields.get("TargetOffset")? else {
        return None;
    };
    let offset: [i32; 3] = (&a[..]).try_into().ok()?;
    within(offset).then_some(offset)
}
fn target_lines(world: World<'_>, states: &StateIds, pos: Pos) -> Option<i32> {
    if crate::signal_displays::target(world, pos).is_some() {
        return Some(2);
    }
    if states.nixies.contains_key(&read(world, pos)) {
        return Some(1);
    }
    crate::display_board::target_lines(world, states, pos)
        .or_else(|| sign_data(world, pos).map(|_| 4))
}

fn sign_data(world: World<'_>, pos: Pos) -> Option<Compound> {
    let fields = fastnbt::from_bytes::<Compound>(&world.block_entity(pos)?).ok()?;
    matches!(fields.get("id"), Some(Value::String(id)) if matches!(id.as_str(), "minecraft:sign" | "minecraft:hanging_sign"))
        .then_some(fields)
}

/// Only literal text is copied into signs; never transport component click actions,
/// selectors or commands to a vanilla sign that might have operator features enabled.
fn literal_component(
    value: &serde_json::Value,
    out: &mut String,
    remaining: &mut usize,
    depth: usize,
) {
    if depth > 32 || *remaining == 0 {
        return;
    }
    match value {
        serde_json::Value::String(s) => {
            for ch in s.chars() {
                let width = ch.len_utf16();
                if width > *remaining {
                    // Do not split a UTF-16 surrogate pair at the Java component limit.
                    *remaining = 0;
                    break;
                }
                out.push(ch);
                *remaining -= width;
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                literal_component(value, out, remaining, depth + 1);
            }
        }
        serde_json::Value::Object(fields) => {
            if let Some(text) = fields.get("text").and_then(serde_json::Value::as_str) {
                literal_component(
                    &serde_json::Value::String(text.into()),
                    out,
                    remaining,
                    depth + 1,
                );
            }
            if let Some(extra) = fields.get("extra") {
                literal_component(extra, out, remaining, depth + 1);
            }
        }
        _ => {}
    }
}

fn signal_text_aspect(raw: &str) -> moddedmc_api::services::create_tracks::SignalAspect {
    exact_signal_text_aspect(raw)
        .unwrap_or(moddedmc_api::services::create_tracks::SignalAspect::Invalid)
}

fn exact_signal_text_aspect(
    raw: &str,
) -> Option<moddedmc_api::services::create_tracks::SignalAspect> {
    let mut text = String::new();
    if let Ok(value) = serde_json::from_str(raw) {
        literal_component(&value, &mut text, &mut 8, 0);
    }
    crate::signal_displays::parse_exact(&text)
}

fn set_sign_line(fields: &mut Compound, line: usize, raw: &str) -> bool {
    if line >= 4 {
        return false;
    }
    let Ok(component) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    let mut text = String::new();
    // SignDisplayTarget passes getMaxTextLineWidth() to Component.getString(int),
    // which bounds the flattened string by Java UTF-16 length, not rendered pixels.
    let mut remaining = if matches!(fields.get("id"), Some(Value::String(id)) if id == "minecraft:hanging_sign")
    {
        60
    } else {
        90
    };
    literal_component(&component, &mut text, &mut remaining, 0);
    let trusted = matches!(fields.get("allow_op_features"), Some(Value::Byte(n)) if *n != 0);
    let literal = Value::Compound(HashMap::from([(
        "text".into(),
        Value::String(text.clone()),
    )]));
    // Fresh signs can contain a homogeneous list of empty strings instead of
    // component compounds. NBT lists must keep their existing element type.
    let string = Value::String(if trusted {
        serde_json::to_string(&text).unwrap_or_default()
    } else {
        text
    });
    let mut changed = false;
    for side in ["front_text", "back_text"] {
        let Some(Value::Compound(side)) = fields.get_mut(side) else {
            continue;
        };
        for key in ["messages", "filtered_messages"] {
            let Some(Value::List(messages)) = side.get_mut(key) else {
                continue;
            };
            if messages.len() != 4 {
                continue;
            }
            let message = if messages
                .iter()
                .all(|value| matches!(value, Value::String(_)))
            {
                &string
            } else if messages
                .iter()
                .all(|value| matches!(value, Value::Compound(_)))
            {
                &literal
            } else {
                continue;
            };
            if &messages[line] != message {
                messages[line] = message.clone();
                changed = true;
            }
        }
    }
    changed
}

fn display_on_sign(world: World<'_>, pos: Pos, line: i32, text: &str) {
    let Ok(line) = usize::try_from(line) else {
        return;
    };
    let Some(mut fields) = sign_data(world, pos) else {
        return;
    };
    if set_sign_line(&mut fields, line, text)
        && let Ok(bytes) = fastnbt::to_bytes(&fields)
    {
        world.restore_block_entity(pos, &bytes);
    }
}
fn source_id(world: World<'_>, states: &StateIds, pos: Pos) -> Option<&'static str> {
    let id = read(world, pos);
    if states.nixies.contains_key(&id) {
        return Some("create:nixie_tube");
    }
    if states
        .by_id
        .get(&id)
        .is_some_and(|entry| crate::seat::is_seat(entry.block))
    {
        return Some("create:entity_name");
    }
    if states.switches.contains_key(&id) {
        return Some("create:fill_level");
    }
    if states.observers.contains_key(&id) {
        return Some("create:count_items");
    }
    if let Some(crate::kinetics::Kind::Gauge(gauge)) = states.kind(id) {
        use crate::kinetic_gauge::GaugeType;
        return Some(match gauge.kind {
            GaugeType::Speed => "create:kinetic_speed",
            GaugeType::Stress => "create:kinetic_stress",
        });
    }
    if matches!(
        states.kind(id),
        Some(crate::kinetics::Kind::CuckooClock(..))
    ) {
        return Some("create:time_of_day");
    }
    if states.tunnels.contains_key(&id) {
        return Some("create:accumulate_items");
    }
    if crate::fluids::runtime::is_tank(id) {
        return Some("create:boiler");
    }
    if crate::depot::is_depot(states, id)
        || matches!(states.kind(id), Some(crate::kinetics::Kind::Belt(_)))
    {
        return Some("create:item_names");
    }
    let content = *CONTENT.get()?;
    let desc = content.describe_state(id)?;
    if desc.split('[').next() == Some("minecraft:target") {
        return Some("create:redstone_power");
    }
    if desc.split('[').next() == Some("minecraft:enchanting_table") {
        return Some("create:enchant_power");
    }
    if desc.split('[').next() == Some("create:elevator_contact") {
        return Some("create:current_floor");
    }
    if desc.split('[').next() == Some("create:factory_gauge") {
        return Some("create:gauge_status");
    }
    let block_id = desc.split('[').next()?;
    if block_id == crate::trains::signal::ID && crate::signal_displays::enabled() {
        return Some(crate::trains::signal::ID);
    }
    EXTERNAL_SOURCES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|entry| entry.block_id == block_id)
        .map(|entry| entry.block_id)
}

// Choices retain their release source IDs; fill level's two modes share an ID.
type SourceChoice = (&'static str, i32, &'static str);
fn source_choices(source: &str) -> Vec<SourceChoice> {
    let static_choices: &[SourceChoice] = match source {
        "create:redstone_power" => &[
            ("create:redstone_power", 0, "Redstone Power"),
            ("create:redstone_power", 1, "Redstone Power - Progress Bar"),
        ],
        "create:nixie_tube" => &[("create:nixie_tube", 0, "Nixie Tube")],
        "create:item_names" => &[("create:item_names", 0, "Combine Item Names")],
        "create:entity_name" => &[("create:entity_name", 0, "Entity Name")],
        "create:enchant_power" => &[("create:enchant_power", 0, "Max Enchanting Cost")],
        "create:boiler" => &[("create:boiler", 0, "Boiler Status")],
        "create:kinetic_speed" => &[
            (
                "create:kinetic_speed",
                0,
                "Rotation Speed (RPM) - Ignore Direction",
            ),
            (
                "create:kinetic_speed",
                1,
                "Rotation Speed (RPM) - Include Direction",
            ),
        ],
        "create:kinetic_stress" => &[
            ("create:kinetic_stress", 0, "Network Stress - Progress Bar"),
            ("create:kinetic_stress", 1, "Network Stress - Percentage"),
            ("create:kinetic_stress", 2, "Network Stress - Stress in SU"),
            (
                "create:kinetic_stress",
                3,
                "Network Stress - Total Capacity",
            ),
            ("create:kinetic_stress", 4, "Network Stress - Remaining SU"),
        ],
        "create:current_floor" => &[("create:current_floor", 0, "Current Floor")],
        "create:time_of_day" => &[
            ("create:time_of_day", 0, "Time of Day - 12 Hour"),
            ("create:time_of_day", 1, "Time of Day - 24 Hour"),
            ("create:stop_watch", 0, "Stopwatch"),
        ],
        "create:gauge_status" => &[
            ("create:gauge_status", 0, "Factory Gauge Status"),
            (
                "create:gauge_status",
                1,
                "Factory Gauge Status - Full Number",
            ),
        ],
        "create:accumulate_items" => &[
            ("create:accumulate_items", 0, "Accumulate Items"),
            ("create:item_throughput", 0, "Item Throughput - Second"),
            ("create:item_throughput", 1, "Item Throughput - Minute"),
            ("create:item_throughput", 2, "Item Throughput - Hour"),
        ],
        "create:fill_level" => &[
            ("create:fill_level", 0, "Fill Level - Percent"),
            ("create:fill_level", 1, "Fill Level - Progress Bar"),
        ],
        "create:count_items" => &[
            ("create:count_items", 0, "Count Items"),
            ("create:count_fluids", 0, "Fluid Amount"),
            ("create:read_package_address", 0, "Read Package Address"),
            ("create:list_items", 0, "List Items - Shortened"),
            ("create:list_items", 1, "List Items - Full Number"),
            ("create:list_fluids", 0, "List Fluids - Shortened"),
            ("create:list_fluids", 1, "List Fluids - Full Number"),
        ],
        _ => &[],
    };
    let mut choices = static_choices.to_vec();
    if source == crate::trains::signal::ID {
        choices.extend(crate::signal_displays::sources());
    }
    choices.extend(
        EXTERNAL_SOURCES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|entry| entry.block_id == source)
            .map(|entry| (entry.source_id, entry.mode, entry.label)),
    );
    choices
}
fn depot_item_name(item: &Value, block_item: bool) -> Option<serde_json::Value> {
    if let Some(name) = crate::nixie_tube::name_component(item) {
        return serde_json::from_str(&name).ok();
    }
    if let Some(name) = crate::filtering::compound(item)
        .and_then(|fields| crate::filtering::compound(fields.get("components")?))
        .and_then(|components| components.get("minecraft:item_name"))
    {
        return match name {
            Value::String(text) => Some(
                serde_json::from_str(text)
                    .unwrap_or_else(|_| serde_json::Value::String(text.clone())),
            ),
            _ => serde_json::to_value(name).ok(),
        };
    }
    let id = crate::processing_recipes::item_id(item)?;
    let (namespace, path) = id.split_once(':')?;
    let kind = if block_item { "block" } else { "item" };
    // Preserve the translation key for displays that render components. The
    // literal-only sign bridge cannot localize it without a server language table.
    Some(serde_json::json!({"translate": format!("{kind}.{namespace}.{}", path.replace('/', "."))}))
}

fn ranked_items(items: Vec<Value>) -> Vec<(Value, i32)> {
    let mut ranked: Vec<(Value, i32)> = Vec::new();
    for item in items {
        let amount = crate::belt_inventory::count(&item);
        if amount <= 0 {
            continue;
        }
        if let Some((_, count)) = ranked
            .iter_mut()
            .find(|(existing, _)| crate::filtering::same_item(existing, &item, true))
        {
            *count = count.saturating_add(amount);
        } else {
            ranked.push((item, amount));
        }
    }
    ranked.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    ranked
}

fn is_list(id: &str) -> bool {
    matches!(
        id,
        "create:list_items" | "create:list_fluids" | "create:gauge_status"
    )
}

fn boiler_rows(
    levels: [u32; 3],
    passive: bool,
    lines: i32,
    board_width: Option<usize>,
) -> (Vec<String>, bool) {
    let minimum = levels.into_iter().min().unwrap_or(0);
    let maximum = levels.into_iter().max().unwrap_or(0);
    let blocks = board_width.is_some();
    // The release uses six narrow flaps for the label and nine pixels per wide flap.
    let too_narrow = board_width.is_some_and(|width| width * 7 < 6 * 7 + maximum as usize * 9);
    let literal = |text: &str| serde_json::Value::String(text.into()).to_string();
    if lines < 4 || too_narrow {
        let rows = if lines < 2 && !blocks {
            vec![literal("Not enough space for Boiler Status")]
        } else {
            vec![literal("Not enough space "), literal("for Boiler Status")]
        };
        return (rows, false);
    }
    let status = if passive {
        "Passive".into()
    } else {
        match minimum {
            0 => "Idle".into(),
            18 => "Max".into(),
            level => format!("Lvl {level}"),
        }
    };
    let title = if blocks { "Boiler Status:" } else { "Boiler:" };
    let mut rows = vec![literal(&format!("{title}  {status}"))];
    for (level, label) in levels
        .into_iter()
        .zip(["Size....... ", "Water... ", "Heat...... "])
    {
        if blocks {
            rows.push(literal(&format!(
                "{}{}{}",
                "█".repeat(minimum as usize),
                "▒".repeat((level - minimum) as usize),
                "░".repeat((maximum - level) as usize),
            )));
        } else {
            let bars = [
                (minimum.saturating_sub(1), "dark_green"),
                (u32::from(minimum > 0), "green"),
                (level - minimum, "dark_green"),
                (maximum - level, "dark_red"),
                (
                    18u32.saturating_sub(maximum).min(5 - maximum % 5),
                    "dark_gray",
                ),
            ];
            let mut components = vec![serde_json::json!({"text": label})];
            components.extend(bars.map(|(count, color)| {
                serde_json::json!({"text": "|".repeat(count as usize), "color": color})
            }));
            rows.push(serde_json::Value::Array(components).to_string());
        }
    }
    (rows, blocks)
}

fn source_list(
    world: World<'_>,
    states: &StateIds,
    kinetics: &crate::kinetics::Kinetics,
    pos: Pos,
    source: &Compound,
    id: &str,
    limit: usize,
) -> Option<crate::display_value_list::ValueList> {
    use crate::display_value_list::{Entry, Kind, ValueList};
    let state = *states.observers.get(&read(world, pos))?;
    let observer = kinetics.content_observers.get(&pos)?;
    let full = matches!(source.get("Format"), Some(Value::Int(1)));
    let content = *CONTENT.get()?;
    if id == "create:list_items" {
        return Some(ValueList {
            kind: Kind::Items,
            full,
            entries: ranked_items(observer.display_items(world, pos, state))
                .into_iter()
                .take(limit)
                .filter_map(|(item, amount)| {
                    let id = crate::processing_recipes::item_id(&item)?;
                    let block_item = content
                        .state(id)
                        .and_then(|state| content.block_item(state))
                        .as_deref()
                        == Some(id);
                    let name = depot_item_name(&item, block_item)?;
                    Some(Entry { amount, name })
                })
                .collect(),
        });
    }
    let Some(fluid) = observer
        .display_tank(world, pos, state)
        .flatten()
        .filter(|fluid| !fluid.is_empty())
    else {
        return Some(ValueList {
            kind: Kind::Fluids,
            full,
            entries: Vec::new(),
        });
    };
    let (namespace, path) = fluid.id.split_once(':')?;
    let name = if namespace == "minecraft" {
        format!("block.minecraft.{path}")
    } else {
        format!("fluid.{namespace}.{path}")
    };
    Some(ValueList {
        kind: Kind::Fluids,
        full,
        entries: vec![Entry {
            amount: i32::try_from(fluid.amount).unwrap_or(i32::MAX),
            name: serde_json::json!({"translate": name}),
        }]
        .into_iter()
        .take(limit)
        .collect(),
    })
}

fn gauge_rows(
    world: World<'_>,
    display_link: Pos,
    source: &Compound,
    limit: usize,
) -> Option<crate::display_value_list::ValueList> {
    use crate::display_value_list::{Entry, Kind, ValueList};
    let full = matches!(source.get("Format"), Some(Value::Int(1)));
    let content = *CONTENT.get()?;
    Some(ValueList {
        kind: Kind::Items,
        full,
        entries: crate::logistics_factory::linked_gauge_status(world, display_link)
            .into_iter()
            .take(limit)
            .map(|entry| {
                let _panel_identity = (entry.position, entry.slot);
                let name = entry
                    .filter
                    .as_ref()
                    .and_then(|item| {
                        let id = crate::processing_recipes::item_id(item)?;
                        let block_item = content
                            .state(id)
                            .and_then(|state| content.block_item(state))
                            .as_deref()
                            == Some(id);
                        depot_item_name(item, block_item)
                    })
                    .unwrap_or_else(|| serde_json::json!({"translate": "block.minecraft.air"}));
                let marker = if entry.demand == 0 {
                    " "
                } else if entry.satisfied {
                    "✔"
                } else if entry.promised != 0 {
                    "↑"
                } else {
                    "▪"
                };
                let status = serde_json::json!({
                    "text": format!("{marker} "),
                    "color": format!("#{:06X}", entry.color & 0x00FF_FFFF),
                });
                Entry {
                    amount: entry.level,
                    name: serde_json::json!({"text": "", "extra": [status, name]}),
                }
            })
            .collect(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DepotHeld {
    held_item: Option<crate::belt_inventory::TransportedItemStack>,
}

fn centered_belt_item(kinetics: &crate::kinetics::Kinetics, pos: Pos) -> Option<&Value> {
    let segment = kinetics.get(pos)?;
    let controller = kinetics.get(segment.controller?)?;
    centered_name_item(&controller.inventory.as_ref()?.items, segment.belt_index)
}

fn centered_name_item(
    items: &[crate::belt_inventory::TransportedItemStack],
    index: i32,
) -> Option<&Value> {
    let center = index as f32 + 0.5;
    items
        .iter()
        .rev()
        .find(|stack| !stack.is_empty() && (stack.pos - center).abs() < 0.25)
        .map(|stack| &stack.item)
}

fn transported_names(
    world: World<'_>,
    states: &StateIds,
    kinetics: &crate::kinetics::Kinetics,
    mut pos: Pos,
    direction: u8,
) -> Option<String> {
    let content = *CONTENT.get()?;
    let mut names = vec![serde_json::Value::String(String::new())];
    for _ in 0..32 {
        let state = read(world, pos);
        let depot;
        let item = if crate::depot::is_depot(states, state) {
            depot = world
                .entity(pos)
                .and_then(|bytes| fastnbt::from_bytes::<DepotHeld>(&bytes).ok())
                .and_then(|data| data.held_item)
                .filter(|stack| !stack.is_empty() && 0.5 - stack.pos <= 0.25);
            depot.as_ref().map(|stack| &stack.item)
        } else if matches!(states.kind(state), Some(crate::kinetics::Kind::Belt(_))) {
            centered_belt_item(kinetics, pos)
        } else {
            break;
        };
        if let Some(item) = item {
            let id = crate::processing_recipes::item_id(item)?;
            let block_item = content
                .state(id)
                .and_then(|state| content.block_item(state))
                .as_deref()
                == Some(id);
            if let Some(name) = depot_item_name(item, block_item) {
                names.push(name);
            }
        }
        pos = shift(pos, direction);
    }
    serde_json::to_string(&names).ok()
}

fn fill_text(level: f32, columns: usize, label: &str, mode: i32, scale: (usize, usize)) -> String {
    let level = level.clamp(0.0, 1.0);
    let prefix = if label.is_empty() {
        String::new()
    } else {
        format!("{label} ")
    };
    if mode == 0 {
        return format!("{prefix}{}%", (level * 100.0) as i32);
    }
    let length = columns
        .saturating_sub(prefix.encode_utf16().count())
        .min(128)
        * scale.0
        / scale.1;
    if length == 0 {
        return String::new();
    }
    let filled = (level * length as f32) as usize;
    format!(
        "{prefix}{}{}",
        "█".repeat(filled),
        "▒".repeat(length - filled)
    )
}

fn unit_number(value: f32, unit: &str) -> String {
    let value = format!("{value:.2}");
    let value = value.trim_end_matches('0').trim_end_matches('.');
    format!("{}{unit}", if value == "-0" { "0" } else { value })
}

fn label(source: &Compound) -> &str {
    match source.get("Label") {
        Some(Value::String(label)) => label,
        _ => "",
    }
}

fn allows_label(id: &str, nixie_target: bool) -> bool {
    matches!(
        id,
        "create:redstone_power"
            | "create:fill_level"
            | "create:count_items"
            | "create:count_fluids"
            | "create:item_names"
            | "create:entity_name"
            | "create:read_package_address"
            | "create:enchant_power"
            | "create:accumulate_items"
            | "create:item_throughput"
            | "create:kinetic_speed"
            | "create:kinetic_stress"
            | "create:time_of_day"
            | "create:stop_watch"
    ) || (id == "create:nixie_tube" || crate::signal_displays::source(id)) && !nixie_target
}

fn configured_label(fields: &Compound, primary: &str, nixie_target: bool) -> Option<String> {
    let Value::Compound(source) = fields.get("Source")? else {
        return None;
    };
    let Value::String(id) = source.get("Id")? else {
        return None;
    };
    let mode = match source.get("Mode") {
        Some(Value::Int(mode)) => *mode,
        _ => 0,
    };
    let external_label = external_source(primary, id, mode)
        .is_some_and(|entry| entry.flags & external_display_sources::ALLOW_LABEL != 0);
    ((allows_label(id, nixie_target) || external_label)
        && source_choices(primary).iter().any(|choice| choice.0 == id))
    .then(|| label(source).to_owned())
}

fn label_valid(value: &str) -> bool {
    // The current standalone non-dialogue editor accepts these characters.
    value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_. -".contains(&b))
}

fn prepend_label(raw: String, label: &str) -> Option<String> {
    if label.is_empty() {
        return Some(raw);
    }
    let component = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    serde_json::to_string(&serde_json::json!({
        "text": format!("{label} "),
        "extra": [component]
    }))
    .ok()
}

/// The non-board targets use the combined component. Boards instead allocate
/// separate flaps for the configured label and the value.
fn board_value(raw: &str, label: &str) -> String {
    if label.is_empty() {
        return raw.to_owned();
    }
    let Ok(component) = serde_json::from_str::<serde_json::Value>(raw) else {
        return raw.to_owned();
    };
    let prefix = format!("{label} ");
    match &component {
        serde_json::Value::String(text) => text
            .strip_prefix(&prefix)
            .map(|value| serde_json::Value::String(value.into()).to_string()),
        serde_json::Value::Object(fields)
            if fields.get("text").and_then(serde_json::Value::as_str) == Some(prefix.as_str()) =>
        {
            fields
                .get("extra")
                .and_then(serde_json::Value::as_array)
                .filter(|extra| extra.len() == 1)
                .map(|extra| extra[0].to_string())
        }
        _ => None,
    }
    .unwrap_or_else(|| raw.to_owned())
}

fn board_layout(id: &str, mode: i32, value: &str) -> crate::display_board::SingleLayout {
    use crate::display_board::SingleLayout;
    match id {
        "create:time_of_day" | "create:stop_watch" => SingleLayout::Instant,
        "create:redstone_power" | "create:fill_level" if mode != 0 => SingleLayout::Progress,
        "create:kinetic_stress" if mode == 0 => SingleLayout::Progress,
        "create:redstone_power"
        | "create:fill_level"
        | "create:count_items"
        | "create:enchant_power"
        | "create:accumulate_items"
        | "create:item_throughput"
        | "create:kinetic_speed"
        | "create:kinetic_stress" => SingleLayout::Number,
        "create:nixie_tube" => {
            let mut text = String::new();
            if let Ok(component) = serde_json::from_str::<serde_json::Value>(value) {
                literal_component(&component, &mut text, &mut 32, 0);
            }
            if text.parse::<i32>().is_ok() {
                SingleLayout::Number
            } else {
                SingleLayout::Default
            }
        }
        _ => SingleLayout::Default,
    }
}

fn external_board_layout(flags: u32) -> crate::display_board::SingleLayout {
    use crate::display_board::SingleLayout;
    if flags & external_display_sources::PROGRESS_LAYOUT != 0 {
        SingleLayout::Progress
    } else if flags & external_display_sources::NUMERIC_LAYOUT != 0 {
        SingleLayout::Number
    } else {
        SingleLayout::Default
    }
}

fn progress_width(world: World<'_>, states: &StateIds, dest: Pos) -> (usize, (usize, usize)) {
    if crate::signal_displays::target(world, dest).is_some() {
        (2, (1, 1))
    } else if let Some(width) = crate::nixie_tube::target_width(world, states, dest) {
        (width, (1, 1))
    } else if let Some(width) = crate::display_board::target_width(world, states, dest) {
        (width, (7, 9))
    } else {
        (15, (6, 9))
    }
}

fn redstone_text(
    power: u8,
    columns: usize,
    label: &str,
    mode: i32,
    scale: (usize, usize),
) -> String {
    let power = power.min(15);
    if mode != 0 {
        return fill_text(f32::from(power) / 15.0, columns, label, mode, scale);
    }
    if label.is_empty() {
        power.to_string()
    } else {
        format!("{label} {power}")
    }
}

// EnchantingTableBlock.BOOKSHELF_OFFSETS: the outer ring at both heights.
// Each provider requires a transmitting block at its halved horizontal offset
// and the same vertical offset. Vanilla's cost calculation caps power at 15.
fn enchant_power(mut tagged: impl FnMut([i32; 3], &str) -> bool) -> u32 {
    let mut count = 0;
    for y in 0..=1 {
        for x in -2i32..=2 {
            for z in -2i32..=2 {
                if x.abs().max(z.abs()) != 2 {
                    continue;
                }
                if tagged([x, y, z], "minecraft:enchantment_power_provider")
                    && tagged([x / 2, y, z / 2], "minecraft:enchantment_power_transmitter")
                {
                    count += 1;
                }
            }
        }
    }
    count.min(15)
}

fn max_enchanting_cost(power: u32, mut roll: impl FnMut(u32) -> i32) -> i32 {
    let power = power.min(15);
    let level = roll(8) + 1 + (power as i32 >> 1) + roll(power + 1);
    level.max(2 * power as i32)
}

fn enchanting_cost(world: World<'_>, pos: Pos) -> Option<i32> {
    let content = CONTENT.get()?;
    let tags = crate::TAGS.get()?;
    let power = enchant_power(|offset, tag| {
        content
            .describe_state(read(world, crate::kinetics::offset(pos, offset)))
            .and_then(|state| state.split('[').next().map(str::to_owned))
            .is_some_and(|block| tags.contains("block", tag, &block))
    });
    Some(max_enchanting_cost(power, crate::belt_inventory::next_int))
}

struct ExternalLineSink {
    lines: Vec<Option<String>>,
}

unsafe extern "C" fn collect_external_line(ctx: *mut c_void, key: u64, value: abi::Str) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() {
            return;
        }
        // SAFETY: external_output keeps this sink alive for the complete synchronous callback.
        let sink = unsafe { &mut *ctx.cast::<ExternalLineSink>() };
        let Ok(index) = usize::try_from(key) else {
            return;
        };
        let Some(line) = sink.lines.get_mut(index) else {
            return;
        };
        // SAFETY: providers pass a borrowed string valid until this put call returns.
        let text = unsafe { value.str() };
        if text.len() <= 4096 {
            *line = Some(text.to_owned());
        }
    }));
}

#[allow(
    clippy::too_many_arguments,
    reason = "Constructs the complete borrowed display provider context"
)]
fn external_output(
    world: World<'_>,
    source_pos: Pos,
    display_link: Pos,
    target: Pos,
    target_width: usize,
    target_line: i32,
    max_lines: usize,
    source: &Compound,
    provider: ExternalSource,
) -> Option<Vec<String>> {
    let max_lines = max_lines.min(32);
    if max_lines == 0 {
        return Some(Vec::new());
    }
    let config = serde_json::to_string(source).ok()?;
    let mode = match source.get("Mode") {
        Some(Value::Int(mode)) => *mode,
        _ => 0,
    };
    let context = external_display_sources::Context {
        size: std::mem::size_of::<external_display_sources::Context>(),
        world: world.as_raw(),
        source: source_pos,
        display_link,
        target,
        target_width: target_width.min(u32::MAX as usize) as u32,
        max_lines: max_lines as u32,
        target_line: target_line.max(0) as u32,
        mode,
        source_config: abi::Str::from(config.as_str()),
    };
    let mut sink_state = ExternalLineSink {
        lines: vec![None; max_lines],
    };
    let sink = abi::Sink {
        ctx: (&raw mut sink_state).cast(),
        put: collect_external_line,
    };
    let available = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: context, world and sink are borrowed and live until the provider returns.
        unsafe { (provider.read)(&raw const context, sink) }
    }))
    .unwrap_or(false);
    if !available {
        return Some(Vec::new());
    }
    Some(
        sink_state
            .lines
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect(),
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "Shares the display provider context with single-line output"
)]
fn external_rows(
    world: World<'_>,
    source_pos: Pos,
    display_link: Pos,
    target: Pos,
    target_width: usize,
    target_line: i32,
    max_lines: usize,
    source: &Compound,
    provider: ExternalSource,
) -> Option<Vec<String>> {
    let mut lines = external_output(
        world,
        source_pos,
        display_link,
        target,
        target_width,
        target_line,
        max_lines,
        source,
        provider,
    )?;
    if provider.flags & external_display_sources::ALLOW_LABEL != 0
        && !label(source).is_empty()
        && let Some(first) = lines.first_mut()
    {
        *first = format!("{} {first}", label(source));
    }
    lines
        .into_iter()
        .map(|line| serde_json::to_string(&line).ok())
        .collect()
}

#[allow(
    clippy::too_many_arguments,
    reason = "Supplies source and target context to display providers"
)]
fn source_text(
    world: World<'_>,
    states: &StateIds,
    kinetics: &crate::kinetics::Kinetics,
    pos: Pos,
    direction: u8,
    source: &Compound,
    display_link: Pos,
    dest: Pos,
    target_line: i32,
) -> Option<String> {
    let Value::String(source_id_value) = source.get("Id")? else {
        return None;
    };
    let id = source_id_value.as_str();
    let primary = source_id(world, states, pos)?;
    if !source_choices(primary).iter().any(|choice| choice.0 == id) {
        return None;
    }
    let signal_target = crate::signal_displays::target(world, dest).is_some();
    if primary == crate::trains::signal::ID && crate::signal_displays::source(id) {
        let aspect = kinetics.signal_updates.aspect_at(pos);
        let name = crate::signal_displays::name(aspect);
        if signal_target || states.nixies.contains_key(&read(world, dest)) {
            return serde_json::to_string(name).ok();
        }
        let namespace = id.split_once(':')?.0;
        let raw = serde_json::json!({"translate": format!("{namespace}.display_source.signal.{}", name.to_ascii_lowercase())}).to_string();
        return prepend_label(raw, label(source));
    }
    if id == "create:nixie_tube"
        && let Some(aspect) = kinetics.nixies.overridden(pos)
    {
        let name = crate::signal_displays::name(aspect);
        if signal_target || states.nixies.contains_key(&read(world, dest)) {
            return serde_json::to_string(name).ok();
        }
        let raw = serde_json::json!({"translate": format!("railways.display_source.signal.{}",name.to_ascii_lowercase())}).to_string();
        return prepend_label(raw, label(source));
    }
    let mode = match source.get("Mode") {
        Some(Value::Int(mode)) => *mode,
        _ => 0,
    };
    if let Some(provider) = external_source(primary, id, mode) {
        let text = external_output(
            world,
            pos,
            display_link,
            dest,
            progress_width(world, states, dest).0,
            target_line,
            1,
            source,
            provider,
        )?
        .into_iter()
        .next()
        .unwrap_or_default();
        let raw = serde_json::to_string(&text).ok()?;
        return if provider.flags & external_display_sources::ALLOW_LABEL != 0 {
            prepend_label(raw, label(source))
        } else {
            Some(raw)
        };
    }
    match id {
        "create:redstone_power" => {
            let desc = CONTENT.get()?.describe_state(read(world, pos))?;
            let block_power = desc
                .split_once('[')
                .and_then(|(_, props)| {
                    props
                        .trim_end_matches(']')
                        .split(',')
                        .find_map(|p| p.strip_prefix("power=")?.parse::<u8>().ok())
                })
                .unwrap_or(0);
            let power = block_power.max(world.best_neighbor_signal(pos)).min(15);
            let mode = match source.get("Mode") {
                Some(Value::Int(mode)) => *mode,
                _ => 0,
            };
            let (columns, scale) = progress_width(world, states, dest);
            serde_json::to_string(&redstone_text(power, columns, label(source), mode, scale)).ok()
        }
        "create:nixie_tube" => prepend_label(
            crate::nixie_tube::source_text(world, pos)?,
            if signal_target || states.nixies.contains_key(&read(world, dest)) {
                ""
            } else {
                label(source)
            },
        ),
        "create:item_names" => prepend_label(
            transported_names(world, states, kinetics, pos, direction)?,
            label(source),
        ),
        "create:entity_name" => {
            let name = crate::seat::passenger_name(world, pos);
            let raw = serde_json::to_string(name.as_deref().unwrap_or_default()).ok()?;
            if name.is_some() {
                prepend_label(raw, label(source))
            } else {
                Some(raw)
            }
        }
        "create:count_items" | "create:count_fluids" => {
            let state = *states.observers.get(&read(world, pos))?;
            let observer = kinetics.content_observers.get(&pos)?;
            let value = if id == "create:count_items" {
                observer.display_item_count(world, pos, state).to_string()
            } else {
                observer
                    .display_fluid_amount(world, pos, state)
                    .map_or_else(String::new, |amount| format!("{amount} mB"))
            };
            let label = match source.get("Label") {
                Some(Value::String(label)) if !label.is_empty() => format!("{label} "),
                _ => String::new(),
            };
            serde_json::to_string(&format!("{label}{value}")).ok()
        }
        "create:read_package_address" => {
            let state = *states.observers.get(&read(world, pos))?;
            let address = kinetics
                .content_observers
                .get(&pos)?
                .display_package_address(world, kinetics, pos, state);
            prepend_label(serde_json::to_string(&address).ok()?, label(source))
        }
        "create:enchant_power" => prepend_label(
            serde_json::to_string(&enchanting_cost(world, pos)?.to_string()).ok()?,
            label(source),
        ),
        "create:accumulate_items" => prepend_label(
            serde_json::to_string(&collected_items(source).to_string()).ok()?,
            label(source),
        ),
        "create:item_throughput" => prepend_label(
            serde_json::to_string(&format_throughput(throughput_rate(source))).ok()?,
            label(source),
        ),
        "create:kinetic_speed" => {
            let speed = kinetics.get(pos)?.get_speed();
            let directional = source.get("Directional") == Some(&Value::Int(1));
            let speed = if directional { speed } else { speed.abs() };
            prepend_label(
                serde_json::to_string(&unit_number(speed, " RPM")).ok()?,
                label(source),
            )
        }
        "create:kinetic_stress" => {
            let be = kinetics.get(pos)?;
            let percent = if be.capacity > 0.0 {
                be.stress / be.capacity
            } else {
                0.0
            };
            if matches!(mode, 0 | 1) {
                let (columns, scale) = progress_width(world, states, dest);
                return serde_json::to_string(&fill_text(
                    percent,
                    columns,
                    label(source),
                    i32::from(mode == 0),
                    scale,
                ))
                .ok();
            }
            let stress = match mode {
                2 if be.capacity > 0.0 => be.stress,
                3 => be.capacity,
                4 if be.capacity > 0.0 => be.capacity - be.stress,
                _ => 0.0,
            };
            let unit = if crate::display_board::target_width(world, states, dest).is_some() {
                " su"
            } else {
                "su"
            };
            prepend_label(
                serde_json::to_string(&unit_number(stress, unit)).ok()?,
                label(source),
            )
        }
        "create:time_of_day" | "create:stop_watch" => {
            let be = kinetics.get(pos)?;
            let value = if be.get_speed() == 0.0 {
                "--:--".to_owned()
            } else if id == "create:time_of_day" {
                let cycle = source.get("Cycle") == Some(&Value::Int(1));
                crate::cuckoo_clock::display_time(world.day_time()?, cycle)
            } else {
                let now = world.game_time()?;
                let &Value::Long(started) = source.get("StartTime")? else {
                    return None;
                };
                crate::cuckoo_clock::stopwatch(started, now)
            };
            prepend_label(serde_json::to_string(&value).ok()?, label(source))
        }
        "create:current_floor" => {
            let fields = fastnbt::from_bytes::<Compound>(&world.entity(pos)?).ok()?;
            let name = match fields.get("LastReportedCurrentFloor") {
                Some(Value::String(name)) => name.as_str(),
                _ => "",
            };
            serde_json::to_string(name).ok()
        }
        "create:fill_level" => {
            let level = kinetics.threshold_switches.get(&pos)?.fill_level();
            let (columns, scale) = progress_width(world, states, dest);
            let mode = match source.get("Mode") {
                Some(Value::Int(mode)) => *mode,
                _ => 0,
            };
            let label = match source.get("Label") {
                Some(Value::String(label)) => label.as_str(),
                _ => "",
            };
            serde_json::to_string(&fill_text(level, columns, label, mode, scale)).ok()
        }
        _ => None,
    }
}
struct Session {
    nonce: u64,
    dimension: String,
    pos: Pos,
    incarnation: u64,
    source: &'static str,
    lines: i32,
    expires: u64,
    label_edit: Option<Compound>,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let states = crate::states()?;
    let link = states.display_links.get(&ctx.state)?;
    if ctx.sneaking || !ctx.main_hand {
        return None;
    }
    if ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .as_ref()
        .and_then(crate::processing_recipes::item_id)
        == Some(crate::WRENCH)
    {
        return None;
    }
    let Some(player) = ctx
        .player
        .filter(|p| p.may_build())
        .and_then(|p| p.as_player())
    else {
        return Some(BlockUseResult::Fail);
    };
    let before = ctx.world.entity_snapshot(ctx.position)?;
    let fields = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
    let Some(dest) = offset(&fields).and_then(|o| target(ctx.position, o)) else {
        player.action_bar("Display Link has no target");
        return Some(BlockUseResult::Success);
    };
    let Some(lines) = target_lines(ctx.world, states, dest) else {
        player.action_bar("No supported Display Target");
        return Some(BlockUseResult::Success);
    };
    let signal_target = crate::signal_displays::target(ctx.world, dest).is_some();
    let Some(source) = source_id(ctx.world, states, shift(ctx.position, link.facing ^ 1)) else {
        player.action_bar("No supported Display Source");
        return Some(BlockUseResult::Success);
    };
    let choices = source_choices(source);
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let mut sessions = SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    sessions.retain(|_, s| s.expires > now);
    sessions.insert(
        player.name().into(),
        Session {
            nonce,
            dimension: ctx.world.dimension_id()?.into(),
            pos: ctx.position,
            incarnation: before.incarnation,
            source,
            lines,
            expires: now.saturating_add(1200),
            label_edit: None,
        },
    );
    drop(sessions);
    player.show_menu(&Menu {
        title: "Display Link".into(),
        body: "Select a source and target line".into(),
        buttons: (0..lines)
            .flat_map(|line| {
                choices
                    .iter()
                    .enumerate()
                    .map(move |(choice, (_, _, name))| MenuButton {
                        label: if signal_target {
                            format!("{name} - {}", if line == 0 { "Normal" } else { "Distant" })
                        } else if line == 0 {
                            (*name).into()
                        } else {
                            format!("{name} - Line {}", line + 1)
                        },
                        tooltip: if signal_target {
                            if line == 0 {
                                "Normal signal"
                            } else {
                                "Distant signal"
                            }
                            .into()
                        } else {
                            format!("Write to line {}", line + 1)
                        },
                        action: format!("{PREFIX}{nonce}/{line}/{choice}"),
                    })
            })
            .chain(
                configured_label(
                    &fields,
                    source,
                    signal_target || states.nixies.contains_key(&read(ctx.world, dest)),
                )
                .map(|_| MenuButton {
                    label: "Edit Label".into(),
                    tooltip: "Set the current source's text label".into(),
                    action: format!("{PREFIX}{nonce}/edit"),
                }),
            )
            .collect(),
    });
    Some(BlockUseResult::Success)
}
#[derive(Clone, Copy)]
enum ConfigAction<'a> {
    Select(i32, usize),
    Edit,
    Label(&'a str),
}

fn config_action(action: &str) -> Option<(u64, ConfigAction<'_>)> {
    let (nonce, rest) = action
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('/'))?;
    let action = if rest == "edit" {
        ConfigAction::Edit
    } else if rest == "clear" {
        ConfigAction::Label("")
    } else if let Some(label) = rest.strip_prefix("label/") {
        if !label_valid(label) {
            return None;
        }
        ConfigAction::Label(label)
    } else {
        let (line, choice) = rest.split_once('/')?;
        ConfigAction::Select(line.parse().ok()?, choice.parse().ok()?)
    };
    Some((nonce.parse().ok()?, action))
}

fn show_label_editor(player: &Player<'_>, nonce: u64, current: &str) {
    let set = format!("{PREFIX}{nonce}/label");
    let clear = format!("{PREFIX}{nonce}/clear");
    let state = serde_json::json!({
        "title": "Display Link Label",
        "current": format!("Current label: {current}"),
        "set_label": set,
        "clear_label": clear,
        "rows": [
            {"label": "Save typed label", "action": clear, "typed": set, "close": true},
            {"label": "Clear label", "action": clear, "close": true}
        ]
    });
    player.show_menu(&Menu {
        title: "Display Link Label".into(),
        body: format!("Current label: {current}. Enter a new label using the companion screen."),
        buttons: vec![
            MenuButton {
                label: "Clear label".into(),
                tooltip: String::new(),
                action: clear.clone(),
            },
            MenuButton {
                label: String::new(),
                action: "moddedmc:pack_screen".into(),
                tooltip: serde_json::json!({
                    "id": "create:display_label",
                    "state": state,
                    "actions": HashMap::from([(set, true), (clear, false)])
                })
                .to_string(),
            },
        ],
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, action)) = config_action(action) else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|s| {
            s.nonce == nonce
                && s.expires > moddedmc_api::tick_count()
                && match action {
                    ConfigAction::Select(line, choice) => {
                        s.label_edit.is_none()
                            && (0..s.lines).contains(&line)
                            && source_choices(s.source).get(choice).is_some()
                    }
                    ConfigAction::Edit => s.label_edit.is_none(),
                    ConfigAction::Label(_) => s.label_edit.is_some(),
                }
        }) {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    player.with_entity_context(|world, entity| {
        if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
            return;
        }
        let p = player.position();
        if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
            + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
            + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
            > 64.0
        {
            return;
        }
        let Some(states) = crate::states() else {
            return;
        };
        let Some(before) = world
            .entity_snapshot(session.pos)
            .filter(|s| s.incarnation == session.incarnation)
        else {
            return;
        };
        let Some(link) = states.display_links.get(&before.state) else {
            return;
        };
        if source_id(world, states, shift(session.pos, link.facing ^ 1)) != Some(session.source) {
            return;
        }
        let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
            return;
        };
        let Some(dest) = offset(&fields).and_then(|o| target(session.pos, o)) else {
            return;
        };
        let Some(lines) = target_lines(world, states, dest) else {
            return;
        };
        let nixie_target = states.nixies.contains_key(&read(world, dest))
            || crate::signal_displays::target(world, dest).is_some();
        let (line, choice) = match action {
            ConfigAction::Select(line, choice) if (0..lines).contains(&line) => (line, choice),
            ConfigAction::Edit => {
                let Some(current) = configured_label(&fields, session.source, nixie_target) else {
                    return;
                };
                let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
                session.nonce = nonce;
                session.label_edit = Some(fields);
                SESSIONS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(player.name().into(), session);
                show_label_editor(player, nonce, &current);
                return;
            }
            ConfigAction::Label(value) => {
                if session.label_edit.as_ref() != Some(&fields)
                    || configured_label(&fields, session.source, nixie_target).is_none()
                {
                    return;
                }
                let Some(Value::Compound(source)) = fields.get_mut("Source") else {
                    return;
                };
                source.insert("Label".into(), Value::String(value.into()));
                if fastnbt::to_bytes(&fields)
                    .is_ok_and(|bytes| world.compare_entity(session.pos, &before, &bytes))
                {
                    crate::with_world(world, |k| {
                        k.display_links.dirty.insert(session.pos);
                    });
                }
                return;
            }
            _ => return,
        };
        fields.insert("TargetLine".into(), Value::Int(line));
        let choices = source_choices(session.source);
        let Some(&(id, mode, _)) = choices.get(choice) else {
            return;
        };
        let mut source = match fields.get("Source") {
            Some(Value::Compound(previous))
                if previous.get("Id") == Some(&Value::String(id.into())) =>
            {
                previous.clone()
            }
            _ => HashMap::from([("Id".into(), Value::String(id.into()))]),
        };
        if id == "create:kinetic_speed" {
            source.insert("Directional".into(), Value::Int(mode));
        }
        if id == "create:time_of_day" {
            source.insert("Cycle".into(), Value::Int(mode));
        }
        if matches!(
            id,
            "create:fill_level" | "create:redstone_power" | "create:kinetic_stress"
        ) || external_source(session.source, id, mode).is_some()
        {
            source.insert("Mode".into(), Value::Int(mode));
        }
        if is_list(id) {
            source.insert("Format".into(), Value::Int(mode));
        }
        if id == "create:item_throughput" {
            source.insert("Interval".into(), Value::Int(mode));
        }
        fields.insert("Source".into(), Value::Compound(source));
        if fastnbt::to_bytes(&fields)
            .is_ok_and(|bytes| world.compare_entity(session.pos, &before, &bytes))
        {
            crate::with_world(world, |k| {
                k.display_links.dirty.insert(session.pos);
            });
        }
    });
}
fn collected_items(source: &Compound) -> i32 {
    match source.get("Collected") {
        Some(Value::Int(count)) => *count,
        _ => 0,
    }
}

fn accumulate_items(source: &mut Compound, amount: i32) {
    // Java's accumulated count is a signed 32-bit NBT integer.
    source.insert(
        "Collected".into(),
        Value::Int(collected_items(source).wrapping_add(amount)),
    );
}

const RATE_POOL: usize = 10;

fn sample_throughput(source: &mut Compound, amount: i32, now: i64) -> bool {
    let previous = match source.insert("LastReceived".into(), Value::Long(now)) {
        Some(Value::Long(previous)) => previous,
        _ => return false,
    };
    let mut rates = match source.remove("PrevRates") {
        Some(Value::List(values))
            if values.len() == RATE_POOL && values.iter().all(|v| matches!(v, Value::Float(_))) =>
        {
            values
        }
        _ => vec![Value::Float(-1.0); RATE_POOL],
    };
    let index = match source.get("Index") {
        Some(Value::Int(index)) => index.rem_euclid(RATE_POOL as i32) as usize,
        _ => 0,
    };
    rates[index] = Value::Float((f64::from(amount) / now.wrapping_sub(previous) as f64) as f32);
    let (sum, count) = rates
        .iter()
        .fold((0.0_f32, 0), |(sum, count), value| match value {
            Value::Float(rate) if *rate >= 0.0 => (sum + rate, count + 1),
            _ => (sum, count),
        });
    source.remove("Rate");
    if count > 0 {
        source.insert("Rate".into(), Value::Float(sum / count as f32));
    }
    source.remove("Inactive");
    source.insert("LastReceivedAmount".into(), Value::Int(amount));
    source.insert("Index".into(), Value::Int(index as i32 + 1));
    source.insert("PrevRates".into(), Value::List(rates));
    true
}

fn throughput_rate(source: &Compound) -> f64 {
    if source.contains_key("Inactive") {
        return 0.0;
    }
    let rate = match source.get("Rate") {
        Some(Value::Float(rate)) => f64::from(*rate),
        _ => 0.0,
    };
    let interval = match source.get("Interval") {
        Some(Value::Int(interval)) => (*interval).clamp(0, 2),
        _ => 0,
    };
    rate * 20.0 * 60.0_f64.powi(interval)
}

fn throughput_inactive(source: &Compound, now: i64) -> bool {
    let rate = throughput_rate(source);
    let previous = match source.get("LastReceived") {
        Some(Value::Long(previous)) => *previous,
        _ => 0,
    };
    let amount = match source.get("LastReceivedAmount") {
        Some(Value::Int(amount)) => *amount,
        _ => 0,
    };
    let diff = now.wrapping_sub(previous) as i32;
    rate > 0.0 && diff > 0 && f64::from(diff) > 2.0 * f64::from(amount) / rate
}

fn rebase_throughput_clock(source: &mut Compound, now: i64) -> bool {
    let Some(Value::Long(previous)) = source.get("LastReceived") else {
        return false;
    };
    if now >= *previous {
        return false;
    }
    source.insert("LastReceived".into(), Value::Long(now));
    source.remove("Inactive");
    true
}

fn format_throughput(rate: f64) -> String {
    if rate.is_infinite() {
        return if rate.is_sign_negative() {
            "-∞"
        } else {
            "∞"
        }
        .into();
    }
    // The bundled Catnip LangNumberFormat starts with the ROOT NumberFormat
    // on the dedicated server (grouping, up to three decimal places). Its
    // two-decimal locale override runs only on the client.
    let raw = format!("{rate:.3}");
    let raw = raw.trim_end_matches('0').trim_end_matches('.');
    let (integer, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    let digits = integer.trim_start_matches('-');
    let mut grouped = String::new();
    if integer.starts_with('-') {
        grouped.push('-');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if !fraction.is_empty() {
        grouped.push('.');
        grouped.push_str(fraction);
    }
    grouped
}

impl Active {
    pub(crate) fn tunnel_crossing(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        source_pos: Pos,
        amount: i32,
    ) {
        if amount <= 0 || self.links.is_empty() {
            return;
        }
        for direction in 0..6 {
            let pos = shift(source_pos, direction);
            if !self.links.contains_key(&pos) {
                continue;
            }
            let Some(&link) = states.display_links.get(&read(world, pos)) else {
                continue;
            };
            if link.facing != direction || link.powered || powered(world, pos, link.facing) {
                continue;
            }
            let Some(before) = world.entity_snapshot(pos) else {
                continue;
            };
            let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
                continue;
            };
            let Some(Value::Compound(source)) = fields.get_mut("Source") else {
                continue;
            };
            let refresh = match source.get("Id") {
                Some(Value::String(id)) if id == "create:accumulate_items" => {
                    accumulate_items(source, amount);
                    true
                }
                Some(Value::String(id)) if id == "create:item_throughput" => {
                    let Some(now) = world.game_time() else {
                        continue;
                    };
                    sample_throughput(source, amount, now)
                }
                _ => continue,
            };
            if fastnbt::to_bytes(&fields)
                .is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
                && refresh
            {
                self.dirty.insert(pos);
            }
        }
    }

    pub(crate) fn notify_source(&mut self, world: World<'_>, states: &StateIds, source: Pos) {
        for direction in 0..6 {
            let pos = shift(source, direction);
            if states
                .display_links
                .get(&read(world, pos))
                .is_some_and(|link| link.facing == direction)
            {
                self.dirty.insert(pos);
            }
        }
    }

    pub(crate) fn event(&mut self, states: &StateIds, event: &ContentEvent) {
        if event.reason == content::UNLOADED || !states.display_links.contains_key(&event.state) {
            self.links.remove(&event.position);
            self.dirty.remove(&event.position);
        } else {
            self.links.entry(event.position).or_insert(0);
            self.dirty.insert(event.position);
        }
    }
    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        kinetics: &mut crate::kinetics::Kinetics,
        time: u64,
    ) {
        let content = match CONTENT.get() {
            Some(c) => *c,
            None => return,
        };
        let mut due = Vec::new();
        for (&pos, next) in &mut self.links {
            let dirty = self.dirty.remove(&pos);
            if !dirty && time < *next {
                continue;
            }
            *next = time.saturating_add(REFRESH);
            due.push(pos);
        }
        // On load, refresh direct train signals before Nixie relays. Otherwise a
        // relay can temporarily copy the restored ordinary text before the
        // signal source has reinstated its transient override.
        if due.len() > 1 && crate::signal_displays::enabled() {
            due.sort_by_cached_key(|&pos| {
                !states
                    .display_links
                    .get(&read(world, pos))
                    .is_some_and(|link| {
                        crate::trains::signal::has_state(
                            content,
                            read(world, shift(pos, link.facing ^ 1)),
                        )
                    })
            });
        }
        // Build the reservation index only when a multiline source actually refreshes.
        let mut reservations: Option<HashMap<Pos, Vec<(Pos, i32)>>> = None;
        for pos in due {
            let Some(&link) = states.display_links.get(&read(world, pos)) else {
                continue;
            };
            let now_powered = powered(world, pos, link.facing);
            if now_powered != link.powered
                && let Some(state) = (Link {
                    powered: now_powered,
                    ..link
                })
                .id(content)
            {
                world.write(&[BlockUpdate {
                    position: pos,
                    state,
                    flags: content::UPDATE_ALL,
                }]);
            }
            if now_powered {
                continue;
            }
            let Some(before) = world.entity_snapshot(pos) else {
                continue;
            };
            let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
                continue;
            };
            if link.powered
                && let Some(Value::Compound(source)) = fields.get_mut("Source")
                && matches!(source.get("Id"), Some(Value::String(id)) if matches!(id.as_str(), "create:accumulate_items" | "create:item_throughput"))
                && source.remove("Collected").is_some()
                && !fastnbt::to_bytes(&fields)
                    .is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
            {
                continue;
            }
            let Some(dest) = offset(&fields).and_then(|o| target(pos, o)) else {
                continue;
            };
            let Some(Value::String(id)) = fields.get("Source").and_then(|value| match value {
                Value::Compound(source) => source.get("Id"),
                _ => None,
            }) else {
                continue;
            };
            let id = id.clone();
            let source_pos = shift(pos, link.facing ^ 1);
            let direct_signal = crate::signal_displays::source(&id)
                && source_id(world, states, source_pos) == Some(crate::trains::signal::ID);
            if direct_signal {
                self.links.insert(pos, time.saturating_add(40));
            }
            if id == "create:stop_watch" {
                self.links.insert(pos, time.saturating_add(20));
                let Some(Value::Compound(source)) = fields.get_mut("Source") else {
                    continue;
                };
                let starting = !source.contains_key("StartTime")
                    && kinetics.get(source_pos).is_some_and(|be| {
                        matches!(be.kind, crate::kinetics::Kind::CuckooClock(..))
                            && be.get_speed() != 0.0
                    });
                if (link.powered || starting)
                    && let Some(now) = world.game_time()
                {
                    source.insert("StartTime".into(), Value::Long(now));
                    if !fastnbt::to_bytes(&fields)
                        .is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
                    {
                        continue;
                    }
                }
            }
            let clock_rebased = if id == "create:item_throughput" {
                world.game_time().is_some_and(|now| {
                    let Some(Value::Compound(config)) = fields.get_mut("Source") else {
                        return false;
                    };
                    rebase_throughput_clock(config, now)
                })
            } else {
                false
            };
            let Some(Value::Compound(source)) = fields.get("Source") else {
                continue;
            };
            if matches!(
                id.as_str(),
                "create:accumulate_items" | "create:item_throughput"
            ) {
                self.links.insert(pos, time.saturating_add(200));
            }
            if read(world, source_pos) == content::UNLOADED_STATE
                || read(world, dest) == content::UNLOADED_STATE
            {
                continue;
            }
            let line = match fields.get("TargetLine") {
                Some(Value::Int(line)) => *line,
                _ => 0,
            };
            let signal_target = crate::signal_displays::target(world, dest);
            if states.nixies.contains_key(&read(world, dest)) && crate::signal_displays::enabled() {
                let signal = if direct_signal {
                    Some((
                        Some(source_pos),
                        kinetics.signal_updates.aspect_at(source_pos),
                    ))
                } else if id == "create:nixie_tube"
                    && states.nixies.contains_key(&read(world, source_pos))
                {
                    kinetics
                        .nixies
                        .overridden(source_pos)
                        .or_else(|| {
                            crate::nixie_tube::source_text(world, source_pos)
                                .as_deref()
                                .and_then(exact_signal_text_aspect)
                        })
                        .map(|aspect| (None, aspect))
                } else {
                    None
                };
                if let Some((source, aspect)) = signal {
                    kinetics.nixies.refresh(dest, source, aspect, time);
                    continue;
                }
            }
            if let Some(receiver) = signal_target
                && direct_signal
            {
                receiver.refresh(
                    world,
                    source_pos,
                    dest,
                    time,
                    kinetics.signal_updates.aspect_at(source_pos),
                    true,
                    line,
                );
                continue;
            }
            let mode = match source.get("Mode") {
                Some(Value::Int(mode)) => *mode,
                _ => 0,
            };
            let external = source_id(world, states, source_pos)
                .and_then(|primary| external_source(primary, &id, mode));
            let external_multi_line = external
                .is_some_and(|provider| provider.flags & external_display_sources::MULTI_LINE != 0);
            let boiler_source = id == "create:boiler"
                && crate::fluids::runtime::is_boiler_tank(read(world, source_pos));
            let gauge_source = id == "create:gauge_status";
            if boiler_source
                || gauge_source
                || external_multi_line
                || is_list(&id) && states.observers.contains_key(&read(world, source_pos))
            {
                let Some(lines) = target_lines(world, states, dest) else {
                    continue;
                };
                if !(0..lines).contains(&line) {
                    continue;
                }
                let mut value_list = None;
                let (rows, boiler_layout) = if boiler_source {
                    let Some((levels, passive)) =
                        kinetics.boilers.display_levels(world, source_pos)
                    else {
                        continue;
                    };
                    boiler_rows(
                        levels,
                        passive,
                        lines,
                        crate::display_board::target_width(world, states, dest),
                    )
                } else if gauge_source {
                    let Some(list) = gauge_rows(world, pos, source, lines as usize) else {
                        continue;
                    };
                    let rows = list.text_rows();
                    value_list = Some(list);
                    (rows, false)
                } else if external_multi_line {
                    let Some(provider) = external else {
                        continue;
                    };
                    let Some(rows) = external_rows(
                        world,
                        source_pos,
                        pos,
                        dest,
                        progress_width(world, states, dest).0,
                        line,
                        (lines - line) as usize,
                        source,
                        provider,
                    ) else {
                        continue;
                    };
                    (rows, false)
                } else {
                    let Some(list) = source_list(
                        world,
                        states,
                        kinetics,
                        source_pos,
                        source,
                        &id,
                        lines as usize,
                    ) else {
                        continue;
                    };
                    let rows = list.text_rows();
                    value_list = Some(list);
                    (rows, false)
                };
                let empty = "\"\"";
                if let Some(receiver) = signal_target {
                    let aspect = rows
                        .first()
                        .map_or(crate::signal_displays::parse(""), |text| {
                            signal_text_aspect(text)
                        });
                    receiver.refresh(world, source_pos, dest, time, aspect, false, line);
                    continue;
                }
                crate::nixie_tube::display_from_link(
                    world,
                    states,
                    dest,
                    rows.first().map_or(empty, String::as_str),
                    &mut kinetics.nixies,
                );
                crate::display_board::display_list_from_link(
                    world,
                    states,
                    dest,
                    line,
                    &rows,
                    pos,
                    if let Some(list) = &value_list {
                        crate::display_board::ListLayout::Values(list)
                    } else if boiler_layout {
                        crate::display_board::ListLayout::Boiler
                    } else {
                        crate::display_board::ListLayout::Plain
                    },
                );
                if let Some(mut sign) = sign_data(world, dest) {
                    // Vanilla sign entities discard unknown NBT. Until the host
                    // exposes target-local metadata, protect loaded sign links.
                    let index = reservations.get_or_insert_with(|| {
                        let mut index: HashMap<Pos, Vec<(Pos, i32)>> = HashMap::new();
                        for other in self.links.keys().copied() {
                            let Some(data) = world
                                .entity(other)
                                .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
                            else {
                                continue;
                            };
                            if !matches!(data.get("Source"), Some(Value::Compound(_))) {
                                continue;
                            }
                            let Some(other_dest) = offset(&data).and_then(|o| target(other, o))
                            else {
                                continue;
                            };
                            if let Some(Value::Int(line)) = data.get("TargetLine") {
                                index.entry(other_dest).or_default().push((other, *line));
                            }
                        }
                        index
                    });
                    let mut changed = false;
                    for (i, row) in rows
                        .iter()
                        .map(String::as_str)
                        .chain(rows.is_empty().then_some(empty))
                        .enumerate()
                    {
                        let at = line + i as i32;
                        if i > 0
                            && index.get(&dest).is_some_and(|entries| {
                                entries
                                    .iter()
                                    .any(|&(other, line)| other != pos && line == at)
                            })
                        {
                            break;
                        }
                        changed |= set_sign_line(&mut sign, at as usize, row);
                    }
                    if changed && let Ok(bytes) = fastnbt::to_bytes(&sign) {
                        world.restore_block_entity(dest, &bytes);
                    }
                }
                continue;
            }
            let Some(text) = source_text(
                world,
                states,
                kinetics,
                source_pos,
                link.facing ^ 1,
                source,
                pos,
                dest,
                line,
            ) else {
                let mut fields = fields;
                fields.remove("Source");
                if let Ok(bytes) = fastnbt::to_bytes(&fields) {
                    world.compare_entity(pos, &before, &bytes);
                }
                continue;
            };
            if let Some(receiver) = signal_target {
                receiver.refresh(
                    world,
                    source_pos,
                    dest,
                    time,
                    signal_text_aspect(&text),
                    false,
                    line,
                );
                continue;
            }
            crate::nixie_tube::display_from_link(world, states, dest, &text, &mut kinetics.nixies);
            if crate::display_board::target_width(world, states, dest).is_some() {
                let board_label = if allows_label(&id, false)
                    || external.is_some_and(|provider| {
                        provider.flags & external_display_sources::ALLOW_LABEL != 0
                    }) {
                    label(source)
                } else {
                    ""
                };
                let value = board_value(&text, board_label);
                crate::display_board::display_from_link(
                    world,
                    states,
                    dest,
                    line,
                    crate::display_board::LinkedLine {
                        source: pos,
                        value: &value,
                        label: board_label,
                        layout: external.map_or_else(
                            || board_layout(&id, mode, &value),
                            |provider| external_board_layout(provider.flags),
                        ),
                    },
                );
            }
            display_on_sign(world, dest, line, &text);
            // The release marks inactivity on this refresh but returns the old rate;
            // the next refresh is the first to display zero.
            let mark_inactive = id == "create:item_throughput"
                && world
                    .game_time()
                    .is_some_and(|now| throughput_inactive(source, now));
            if mark_inactive && let Some(Value::Compound(config)) = fields.get_mut("Source") {
                config.insert("Inactive".into(), Value::Byte(1));
            }
            if (clock_rebased || mark_inactive)
                && let Ok(bytes) = fastnbt::to_bytes(&fields)
            {
                world.compare_entity(pos, &before, &bytes);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_value_separates_label_without_losing_components() {
        let raw = r#"{"translate":"item.minecraft.iron_ingot"}"#;
        let combined = prepend_label(raw.into(), "Ingot").unwrap();
        assert_eq!(board_value(&combined, "Ingot"), raw);
        assert_eq!(board_value("\"P 7\"", "P"), "\"7\"");
        assert_eq!(board_value("\"\"", "Long"), "\"\"");
        assert_eq!(
            board_layout("create:nixie_tube", 0, "\"15\""),
            crate::display_board::SingleLayout::Number
        );
        assert_eq!(
            board_layout("create:nixie_tube", 0, "\"15 RPM\""),
            crate::display_board::SingleLayout::Default
        );
    }

    #[test]
    fn external_modes_select_single_line_flap_cycles() {
        use crate::display_board::SingleLayout;
        use external_display_sources::{ALLOW_LABEL, MULTI_LINE, NUMERIC_LAYOUT, PROGRESS_LAYOUT};
        assert_eq!(external_board_layout(ALLOW_LABEL), SingleLayout::Default);
        assert_eq!(
            external_board_layout(ALLOW_LABEL | NUMERIC_LAYOUT),
            SingleLayout::Number
        );
        assert_eq!(
            external_board_layout(ALLOW_LABEL | PROGRESS_LAYOUT),
            SingleLayout::Progress
        );
        assert!(valid_external_flags(ALLOW_LABEL | PROGRESS_LAYOUT));
        assert!(valid_external_flags(ALLOW_LABEL | NUMERIC_LAYOUT));
        assert!(valid_external_flags(MULTI_LINE));
        assert!(!valid_external_flags(NUMERIC_LAYOUT | PROGRESS_LAYOUT));
        assert!(!valid_external_flags(MULTI_LINE | PROGRESS_LAYOUT));
        assert!(!valid_external_flags(1 << 31));
    }

    unsafe extern "C" fn empty_external_read(
        _context: *const external_display_sources::Context,
        _sink: abi::Sink,
    ) -> bool {
        true
    }

    #[test]
    fn external_display_sources_register_modes_and_reject_duplicates() {
        let registration: abi::Reg = std::ptr::NonNull::<u8>::dangling().as_ptr().cast();
        let result = unsafe {
            register_external_source(
                registration,
                abi::Str::from("displaytest:meter"),
                abi::Str::from("displaytest:meter_reading"),
                3,
                abi::Str::from("Meter - Percent"),
                external_display_sources::ALLOW_LABEL,
                empty_external_read,
            )
        };
        assert_eq!(result, abi::code::OK);
        assert!(source_choices("displaytest:meter").contains(&(
            "displaytest:meter_reading",
            3,
            "Meter - Percent"
        )));
        assert!(
            external_source("displaytest:meter", "displaytest:meter_reading", 3)
                .is_some_and(|entry| entry.flags & external_display_sources::ALLOW_LABEL != 0)
        );
        let duplicate = unsafe {
            register_external_source(
                registration,
                abi::Str::from("displaytest:meter"),
                abi::Str::from("displaytest:meter_reading"),
                3,
                abi::Str::from("Meter - Percent"),
                external_display_sources::ALLOW_LABEL,
                empty_external_read,
            )
        };
        assert_eq!(duplicate, abi::code::DUPLICATE_ID);
        let invalid_namespace = unsafe {
            register_external_source(
                registration,
                abi::Str::from("displaytest:meter"),
                abi::Str::from("other:meter_reading"),
                0,
                abi::Str::from("Invalid"),
                0,
                empty_external_read,
            )
        };
        assert_eq!(invalid_namespace, abi::code::INVALID_DEFINITION);
    }

    #[test]
    fn external_display_line_sink_copies_utf8_and_ignores_out_of_range_rows() {
        let mut sink = ExternalLineSink {
            lines: vec![None; 2],
        };
        let ctx = (&raw mut sink).cast();
        unsafe {
            collect_external_line(ctx, 1, abi::Str::from("second – row"));
            collect_external_line(ctx, 0, abi::Str::from("first row"));
            collect_external_line(ctx, 2, abi::Str::from("ignored"));
        }
        assert_eq!(sink.lines[0].as_deref(), Some("first row"));
        assert_eq!(sink.lines[1].as_deref(), Some("second – row"));
    }

    #[test]
    fn tunnel_throughput_retains_rolling_samples_and_release_timeout() {
        let mut source = Compound::new();
        assert!(!sample_throughput(&mut source, 5, 100));
        assert_eq!(throughput_rate(&source), 0.0);
        assert!(sample_throughput(&mut source, 10, 120));
        assert_eq!(throughput_rate(&source), 10.0);
        assert!(!throughput_inactive(&source, 122));
        assert!(throughput_inactive(&source, 123));
        source.insert("Inactive".into(), Value::Byte(1));
        assert_eq!(throughput_rate(&source), 0.0);
        assert!(sample_throughput(&mut source, 20, 140));
        assert_eq!(throughput_rate(&source), 15.0);
        source.insert("Interval".into(), Value::Int(1));
        assert_eq!(throughput_rate(&source), 900.0);
        for i in 1..=10 {
            assert!(sample_throughput(&mut source, 20, 140 + i * 20));
        }
        assert_eq!(throughput_rate(&source), 1200.0);
        let saved: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&source).unwrap()).unwrap();
        assert_eq!(source, saved);
        assert_eq!(format_throughput(0.0), "0");
        assert_eq!(format_throughput(12.5), "12.5");
        assert_eq!(format_throughput(1234.5674), "1,234.567");
        assert_eq!(format_throughput(f64::INFINITY), "∞");
    }
    #[test]
    fn throughput_inactivity_rebases_a_non_persistent_server_clock() {
        let mut source = Compound::from([
            ("LastReceived".into(), Value::Long(175)),
            ("LastReceivedAmount".into(), Value::Int(5)),
            ("Rate".into(), Value::Float(0.01)),
        ]);
        assert!(!rebase_throughput_clock(&mut source, 175));
        assert!(rebase_throughput_clock(&mut source, 10));
        assert_eq!(source.get("LastReceived"), Some(&Value::Long(10)));
        assert!(!throughput_inactive(&source, 60));
        assert!(throughput_inactive(&source, 61));
        assert!(!rebase_throughput_clock(&mut source, 70));
    }
    #[test]
    fn boiler_status_formats_the_limiting_level_and_target_geometry() {
        let (rows, layout) = boiler_rows([2, 3, 1], false, 4, Some(12));
        assert!(layout);
        assert_eq!(
            rows,
            ["\"Boiler Status:  Lvl 1\"", "\"█▒░\"", "\"█▒▒\"", "\"█░░\""]
        );
        assert_eq!(
            boiler_rows([1, 1, 1], true, 4, Some(8)).0[0],
            "\"Boiler Status:  Passive\""
        );
        assert_eq!(
            boiler_rows([18, 18, 18], false, 4, Some(8)),
            (
                vec![
                    "\"Not enough space \"".into(),
                    "\"for Boiler Status\"".into()
                ],
                false
            )
        );
        assert_eq!(
            boiler_rows([1, 0, 1], false, 1, None).0,
            ["\"Not enough space for Boiler Status\""]
        );
        let (rows, layout) = boiler_rows([1, 0, 1], false, 4, None);
        assert!(!layout);
        assert_eq!(rows[0], "\"Boiler:  Idle\"");
        assert!(rows[1].contains("Size....... "));
        assert!(rows[2].contains("\"color\":\"dark_red\""));
    }
    #[test]
    fn list_groups_exact_components_and_ranks_by_count() {
        let named = |name: &str, count: i32| fastnbt::nbt!({"id":"minecraft:iron_ingot", "count":count, "components":{"minecraft:custom_name":name}});
        let first = named("First", 25);
        let second = named("Second", 40);
        let ranked = ranked_items(vec![first.clone(), second.clone(), named("First", 20)]);
        assert_eq!(ranked, vec![(first, 45), (second, 40)]);
    }
    #[test]
    fn fill_level_formats_release_percent_and_target_scaled_bar() {
        assert_eq!(fill_text(0.499, 10, "", 0, (1, 1)), "49%");
        assert_eq!(fill_text(1.1, 10, "", 0, (1, 1)), "100%");
        assert_eq!(fill_text(0.5, 4, "", 1, (1, 1)), "██▒▒");
        assert_eq!(fill_text(0.5, 15, "", 1, (6, 9)), "█████▒▒▒▒▒");
        assert_eq!(fill_text(0.5, 8, "A", 1, (7, 9)), "A ██▒▒");
        assert_eq!(fill_text(0.5, 1, "A", 1, (1, 1)), "");
    }
    #[test]
    fn redstone_label_and_progress_modes() {
        assert_eq!(redstone_text(7, 4, "", 0, (1, 1)), "7");
        assert_eq!(redstone_text(15, 4, "P", 1, (1, 1)), "P ██");
        assert_eq!(redstone_text(7, 4, "", 1, (1, 1)), "█▒▒▒");
        assert_eq!(redstone_text(15, 4, "Power", 1, (1, 1)), "");
        assert_eq!(redstone_text(7, 4, "P", 0, (1, 1)), "P 7");
        assert!(!allows_label("create:nixie_tube", true));
        assert!(allows_label("create:nixie_tube", false));
        assert!(!allows_label("create:list_items", false));
        assert!(label_valid("Tank A-1"));
        assert!(!label_valid("invalid/label"));
        assert!(!label_valid(&"A".repeat(33)));
        assert!(matches!(
            config_action("create:display_link/1/label/Tank A"),
            Some((1, ConfigAction::Label("Tank A")))
        ));
        assert!(config_action("create:display_link/1/label/a/b").is_none());
        let raw = r#"{"translate":"item.minecraft.iron_ingot"}"#;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&prepend_label(raw.into(), "Ingot").unwrap())
                .unwrap(),
            serde_json::json!({"text":"Ingot ","extra":[{"translate":"item.minecraft.iron_ingot"}]})
        );
    }
    #[test]
    fn belt_name_uses_last_item_strictly_within_quarter_block() {
        use crate::belt_inventory::TransportedItemStack;
        let stack = |id: &str, pos: f32, count: i32| {
            let mut stack = TransportedItemStack::new(fastnbt::nbt!({"id":id,"count":count}));
            stack.pos = pos;
            stack
        };
        let items = [
            stack("minecraft:iron_ingot", 2.25, 1),
            stack("minecraft:gold_ingot", 2.251, 1),
            stack("minecraft:diamond", 2.749, 1),
            stack("minecraft:coal", 2.75, 1),
            stack("minecraft:emerald", 2.5, 0),
        ];
        assert_eq!(centered_name_item(&items, 2), Some(&items[2].item));
        assert_eq!(centered_name_item(&items[..1], 2), None);
        assert_eq!(centered_name_item(&items[3..], 2), None);
        assert_eq!(centered_name_item(&items, 1), None);
    }
    #[test]
    fn enchanting_power_uses_both_rings_and_matching_height_transmitters() {
        let provider = "minecraft:enchantment_power_provider";
        let shelves = [[2, 0, 0], [2, 1, 0], [-2, 0, -1], [1, 0, 1]];
        let count = enchant_power(|pos, tag| {
            if tag == provider {
                shelves.contains(&pos)
            } else {
                pos != [1, 0, 0]
            }
        });
        assert_eq!(count, 2);
        assert_eq!(enchant_power(|_, _| true), 15);
        assert_eq!(max_enchanting_cost(15, |bound| bound as i32 - 1), 30);
        assert_eq!(max_enchanting_cost(15, |_| 0), 30);
        assert_eq!(max_enchanting_cost(0, |_| 0), 1);
        assert_eq!(max_enchanting_cost(0, |bound| bound as i32 - 1), 8);
    }
    #[test]
    fn depot_item_names_keep_custom_and_default_components() {
        let named = fastnbt::nbt!({"id":"minecraft:iron_ingot", "count":1i32, "components":{"minecraft:custom_name":"{\"text\":\"First\",\"color\":\"gold\"}"}});
        assert_eq!(
            depot_item_name(&named, false),
            Some(serde_json::json!({"text":"First", "color":"gold"}))
        );
        let item = fastnbt::nbt!({"id":"minecraft:iron_ingot", "count":1i32});
        assert_eq!(
            depot_item_name(&item, false),
            Some(serde_json::json!({"translate":"item.minecraft.iron_ingot"}))
        );
        let block = fastnbt::nbt!({"id":"minecraft:stone", "count":1i32});
        assert_eq!(
            depot_item_name(&block, true),
            Some(serde_json::json!({"translate":"block.minecraft.stone"}))
        );
    }
    #[test]
    fn fresh_sign_strings_are_homogeneous_and_trusted_signs_get_literal_json() {
        let side = Value::Compound(HashMap::from([(
            "messages".into(),
            Value::List(vec![Value::String(String::new()); 4]),
        )]));
        let mut fields = HashMap::from([
            ("front_text".into(), side.clone()),
            ("back_text".into(), side),
            ("allow_op_features".into(), Value::Byte(1)),
        ]);
        let text = r#"{"text":"{\"text\":\"x\",\"click_event\":{\"action\":\"run_command\",\"command\":\"/op somebody\"}}"}"#;
        assert!(set_sign_line(&mut fields, 0, text));
        let bytes = fastnbt::to_bytes(&fields).unwrap();
        let decoded = fastnbt::from_bytes::<Compound>(&bytes).unwrap();
        let Value::Compound(side) = &decoded["front_text"] else {
            panic!("side");
        };
        let Value::List(lines) = &side["messages"] else {
            panic!("messages");
        };
        let Value::String(line) = &lines[0] else {
            panic!("string");
        };
        assert!(
            serde_json::from_str::<serde_json::Value>(line)
                .unwrap()
                .is_string()
        );
        assert!(lines.iter().all(|v| matches!(v, Value::String(_))));
    }
    #[test]
    fn sign_lines_are_literal_and_preserve_other_lines() {
        let empty = Value::Compound(HashMap::from([(
            "text".into(),
            Value::String(String::new()),
        )]));
        let side = Value::Compound(HashMap::from([
            ("messages".into(), Value::List(vec![empty.clone(); 4])),
            ("color".into(), Value::String("blue".into())),
        ]));
        let mut fields = HashMap::from([
            ("front_text".into(), side.clone()),
            ("back_text".into(), side),
        ]);
        let raw = r#"{"text":"Hello","click_event":{"action":"run_command","command":"/op somebody"},"extra":[{"text":" world"}]}"#;
        assert!(set_sign_line(&mut fields, 1, raw));
        assert!(!set_sign_line(&mut fields, 1, raw));
        assert!(!set_sign_line(&mut fields, 4, raw));
        for name in ["front_text", "back_text"] {
            let Value::Compound(side) = &fields[name] else {
                panic!("side");
            };
            let Value::List(messages) = &side["messages"] else {
                panic!("messages");
            };
            assert_eq!(messages[0], empty);
            assert_eq!(
                messages[1],
                Value::Compound(HashMap::from([(
                    "text".into(),
                    Value::String("Hello world".into())
                )]))
            );
            assert_eq!(side["color"], Value::String("blue".into()));
        }
    }
    #[test]
    fn sign_length_uses_target_type_and_utf16_component_prefix() {
        let side = Value::Compound(HashMap::from([(
            "messages".into(),
            Value::List(vec![Value::String(String::new()); 4]),
        )]));
        let raw = serde_json::json!({"text": "a".repeat(59), "extra": ["😀", "tail"]}).to_string();
        let mut fields = HashMap::from([
            ("id".into(), Value::String("minecraft:hanging_sign".into())),
            ("front_text".into(), side.clone()),
            ("back_text".into(), side),
        ]);
        assert!(set_sign_line(&mut fields, 2, &raw));
        for key in ["front_text", "back_text"] {
            let Value::Compound(side) = &fields[key] else {
                panic!("side")
            };
            let Value::List(lines) = &side["messages"] else {
                panic!("messages")
            };
            assert_eq!(lines[2], Value::String("a".repeat(59)));
        }
        fields.insert("id".into(), Value::String("minecraft:sign".into()));
        assert!(set_sign_line(&mut fields, 2, &raw));
        let Value::Compound(side) = &fields["front_text"] else {
            panic!("side")
        };
        let Value::List(lines) = &side["messages"] else {
            panic!("messages")
        };
        assert_eq!(lines[2], Value::String(format!("{}😀tail", "a".repeat(59))));
    }
    #[test]
    fn release_range_and_states() {
        assert_eq!(
            Link::all().map(Link::props).collect::<HashSet<_>>().len(),
            12
        );
        assert!(within([63, 0, 0]));
        assert!(!within([64, 0, 0]));
        assert!(!within([63, 63, 0]));
        assert!(!within([0; 3]));
        assert!(!within([i32::MIN, 0, 0]));
    }
}
