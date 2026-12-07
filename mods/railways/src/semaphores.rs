//! A semaphore follows the first Train Signal reached along its pole.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, Placement, World},
    interaction::{BlockUseResult, UseBlock},
    services::{self, create_signal_displays, create_tracks::SignalAspect},
    stacks::{self, Displays, ItemDisplay},
    tags::{self, Tags},
};
use serde::Deserialize;

use super::{
    hardware::{property, state_at},
    server_config::CONFIG,
};

pub(super) const ID: &str = "railways:semaphore";
const SIGNAL: &str = "create:track_signal";
const POLES: &str = "railways:semaphore_poles";
const RANGE: i32 = 16;
const LAZY_TICK: u64 = 10;
const FACING: [&str; 4] = ["north", "east", "south", "west"];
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

    fn display(self, position: Pos, pitch: f32, lamp: Option<bool>) -> ItemDisplay {
        let yaw = -(self.facing as f32) * std::f32::consts::FRAC_PI_2;
        let (sy, cy) = (yaw * 0.5).sin_cos();
        let (sx, cx) = (pitch * 0.5).sin_cos();
        let (sin_y, cos_y) = yaw.sin_cos();
        let offset = if let Some(clear) = lamp {
            let y = match (self.upside_down, clear) {
                (false, false) => 0.75,
                (false, true) => 0.4375,
                (true, false) => 0.25,
                (true, true) => 0.5625,
            };
            let z = if clear { 0.4375 } else { 0.375 };
            [sin_y * z, y - 0.5, cos_y * z]
        } else {
            [0.0; 3]
        };
        let center = [position.x, position.y, position.z];
        ItemDisplay {
            position: std::array::from_fn(|i| f64::from(center[i]) + 0.5 + f64::from(offset[i])),
            rotation: [cy * sx, sy * cx, -sy * sx, cy * cx],
            scale: if lamp.is_some() { 1.0625 } else { 1.0 },
            context: 0,
            interpolation: 1,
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
    override_signal: Option<RemoteSignal>,
    clear: bool,
    progress: f32,
    arm: Display,
    lamp: Display,
}

#[derive(Clone, Copy)]
struct RemoteSignal {
    signal: Option<Pos>,
    aspect: SignalAspect,
    distant: bool,
    expires: u64,
}

type RemoteSignals = HashMap<(usize, Pos), RemoteSignal>;
static REMOTE_SIGNALS: Mutex<Option<RemoteSignals>> = Mutex::new(None);

pub(super) fn register_signal_display(
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    create_signal_displays::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(
            registry,
            ID,
            "railways:track_signal_source",
            "Train Signal",
            receive_signal,
        )
}

unsafe extern "C" fn receive_signal(raw: *const create_signal_displays::Context) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: the provider lends a live context for this synchronous callback.
        let Some(ctx) = (unsafe { raw.as_ref() }) else {
            return false;
        };
        if ctx.size < std::mem::size_of::<create_signal_displays::Context>() || ctx.lifetime == 0 {
            return false;
        }
        // SAFETY: the context contains a world borrowed for this callback only.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                let Ok(content) = content::require() else {
                    return false;
                };
                if state_at(world, ctx.target)
                    .and_then(|state| mount(content, state))
                    .is_none()
                {
                    return false;
                }
                let aspect = match ctx.aspect {
                    1 => SignalAspect::Red,
                    2 => SignalAspect::Yellow,
                    3 => SignalAspect::Green,
                    _ => SignalAspect::Invalid,
                };
                let mut pending = REMOTE_SIGNALS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.get_or_insert_with(HashMap::new).insert(
                    (world.id(), ctx.target),
                    RemoteSignal {
                        signal: ctx.direct.then_some(ctx.source),
                        aspect,
                        distant: ctx.distant,
                        expires: ctx.tick.saturating_add(u64::from(ctx.lifetime)),
                    },
                );
                true
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct Display {
    entity: i32,
    model: usize,
}

impl Display {
    fn show(&mut self, world: World<'_>, api: Displays, model: usize, pose: &ItemDisplay) {
        let stack = || {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:item_model": format!("railways:moddedmc/parts/semaphore/{}", MODELS[model]),
                    "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
                }
            })).ok()
        };
        if self.entity != 0 {
            if self.model != model
                && !stack().is_some_and(|stack| api.set_item(world, self.entity, &stack))
            {
                self.remove(world, api);
            }
            if self.entity != 0 && !api.update(world, self.entity, pose) {
                self.remove(world, api);
            }
        }
        if self.entity == 0 {
            self.entity = stack()
                .and_then(|stack| api.spawn_item(world, &stack, pose))
                .unwrap_or_default();
        }
        self.model = model;
    }

    fn remove(&mut self, world: World<'_>, api: Displays) {
        if self.entity != 0 {
            api.remove(world, self.entity);
            self.entity = 0;
        }
    }
}

static WORLDS: Mutex<Option<HashMap<usize, HashMap<Pos, Semaphore>>>> = Mutex::new(None);
static STATES: OnceLock<Vec<(u32, Mount)>> = OnceLock::new();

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
        upside_down: !CONFIG.semaphores.simplified_placement && args.face == 1,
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

