use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::LazyLock,
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, ScheduledBlock},
    content::{self, Content, ContentEvent, NeighborShape, World},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::Participant,
    player_transactions::SlotEdit,
    services::create_contraption::{self, Movement, Offer, Replacement},
};

use super::hardware::{property, state_at};

const PREFIX: &str = "railways:smokestack_";
const EXTENSION: &str = "_extension";
const MAX_EXTENSIONS: i32 = 7;
const SOUL_BASES: &str = "minecraft:soul_fire_base_blocks";
const STATIONARY: [&str; 5] = [
    "railways:smokestack_long",
    "railways:smokestack_coalburner",
    "railways:smokestack_oilburner",
    "railways:smokestack_streamlined",
    "railways:smokestack_woodburner",
];
static RNG: LazyLock<RandomState> = LazyLock::new(RandomState::new);
const DYES: [&str; 16] = [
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

type Tag = HashMap<String, Value>;

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    block_ticks::require()?;
    create_contraption::require()?;
    moddedmc_api::effects::require()?.require_custom_particles()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ticks = block_ticks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in STATIONARY {
        ticks.register::<SmokeTick>(registry, id)?;
    }
    let hooks = create_contraption::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for block in super::release_hardware::BLOCKS {
        let id = block.id;
        if entity_type(id).is_empty() {
            continue;
        }
        if !hooks.declare(id, transform, |_world, _position, _positions| {}) {
            return Err(RegistrationError::InvalidDefinition);
        }
        if id != "railways:smokestack_diesel" && !hooks.declare_movement(id, moving_smoke) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    Ok(())
}

fn transform(offer: Offer<'_>) -> Option<Replacement> {
    let content = content::require().ok()?;
    let selector = content.describe_state(offer.state)?;
    let (id, properties) = split(&selector)?;
    let mut state = offer.state;
    if offer.axis == 1 && offer.turns != 0 {
        let rotated = if let Some(facing) = property(properties, "facing") {
            let directions = ["north", "east", "south", "west"];
            directions
                .iter()
                .position(|&direction| direction == facing)
                .map(|at| {
                    with_property(
                        properties,
                        "facing",
                        directions[(at + usize::from(offer.turns)) % 4],
                    )
                })
        } else if offer.turns % 2 == 1 {
            property(properties, "axis")
                .map(|axis| with_property(properties, "axis", if axis == "x" { "z" } else { "x" }))
        } else {
            None
        };
        if let Some(rotated) = rotated {
            state = content.state(&format!("{id}[{rotated}]"))?;
        }
    }
    Some(Replacement {
        state,
        nbt: offer.nbt.to_vec(),
    })
}

fn moving_smoke(world: World<'_>, motion: Movement<'_>) {
    let Some(time) = world.game_time() else {
        return;
    };
    let pulse = RNG.hash_one((motion.center.map(f64::to_bits), time));
    let speed = motion
        .displacement
        .iter()
        .map(|axis| axis * axis)
        .sum::<f64>()
        .sqrt();
    let chance = (100.0 + speed * 1000.0).powi(2) / 640_000.0;
    if f64::from(pulse as u16) > chance * f64::from(u16::MAX) {
        return;
    }
    let Ok(content) = content::require() else {
        return;
    };
    let Some(selector) = content.describe_state(motion.state) else {
        return;
    };
    let Some((id, props)) = split(&selector) else {
        return;
    };
    if property(props, "enabled") != Some("true") {
        return;
    }
    let y = match id {
        "railways:smokestack_coalburner" => 1.0,
        "railways:smokestack_oilburner" => 0.4,
        "railways:smokestack_streamlined" => 0.2,
        "railways:smokestack_woodburner" => 0.25,
        _ => 0.625,
    };
    let data = fastnbt::from_bytes::<Tag>(motion.nbt).unwrap_or_default();
    let height = match data.get("height") {
        Some(Value::Int(height)) => f64::from(*height) * 0.5,
        _ => 0.0,
    };
    let size = if pulse >> 62 == 0 { "small" } else { "medium" };
    let position =
        std::array::from_fn(|axis| motion.center[axis] + motion.up[axis] * (y + height - 0.5));
    if let Ok(effects) = moddedmc_api::effects::require() {
        effects.custom_particles(
            world,
            &format!("railways:stack_puff/{size}/{}", smoke_color(&data)),
            position,
            motion.up.map(|axis| axis * 0.023),
            1.0,
            0,
            64.0,
        );
    }
}

struct SmokeTick;

const MAX_SMOKE_STATE_CACHE: usize = 4096;

type SmokeStateCache = std::collections::HashMap<u32, Option<(Box<str>, Box<str>)>>;
static ENABLED_SMOKE_STATES: std::sync::LazyLock<std::sync::Mutex<SmokeStateCache>> =
    std::sync::LazyLock::new(Default::default);
type SmokeExtensionCache = std::collections::HashMap<u32, Option<(Box<str>, bool)>>;
static SMOKE_EXTENSION_STATES: std::sync::LazyLock<std::sync::Mutex<SmokeExtensionCache>> =
    std::sync::LazyLock::new(Default::default);

impl ScheduledBlock for SmokeTick {
    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Ok(content) = content::require() else {
            return;
        };
        let cached = {
            let mut cache = ENABLED_SMOKE_STATES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = cache.get(&state) {
                entry.clone()
            } else {
                let value = content.describe_state(state).and_then(|selector| {
                    let (id, properties) = split(&selector)?;
                    (property(properties, "enabled") == Some("true"))
                        .then(|| (id.into(), properties.into()))
                });
                if cache.len() >= MAX_SMOKE_STATE_CACHE {
                    cache.clear();
                }
                cache.insert(state, value.clone());
                value
            }
        };
        if let Some((id, properties)) = cached {
            let pulse = RNG.hash_one((pos, world.game_time()));
            if pulse % 100 < 11 {
                stationary_smoke(world, content, pos, &id, &properties, pulse);
            }
            schedule_smoke(world, pos);
        }
    }
}

