//! A semaphore follows the first Train Signal reached along its pole.
use std::{
    collections::HashMap,
    fs,
    io::Read,
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_displays::{self, BlockDisplay, BlockDisplays},
    content::{self, Block, Content, ContentEvent, Placement, State, World},
    interaction::{BlockUseResult, UseBlock},
    services::create_tracks::SignalAspect,
    tags::{self, Tags},
};
use serde::Deserialize;

use super::hardware::{property, state_at};

pub(super) const ID: &str = "railways:semaphore";
const SIGNAL: &str = "create:track_signal";
const POLES: &str = "railways:semaphore_poles";
const RANGE: i32 = 16;
const LAZY_TICK: u64 = 10;
const FACING: [&str; 4] = ["north", "east", "south", "west"];
const MODEL_BLOCK: &str = "railways:semaphore_display";
const MODELS: [&str; 11] = [
    "red_arm",
    "red_arm_flipped",
    "red_arm_down",
    "red_arm_flipped_down",
    "yellow_arm",
    "yellow_arm_flipped",
    "yellow_arm_down",
    "yellow_arm_flipped_down",
    "red_lamp",
    "yellow_lamp",
    "white_lamp",
];

#[derive(Default, Deserialize)]
#[serde(default)]
struct ServerConfig {
    semaphores: Config,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    simplified_placement: bool,
    flip_yellow_order: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            simplified_placement: true,
            flip_yellow_order: false,
        }
    }
}

static CONFIG: LazyLock<Config> = LazyLock::new(|| {
    let Ok(file) = fs::File::open("config/railways-server.toml") else {
        return Config::default();
    };
    let mut text = String::new();
    if file.take(64 * 1024).read_to_string(&mut text).is_err() {
        return Config::default();
    }
    match toml::from_str::<ServerConfig>(&text) {
        Ok(config) => config.semaphores,
        Err(error) => {
            moddedmc_api::warn(&format!("Could not load railways-server.toml: {error}"));
            Config::default()
        }
    }
});

#[derive(Clone, Copy)]
struct Mount {
    facing: usize,
    flipped: bool,
    full: bool,
    upside_down: bool,
}

impl Mount {
    fn parse(selector: &str) -> Option<Self> {
        let (id, props) = selector.strip_suffix(']')?.split_once('[')?;
        if id != ID {
            return None;
        }
        let facing = property(props, "facing")?;
        Some(Self {
            facing: FACING.iter().position(|&value| value == facing)?,
            flipped: property(props, "flipped") == Some("true"),
            full: property(props, "full") == Some("true"),
            upside_down: property(props, "upside_down") == Some("true"),
        })
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!(
            "{ID}[facing={},flipped={},full={},upside_down={}]",
            FACING[self.facing], self.flipped, self.full, self.upside_down
        ))
    }

    fn display(self, position: Pos, pitch: f32, lamp: Option<bool>) -> BlockDisplay {
        let yaw = -(self.facing as f32) * std::f32::consts::FRAC_PI_2;
        let (sy, cy) = (yaw * 0.5).sin_cos();
        let (sx, cx) = (pitch * 0.5).sin_cos();
        let (sin_y, cos_y) = yaw.sin_cos();
        let (sin_x, cos_x) = pitch.sin_cos();
        let translation = if let Some(clear) = lamp {
            let y = match (self.upside_down, clear) {
                (false, false) => 0.75,
                (false, true) => 0.4375,
                (true, false) => 0.25,
                (true, true) => 0.5625,
            };
            let z = if clear { 0.4375 } else { 0.375 };
            [sin_y * z, y - 0.5, cos_y * z]
        } else {
            let z = (sin_x + cos_x) * -0.5;
            [
                -0.5 * cos_y + sin_y * z,
                (sin_x - cos_x) * 0.5,
                0.5 * sin_y + cos_y * z,
            ]
        };
        BlockDisplay {
            position: [position.x, position.y, position.z].map(|axis| f64::from(axis) + 0.5),
            translation,
            rotation: [cy * sx, sy * cx, -sy * sx, cy * cx],
            scale: [1.0; 3],
            transform_interpolation: 1,
            position_interpolation: 0,
            brightness: if lamp.is_some() { 0xF000F0 } else { -1 },
        }
    }
}

#[derive(Clone, Copy)]
struct Connection {
    signal: Pos,
    distant: bool,
}

#[derive(Default)]
struct Semaphore {
    search_up: bool,
    connection: Option<Connection>,
    clear: bool,
    progress: f32,
    arm: Display,
    lamp: Display,
}

#[derive(Default)]
struct Display {
    entity: i32,
    state: u32,
}

impl Display {
    fn show(&mut self, world: World<'_>, api: BlockDisplays, state: u32, pose: &BlockDisplay) {
        if self.entity != 0 {
            if self.state != state && !api.set_state(world, self.entity, state) {
                self.remove(world, api);
            }
            if self.entity != 0 && !api.update(world, self.entity, pose) {
                self.remove(world, api);
            }
        }
        if self.entity == 0 {
            self.entity = api.spawn(world, state, pose).unwrap_or_default();
        }
        self.state = state;
    }