fn distant_search_origin(
    position: Pos,
    signal: Pos,
    up: bool,
    normal_yellow_order: bool,
    other_arm: bool,
) -> Option<Pos> {
    // On the released mod, a signal above the pole with constant yellow
    // ordering reverses which of the two arms is the distant signal. Search
    // back from that signal rather than from the lower semaphore itself.
    let search_from_signal = up && normal_yellow_order;
    (other_arm == search_from_signal).then_some(if search_from_signal { signal } else { position })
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
            let distant =
                distant_search_origin(position, signal, up, normal_yellow_order, other_arm)
                    .is_some_and(|origin| {
                        (1..=RANGE - distance)
                            .map_while(|away| {
                                let pos = offset(origin, -away * step);
                                Some((pos, block_at(world, content, pos)?))
                            })
                            .take_while(|(pos, selector)| {
                                let id = block_name(selector);
                                (id == ID
                                    && cached_directions.get(pos).copied().unwrap_or_default()
                                        == up)
                                    || tags.contains("block", POLES, id)
                            })
                            .any(|(_, selector)| block_name(&selector) == ID)
                    });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distant_arm_order_follows_signal_direction_and_mount_configuration() {
        let position = Pos { x: 0, y: 10, z: 0 };
        let above = offset(position, 4);
        let below = offset(position, -4);
        // Signal below: the nearest arm searches upwards for its partner.
        assert_eq!(
            distant_search_origin(position, below, false, true, false),
            Some(position)
        );
        assert_eq!(
            distant_search_origin(position, below, false, true, true),
            None
        );
        // Signal above, normal order: the farther arm searches down from
        // the signal to find the nearer danger arm.
        assert_eq!(
            distant_search_origin(position, above, true, true, false),
            None
        );
        assert_eq!(
            distant_search_origin(position, above, true, true, true),
            Some(above)
        );
        // Signal above, flipped yellow ordering: nearest arm is distant.
        assert_eq!(
            distant_search_origin(position, above, true, false, false),
            Some(position)
        );
        assert_eq!(
            distant_search_origin(position, above, true, false, true),
            None
        );
    }
}

impl Semaphore {
    fn tick(
        &mut self,
        world: World<'_>,
        position: Pos,
        mount: Mount,
        time: u64,
        content: Content,
        runtime: (Displays, &HashMap<Pos, bool>),
    ) {
        let (api, cached_directions) = runtime;
        let Ok(tags) = tags::require() else { return };
        if self
            .override_signal
            .is_some_and(|signal| time >= signal.expires)
        {
            self.override_signal = None;
            self.connection = None;
        }
        if self.override_signal.is_none()
            && (time.is_multiple_of(LAZY_TICK) || self.connection.is_none())
        {
            for direction in [self.search_up, !self.search_up] {
                self.connection = find_signal(
                    world,
                    content,
                    tags,
                    position,
                    direction,
                    !mount.upside_down || !CONFIG.semaphores.flip_yellow_order,
                    cached_directions,
                );
                if self.connection.is_some() {
                    self.search_up = direction;
                    break;
                }
            }
        }
        let (distant, aspect) = if let Some(remote) = self.override_signal.as_mut() {
            if let Some(signal) = remote.signal
                && let Some(tracks) = super::TRACKS.get()
                && state_at(world, signal).is_some_and(|state| {
                    content
                        .describe_state(state)
                        .is_some_and(|desc| desc.split('[').next() == Some(SIGNAL))
                })
            {
                remote.aspect = tracks.signal_aspect(world, signal);
            }
            (remote.distant, remote.aspect)
        } else {
            (
                self.connection.is_some_and(|link| link.distant),
                self.connection
                    .zip(super::TRACKS.get())
                    .map_or(SignalAspect::Invalid, |(link, tracks)| {
                        tracks.signal_aspect(world, link.signal)
                    }),
            )
        };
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
        if old != self.progress || self.arm.entity == 0 || self.arm.model != arm_index {
            let pitch = displayed * if mount.upside_down { -0.78 } else { 0.78 };
            self.arm
                .show(world, api, arm_index, &mount.display(position, pitch, None));
        }
        let lamp = if displayed > 0.8 {
            Some(10)
        } else if displayed < 0.2 && (aspect != SignalAspect::Invalid || time % 40 < 3) {
            Some(8 + usize::from(distant))
        } else {
            None
        };
        if let Some(model) = lamp {
            if self.lamp.entity == 0 || self.lamp.model != model {
                self.lamp.show(
                    world,
                    api,
                    model,
                    &mount.display(position, 0.0, Some(model == 10)),
                );
            }
        } else {
            self.lamp.remove(world, api);
        }
    }
}

pub(super) fn events(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let (Ok(content), Ok(displays)) = (content::require(), stacks::require_displays()) else {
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
    if let Some(pending) = REMOTE_SIGNALS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_mut()
    {
        pending.retain(|&(id, position), remote| {
            if id != world.id() {
                return remote.expires > time;
            }
            if remote.expires > time
                && let Some(semaphore) = semaphores.get_mut(&position)
            {
                semaphore.override_signal = Some(*remote);
            }
            false
        });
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
        Some(hit) if (hit + 2) % 4 == mount.facing && CONFIG.semaphores.simplified_placement => {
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