fn schedule_smoke(world: World<'_>, pos: Pos) {
    if let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, 1);
    }
}

fn stationary_smoke(
    world: World<'_>,
    content: Content,
    pos: Pos,
    id: &str,
    props: &str,
    pulse: u64,
) {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    let Ok(data) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
        return;
    };
    let Ok(effects) = moddedmc_api::effects::require() else {
        return;
    };
    let [y_offset, spread_x, spread_y, spread_z] = match id {
        "railways:smokestack_long" => [0.625, 0.3, 2.0, 0.3],
        "railways:smokestack_coalburner" => [1.0, 0.3, 2.0, 0.3],
        "railways:smokestack_oilburner" => [0.4, 0.2, 0.2, 0.2],
        "railways:smokestack_streamlined" => [0.2, 0.25, 0.2, 0.25],
        "railways:smokestack_woodburner" => [0.25, 0.3, 2.0, 0.3],
        _ => return,
    };
    let offset = height_offset(world, content, pos, id, props);
    let color = smoke_color(&data);
    let count = 2 + ((pulse >> 8) & 1);
    for index in 0..count {
        let sample = RNG.hash_one((pulse, index));
        let roll = |shift: u32| f64::from((sample >> shift) as u16) / f64::from(u16::MAX);
        let size = if (sample >> 48) % 3 == 0 {
            "small"
        } else {
            "medium"
        };
        let position = [
            f64::from(pos.x) + 0.5 + roll(0) * spread_x * (2.0 * roll(8) - 1.0),
            f64::from(pos.y) + y_offset + 0.5 + offset + roll(16) * spread_y,
            f64::from(pos.z) + 0.5 + roll(32) * spread_z * (2.0 * roll(40) - 1.0),
        ];
        effects.custom_particles(
            world,
            &format!("railways:stack_puff/{size}/{color}"),
            position,
            [0.0, 0.015, 0.0],
            1.0,
            0,
            64.0,
        );
    }
}

fn smoke_color(data: &Tag) -> &'static str {
    let dye = match data.get("color") {
        Some(Value::Int(dye)) => usize::try_from(*dye)
            .ok()
            .and_then(|index| DYES.get(index))
            .copied(),
        _ => None,
    };
    dye.unwrap_or(if data.get("isSoul") == Some(&Value::Byte(1)) {
        "soul"
    } else {
        "default"
    })
}