    fn remove(&mut self, world: World<'_>, api: BlockDisplays) {
        if self.entity != 0 {
            api.remove(world, self.entity);
            self.entity = 0;
        }
    }
}

static WORLDS: Mutex<Option<HashMap<usize, HashMap<Pos, Semaphore>>>> = Mutex::new(None);
static DISPLAY_STATES: OnceLock<[Option<u32>; MODELS.len()]> = OnceLock::new();
static STATES: OnceLock<Vec<(u32, Mount)>> = OnceLock::new();

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties = MODELS.map(|model| format!("part={model}"));
    let models = MODELS.map(|model| format!("railways:block/semaphore/{model}"));
    let states = std::array::from_fn::<_, { MODELS.len() }, _>(|index| State {
        properties: &properties[index],
        physical: "minecraft:stone",
        model: &models[index],
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: MODEL_BLOCK,
            display_name: "Semaphore Display",
            item_model: "minecraft:item/air",
            entity: "",
            states: &states,
        },
        None,
    )?;
    content.set_block_itemless(registry, MODEL_BLOCK, None)
}

fn mount(content: Content, state: u32) -> Option<Mount> {
    STATES
        .get_or_init(|| {
            super::release_hardware::BLOCKS
                .iter()
                .find(|block| block.id == ID)
                .into_iter()
                .flat_map(|block| block.states)
                .filter_map(|variant| {
                    let selector = format!("{ID}[{}]", variant.properties);
                    Some((content.state(&selector)?, Mount::parse(&selector)?))
                })
                .collect()
        })
        .iter()
        .find_map(|&(registered, mount)| (registered == state).then_some(mount))
}

pub(super) fn place(args: &Placement<'_>, content: Content) -> Option<u32> {
    let facing = ((args.yaw / 90.0 + 0.5).floor() as i32 + 2).rem_euclid(4) as usize;
    let sideways =
        (args.yaw.to_radians() - (facing as f32 - 2.0) * std::f32::consts::FRAC_PI_2).sin();
    Mount {
        facing,
        flipped: sideways < 0.0,
        full: false,
        upside_down: !CONFIG.simplified_placement && args.face == 1,
    }
    .state(content)
}

fn offset(pos: Pos, dy: i32) -> Pos {
    Pos {
        y: pos.y.saturating_add(dy),
        ..pos
    }
}

fn block_at(world: World<'_>, content: Content, pos: Pos) -> Option<String> {
    content.describe_state(state_at(world, pos)?)
}

fn block_name(state: &str) -> &str {
    state.split_once('[').map_or(state, |(id, _)| id)
}

fn find_signal(
    world: World<'_>,
    content: Content,
    tags: Tags,
    position: Pos,
    up: bool,
    normal_yellow_order: bool,
    cached_directions: &HashMap<Pos, bool>,
) -> Option<Connection> {
    let step = if up { 1 } else { -1 };
    let mut other_arm = false;
    for distance in 1..=RANGE {
        let signal = offset(position, distance * step);
        let selector = block_at(world, content, signal)?;
        let id = block_name(&selector);
        if id == SIGNAL {
            let search_from_signal = up && normal_yellow_order;
            let distant = !other_arm
                && !search_from_signal
                && (1..=RANGE - distance)
                    .map_while(|away| {
                        let pos = offset(position, -away * step);
                        Some((pos, block_at(world, content, pos)?))
                    })
                    .take_while(|(pos, selector)| {
                        let id = block_name(selector);
                        (id == ID && cached_directions.get(pos).copied().unwrap_or_default() == up)
                            || tags.contains("block", POLES, id)
                    })
                    .any(|(_, selector)| block_name(&selector) == ID);
            return Some(Connection { signal, distant });
        }
        if id == ID {
            if other_arm {
                return None;
            }
            other_arm = true;
        } else if !tags.contains("block", POLES, id) {
            return None;
        }
    }
    None
}