fn update_height(world: World<'_>, content: Content, position: Pos, id: &str, props: &str) {
    let height = (height_offset(world, content, position, id, props) * 2.0) as i32;
    let Some(before) = world.entity_snapshot(position) else {
        return;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&before.nbt) else {
        return;
    };
    let previous = data
        .get("height")
        .and_then(|value| {
            if let Value::Int(height) = value {
                Some(*height)
            } else {
                None
            }
        })
        .unwrap_or_default();
    if height == previous {
        return;
    }
    if height == 0 {
        data.remove("height");
    } else {
        data.insert("height".to_owned(), Value::Int(height));
    }
    if let Ok(bytes) = fastnbt::to_bytes(&data) {
        world.compare_entity(position, &before, &bytes);
    }
}

fn extension_info(content: Content, state: u32) -> Option<(Box<str>, bool)> {
    let mut cache = SMOKE_EXTENSION_STATES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(entry) = cache.get(&state) {
        return entry.clone();
    }
    let value = content.describe_state(state).and_then(|selector| {
        let (extension, props) = split(&selector)?;
        let base = extension.strip_suffix(EXTENSION)?;
        Some((Box::from(base), property(props, "part") == Some("single")))
    });
    if cache.len() >= MAX_SMOKE_STATE_CACHE {
        cache.clear();
    }
    cache.insert(state, value.clone());
    value
}

fn height_offset(world: World<'_>, content: Content, pos: Pos, id: &str, props: &str) -> f64 {
    let mut height = match property(props, "part") {
        Some("double" | "segment") => 0.5,
        _ => return 0.0,
    };
    for index in 1..=MAX_EXTENSIONS {
        let Some((base, single)) = vertical(pos, index)
            .and_then(|pos| state_at(world, pos))
            .and_then(|state| extension_info(content, state))
        else {
            break;
        };
        if base.as_ref() != id {
            break;
        }
        height += if single { 0.5 } else { 1.0 };
    }
    height
}

pub(super) fn is_stack(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn is_extension(id: &str) -> bool {
    is_stack(id) && id.ends_with(EXTENSION)
}

pub(super) fn entity_type(id: &str) -> &str {
    if is_stack(id) && !is_extension(id) {
        id
    } else {
        ""
    }
}

pub(super) fn properties(id: &str, appearance: &str) -> Vec<String> {
    if !is_stack(id) {
        return vec![appearance.to_owned()];
    }
    if is_extension(id) {
        return [false, true]
            .map(|wet| format!("{appearance},waterlogged={wet}"))
            .to_vec();
    }
    let mut states = Vec::with_capacity(8);
    for wet in [false, true] {
        for powered in [false, true] {
            for enabled in [true, false] {
                states.push(format!(
                    "{appearance},enabled={enabled},powered={powered},waterlogged={wet}"
                ));
            }
        }
    }
    states
}

pub(super) fn placement_properties(
    world: World<'_>,
    pos: Pos,
    id: &str,
    appearance: &str,
) -> String {
    if !is_stack(id) {
        return appearance.to_owned();
    }
    let wet = world.fluid_id(pos).as_deref() == Some("minecraft:water");
    if is_extension(id) {
        return format!("{appearance},waterlogged={wet}");
    }
    let powered = world.has_neighbor_signal(pos);
    format!(
        "{appearance},enabled={},powered={powered},waterlogged={wet}",
        !powered
    )
}

fn split(selector: &str) -> Option<(&str, &str)> {
    selector.strip_suffix(']')?.split_once('[')
}

fn with_property(properties: &str, key: &str, value: &str) -> String {
    let replacement = format!("{key}={value}");
    properties
        .split(',')
        .map(|field| {
            if field.split_once('=').is_some_and(|(name, _)| name == key) {
                replacement.as_str()
            } else {
                field
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub(super) fn events(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(content) = content::require() else {
        return;
    };
    for event in events {
        if !matches!(
            event.reason,
            content::NEIGHBOR_CHANGED | content::STATE_CHANGED | content::LOADED
        ) {
            continue;
        }
        let Some(state) = state_at(world, event.position) else {
            continue;
        };
        let Some(selector) = content.describe_state(state) else {
            continue;
        };
        let Some((id, properties)) = split(&selector) else {
            continue;
        };
        if !is_stack(id) {
            continue;
        }
        if is_extension(id) {
            if let Some((root, state)) = root(world, content, event.position, id)
                && let Some(selector) = content.describe_state(state)
                && let Some((id, props)) = split(&selector)
            {
                update_height(world, content, root, id, props);
            }
            continue;
        }
        if property(properties, "part").is_some() {
            update_height(world, content, event.position, id, properties);
        }
        if STATIONARY.contains(&id) && property(properties, "enabled") == Some("true") {
            schedule_smoke(world, event.position);
        }
        if event.reason != content::NEIGHBOR_CHANGED {
            continue;
        }
        let powered = world.has_neighbor_signal(event.position);
        let (signal, enabled) = if powered {
            ("true", "false")
        } else {
            ("false", "true")
        };
        if property(properties, "powered") != Some(signal) {
            let properties = with_property(properties, "enabled", enabled);
            let properties = with_property(&properties, "powered", signal);
            if let Some(next) = content.state(&format!("{id}[{properties}]")) {
                world.compare_state(event.position, state, next);
            }
        }
    }
}

pub(super) fn neighbor_shape(update: NeighborShape<'_>) -> Option<u32> {
    if update.direction > 1 || update.neighbor_state == content::UNLOADED_STATE {
        return None;
    }
    let content = content::require().ok()?;
    let selector = content.describe_state(update.state)?;
    let (id, properties) = split(&selector)?;
    if !is_stack(id) {
        return None;
    }
    let part = property(properties, "part")?;
    let neighbor = content.describe_state(update.neighbor_state)?;
    let (neighbor_id, neighbor_props) = split(&neighbor).unwrap_or((&neighbor, ""));
    match update.direction {
        1 => {
            let connected = if is_extension(id) {
                neighbor_id == id
            } else {
                neighbor_id.strip_suffix(EXTENSION) == Some(id)
            };
            let next = match (part, connected) {
                ("segment", false) => "double",
                ("single" | "double", true) => "segment",
                _ => return None,
            };
            content.state(&format!(
                "{id}[{}]",
                with_property(properties, "part", next)
            ))
        }
        0 if is_extension(id) => {
            let connected = (neighbor_id == id || id.strip_suffix(EXTENSION) == Some(neighbor_id))
                && matches!(property(neighbor_props, "part"), Some("double" | "segment"));
            if connected {
                None
            } else if property(properties, "waterlogged") == Some("true") {
                content.state("minecraft:water")
            } else {
                content.state("minecraft:air")
            }
        }
        _ => None,
    }
}

fn vertical(position: Pos, delta: i32) -> Option<Pos> {
    Some(Pos {
        y: position.y.checked_add(delta)?,
        ..position
    })
}

fn root(world: World<'_>, content: Content, mut pos: Pos, id: &str) -> Option<(Pos, u32)> {
    let base = id.strip_suffix(EXTENSION)?;
    for _ in 0..MAX_EXTENSIONS {
        pos = vertical(pos, -1)?;
        let state = state_at(world, pos)?;
        let selector = content.describe_state(state)?;
        let (below, _) = split(&selector)?;
        if below == base {
            return Some((pos, state));
        }
        if below != id {
            break;
        }
    }
    None
}

pub(super) fn use_block(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let content = content::require().ok()?;
    let click = content.describe_state(context.state)?;
    let (clicked, _) = split(&click)?;
    if !is_stack(clicked) {
        return None;
    }
    let player = context.player.filter(|player| player.may_build())?;
    let world = context.world;
    let (pos, state) = if is_extension(clicked) {
        root(world, content, context.position, clicked)?
    } else {
        (context.position, context.state)
    };
    let selector = content.describe_state(state)?;
    let (id, properties) = split(&selector)?;
    let held = context.stack.read();
    let item = held
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Tag>(bytes).ok());
    let held_id = item.as_ref().and_then(|item| match item.get("id") {
        Some(Value::String(id)) => Some(id.as_str()),
        _ => None,
    });
    if held_id == Some("create:wrench") {
        return None;
    }
    if let Some(part) = property(properties, "part")
        && let Some(style) = property(properties, "style")
        && held_id == Some(&style_item(id, style))
    {
        extend(world, content, pos, state, id, properties, part);
        return Some(BlockUseResult::Success);
    }
    if id != "railways:smokestack_diesel" {
        let dye = held_id
            .and_then(|id| id.strip_prefix("minecraft:"))
            .and_then(|name| name.strip_suffix("_dye"))
            .and_then(|name| DYES.iter().position(|&dye| dye == name));
        let soul = held_id.is_some_and(|held| {
            matches!(held, "minecraft:soul_sand" | "minecraft:soul_soil")
                || moddedmc_api::tags::require()
                    .is_ok_and(|tags| tags.contains("item", SOUL_BASES, held))
        });
        if dye.is_some() || soul || context.sneaking {
            let before = world.entity_snapshot(pos)?;
            let mut after = fastnbt::from_bytes::<Tag>(&before.nbt).ok()?;
            let original = after.clone();
            if let Some(dye) = dye {
                if after.get("color") != Some(&Value::Int(dye as i32)) {
                    after.insert("color".into(), Value::Int(dye as i32));
                    after.insert("isSoul".into(), Value::Byte(0));
                }
            } else {
                after.remove("color");
                after.insert("isSoul".into(), Value::Byte(i8::from(soul)));
            }
            if after == original {
                if !context.creative && (dye.is_some() || soul) {
                    context.stack.shrink(1);
                }
                return Some(BlockUseResult::Success);
            }
            let after = fastnbt::to_bytes(&after).ok()?;
            let applied = if context.creative || (dye.is_none() && !soul) {
                world.compare_entity(pos, &before, &after)
            } else {
                let mut item = item?;
                let count = context.stack.count();
                let replacement = if count > 1 {
                    item.insert(
                        "count".to_owned(),
                        Value::Int(i32::try_from(count - 1).ok()?),
                    );
                    fastnbt::to_bytes(&item).ok()?
                } else {
                    Vec::new()
                };
                let slot = if context.main_hand {
                    player.player_selected_slot()?
                } else {
                    40
                };
                moddedmc_api::multi_entity_cas::require_player()
                    .ok()?
                    .compare_player(
                        world,
                        player,
                        &[SlotEdit {
                            slot,
                            expected: held.as_deref()?,
                            replacement: &replacement,
                        }],
                        &[Participant {
                            position: pos,
                            expected: &before,
                            replacement: &after,
                        }],
                        None,
                    )
            };
            return Some(if applied {
                BlockUseResult::Success
            } else {
                BlockUseResult::Fail
            });
        }
    }
    let enabled = if property(properties, "enabled") == Some("true") {
        "false"
    } else {
        "true"
    };
    let next = content.state(&format!(
        "{id}[{}]",
        with_property(properties, "enabled", enabled)
    ))?;
    Some(if world.compare_state(pos, state, next) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn style_item(id: &str, style: &str) -> String {
    if style == "steel" {
        return id.to_owned();
    }
    format!("{id}_{style}")
}

fn extend(
    world: World<'_>,
    content: Content,
    pos: Pos,
    state: u32,
    id: &str,
    properties: &str,
    part: &str,
) -> Option<()> {
    if part == "single" {
        let next = content.state(&format!(
            "{id}[{}]",
            with_property(properties, "part", "double")
        ))?;
        world.compare_state(pos, state, next);
        return Some(());
    }
    let extension = format!("{id}{EXTENSION}");
    for height in 1..=MAX_EXTENSIONS {
        let position = vertical(pos, height)?;
        let state = state_at(world, position)?;
        let selector = content.describe_state(state)?;
        if let Some((below, fields)) = split(&selector)
            && below == extension
        {
            if property(fields, "part") == Some("single") {
                let next = content.state(&format!(
                    "{extension}[{}]",
                    with_property(fields, "part", "double")
                ))?;
                world.compare_state(position, state, next);
                return Some(());
            }
            continue;
        }
        if !matches!(
            selector.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            return None;
        }
        let default_part = if id == "railways:smokestack_woodburner" {
            "double"
        } else {
            "single"
        };
        let style = property(properties, "style")?;
        let mut extension_properties =
            format!("part={default_part},style={style},waterlogged=false");
        for orientation in ["axis", "facing"] {
            if let Some(value) = property(properties, orientation) {
                extension_properties.push_str(&format!(",{orientation}={value}"));
            }
        }
        let next = content.state(&format!("{extension}[{extension_properties}]"))?;
        world.compare_transition(
            content::BlockUpdate {
                position,
                state: next,
                flags: content::UPDATE_ALL,
            },
            state,
            None,
        );
        return Some(());
    }
    None
}