impl Semaphore {
    fn tick(
        &mut self,
        world: World<'_>,
        position: Pos,
        mount: Mount,
        time: u64,
        content: Content,
        runtime: (BlockDisplays, &HashMap<Pos, bool>),
    ) {
        let (api, cached_directions) = runtime;
        let Ok(tags) = tags::require() else { return };
        if time.is_multiple_of(LAZY_TICK) || self.connection.is_none() {
            for direction in [self.search_up, !self.search_up] {
                self.connection = find_signal(
                    world,
                    content,
                    tags,
                    position,
                    direction,
                    !mount.upside_down || !CONFIG.flip_yellow_order,
                    cached_directions,
                );
                if self.connection.is_some() {
                    self.search_up = direction;
                    break;
                }
            }
        }
        let distant = self.connection.is_some_and(|link| link.distant);
        let aspect = self
            .connection
            .zip(super::TRACKS.get())
            .map_or(SignalAspect::Invalid, |(link, tracks)| {
                tracks.signal_aspect(world, link.signal)
            });
        let clear = aspect == SignalAspect::Green || (aspect == SignalAspect::Yellow && !distant);
        if clear != self.clear {
            self.progress = f32::from(self.clear);
            self.clear = clear;
        }
        let target = f32::from(clear);
        let old = self.progress;
        self.progress += (target - self.progress).clamp(-0.05, 0.05);
        let bounce = if clear {
            self.progress
        } else {
            1.0 - self.progress
        };
        let rest = if bounce < 0.3 {
            1.0 - (bounce / 0.3).powi(2)
        } else {
            let t = (bounce - 0.3) / 0.7;
            let oscillation = (-4.0 * t).exp() * (3.0 * std::f32::consts::PI * t).sin();
            ((oscillation * oscillation + 0.01).sqrt() - 0.1) / 3.0
        };
        let displayed = if clear { 1.0 - rest } else { rest };
        let arm_index = usize::from(distant) * 4
            + usize::from(mount.upside_down) * 2
            + usize::from(mount.flipped);
        let states = DISPLAY_STATES.get_or_init(|| {
            MODELS.map(|model| content.state(&format!("{MODEL_BLOCK}[part={model}]")))
        });
        if let Some(state) = states[arm_index]
            && (old != self.progress || self.arm.entity == 0 || self.arm.state != state)
        {
            let pitch = displayed * if mount.upside_down { -0.78 } else { 0.78 };
            self.arm
                .show(world, api, state, &mount.display(position, pitch, None));
        }
        let lamp = if displayed > 0.8 {
            Some(10)
        } else if displayed < 0.2 && (aspect != SignalAspect::Invalid || time % 40 < 3) {
            Some(8 + usize::from(distant))
        } else {
            None
        };
        if let Some(state) = lamp.and_then(|index| states[index]) {
            if self.lamp.entity == 0 || self.lamp.state != state {
                self.lamp.show(
                    world,
                    api,
                    state,
                    &mount.display(position, 0.0, Some(lamp == Some(10))),
                );
            }
        } else {
            self.lamp.remove(world, api);
        }
    }
}

pub(super) fn events(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let (Ok(content), Ok(displays)) = (content::require(), block_displays::require()) else {
        return;
    };
    let mut worlds = WORLDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let semaphores = worlds
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    for event in events {
        if !matches!(
            event.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        if event.reason != content::UNLOADED
            && let Some(placed) = mount(content, event.state)
        {
            if event.reason == content::STATE_CHANGED && mount(content, event.previous).is_none() {
                propagate_orientation(world, content, event.position, placed.upside_down);
            }
            let semaphore = semaphores.entry(event.position).or_default();
            semaphore.arm.remove(world, displays);
            semaphore.lamp.remove(world, displays);
        } else if let Some(mut semaphore) = semaphores.remove(&event.position) {
            semaphore.arm.remove(world, displays);
            semaphore.lamp.remove(world, displays);
        }
    }
    let directions = semaphores
        .iter()
        .map(|(&pos, semaphore)| (pos, semaphore.search_up))
        .collect();
    for (&position, semaphore) in semaphores {
        if let Some(mount) = state_at(world, position).and_then(|state| mount(content, state)) {
            semaphore.tick(
                world,
                position,
                mount,
                time,
                content,
                (displays, &directions),
            );
        }
    }
}

fn propagate_orientation(world: World<'_>, content: Content, position: Pos, upside_down: bool) {
    let Ok(tags) = tags::require() else {
        return;
    };
    for step in [-1, 1] {
        for distance in 1..=RANGE {
            let pos = offset(position, distance * step);
            let Some(state) = state_at(world, pos) else {
                break;
            };
            if let Some(mut arm) = mount(content, state) {
                if arm.upside_down != upside_down {
                    arm.upside_down = upside_down;
                    if let Some(next) = arm.state(content) {
                        world.compare_state(pos, state, next);
                    }
                }
            } else if !content
                .describe_state(state)
                .is_some_and(|selector| tags.contains("block", POLES, block_name(&selector)))
            {
                break;
            }
        }
    }
}

#[derive(Deserialize)]
struct HeldItem {
    id: String,
}

pub(super) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item || context.sneaking {
        return None;
    }
    let content = content::require().ok()?;
    let mut mount = mount(content, context.state)?;
    let item: HeldItem = fastnbt::from_bytes(&context.stack.read()?).ok()?;
    if item.id != "create:wrench" {
        return None;
    }
    if !context.player.is_some_and(|player| player.may_build()) {
        return Some(BlockUseResult::Fail);
    }
    let was_upside_down = mount.upside_down;
    let hit = [2, 5, 3, 4].iter().position(|&face| face == context.face);
    match hit {
        Some(hit) if hit == mount.facing => mount.flipped = !mount.flipped,
        Some(hit) if (hit + 2) % 4 == mount.facing && CONFIG.simplified_placement => {
            mount.upside_down = !mount.upside_down;
        }
        Some(hit) => mount.facing = hit,
        None => mount.facing = (mount.facing + if context.face == 1 { 1 } else { 3 }) % 4,
    }
    let next_state = mount.state(content)?;
    Some(
        if context
            .world
            .compare_state(context.position, context.state, next_state)
        {
            if mount.upside_down != was_upside_down {
                propagate_orientation(context.world, content, context.position, mount.upside_down);
            }
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        },
    )
}
