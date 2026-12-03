//! Create's Peculiar and Haunted Bells: mounts, redstone edges and timed ringing.
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
    mobs::{self, Mobs, MobsExtension},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, ENTITIES, StateIds,
    belt_tunnel::{read, shift},
    directed_detector::{clockwise, orientation},
    display_model::ModelDisplay,
    kinetics::face_axis,
    steam_engine::{compose, spin},
};

const RING_DURATION: u8 = 74;
const RECHARGE: u8 = 65;
const EFFECT_TICKS: u8 = 20;
const DISTANCE: u8 = 10;
const LAYER_TICKS: u8 = 6;
const WAITING_TICKS: i16 = 100;
const HELD_DISTANCE: u8 = 3;
const HELD_RECHARGE: i64 = 8;
const HELD_WARMUP: u8 = 10;
const WARMUP_EXPIRY: Duration = Duration::from_millis(250);
static MOBS: OnceLock<Mobs> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Peculiar,
    Haunted,
}
impl Kind {
    const ALL: [Self; 2] = [Self::Peculiar, Self::Haunted];
    fn id(self) -> &'static str {
        match self {
            Self::Peculiar => "create:peculiar_bell",
            Self::Haunted => "create:haunted_bell",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Peculiar => "Peculiar Bell",
            Self::Haunted => "Haunted Bell",
        }
    }
    fn part(self) -> &'static str {
        match self {
            Self::Peculiar => "create:moddedmc/parts/peculiar_bell/bell",
            Self::Haunted => "create:moddedmc/parts/haunted_bell/bell",
        }
    }
    fn sound(self) -> (&'static str, f32, f32) {
        match self {
            Self::Peculiar => ("create:peculiar_bell_use", 2.0, 0.94),
            Self::Haunted => ("create:haunted_bell_use", 4.0, 1.0),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mount {
    Floor,
    Ceiling,
    SingleWall,
    DoubleWall,
}
impl Mount {
    const ALL: [Self; 4] = [
        Self::Floor,
        Self::Ceiling,
        Self::SingleWall,
        Self::DoubleWall,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Floor => "floor",
            Self::Ceiling => "ceiling",
            Self::SingleWall => "single_wall",
            Self::DoubleWall => "double_wall",
        }
    }
    fn wall(self) -> bool {
        matches!(self, Self::SingleWall | Self::DoubleWall)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Bell {
    kind: Kind,
    mount: Mount,
    facing: u8,
    powered: bool,
}
impl Bell {
    fn all(kind: Kind) -> impl Iterator<Item = Self> {
        Mount::ALL.into_iter().flat_map(move |mount| {
            (2..6).flat_map(move |facing| {
                [false, true].map(move |powered| Self {
                    kind,
                    mount,
                    facing,
                    powered,
                })
            })
        })
    }
    fn props(self) -> String {
        format!(
            "attachment={},facing={},powered={}",
            self.mount.name(),
            DIRECTIONS[self.facing as usize],
            self.powered
        )
    }
    fn id(self, c: Content) -> Option<u32> {
        c.state(&format!("{}[{}]", self.kind.id(), self.props()))
    }
    fn yaw(self) -> i16 {
        match self.facing {
            2 => 0,
            3 => 180,
            4 => 270,
            _ => 90,
        }
    }
    fn shape(self) -> [ShapeBox; 2] {
        // Release shapes are authored facing south, unlike the model's north default.
        let (min, max) = match self.mount {
            Mount::Floor => ([0, 0, 5], [16, 11, 11]),
            Mount::Ceiling => ([0, 5, 5], [16, 16, 11]),
            Mount::SingleWall => ([5, 5, 8], [11, 11, 16]),
            Mount::DoubleWall => ([5, 5, 0], [11, 11, 16]),
        };
        let (min, max) = match self.facing {
            3 => (min, max),
            2 => (
                [16 - max[0], min[1], 16 - max[2]],
                [16 - min[0], max[1], 16 - min[2]],
            ),
            4 => ([16 - max[2], min[1], min[0]], [16 - min[2], max[1], max[0]]),
            _ => ([min[2], min[1], 16 - max[0]], [max[2], max[1], 16 - min[0]]),
        };
        [
            ShapeBox { min, max },
            ShapeBox {
                min: [3, 1, 3],
                max: [13, 13, 13],
            },
        ]
    }
    fn can_ring(self, side: u8, height: f32) -> bool {
        (2..6).contains(&side)
            && height <= 0.8124
            && ((face_axis(side) == face_axis(self.facing)) != self.mount.wall())
    }
    fn support(world: World<'_>, pos: Pos, side: u8) -> bool {
        world.face_sturdy(shift(pos, side), side ^ 1)
    }
    fn viable(self, world: World<'_>, pos: Pos) -> Option<Self> {
        match self.mount {
            Mount::Floor => Self::support(world, pos, 0).then_some(self),
            Mount::Ceiling => Self::support(world, pos, 1).then_some(self),
            Mount::SingleWall | Mount::DoubleWall => {
                let first = Self::support(world, pos, self.facing);
                let other = Self::support(world, pos, self.facing ^ 1);
                match (first, other) {
                    (true, true) => Some(Self {
                        mount: Mount::DoubleWall,
                        ..self
                    }),
                    (true, false) => Some(Self {
                        mount: Mount::SingleWall,
                        ..self
                    }),
                    (false, true) => Some(Self {
                        mount: Mount::SingleWall,
                        facing: self.facing ^ 1,
                        ..self
                    }),
                    _ => None,
                }
            }
        }
    }
}
fn converted(kind: Kind, world: World<'_>, pos: Pos) -> Kind {
    if kind == Kind::Peculiar
        && CONTENT
            .get()
            .and_then(|c| c.describe_state(read(world, shift(pos, 0))))
            .is_some_and(|id| {
                matches!(
                    id.split('[').next(),
                    Some("minecraft:soul_fire" | "minecraft:soul_campfire")
                )
            })
    {
        Kind::Haunted
    } else {
        kind
    }
}
pub(crate) fn register(c: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for kind in Kind::ALL {
        let rows: Vec<_> = Bell::all(kind)
            .map(|s| {
                (
                    s,
                    s.props(),
                    format!("minecraft:bell[{}]", s.props()),
                    format!(
                        "{}_{}",
                        kind.id().replace("create:", "create:block/"),
                        s.mount.name()
                    ),
                    s.shape(),
                )
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(s, properties, physical, model, shape)| State {
                properties,
                physical,
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                orientation: orientation(0, s.yaw()),
                shape,
            })
            .collect();
        c.add_block(
            registry,
            &Block {
                id: kind.id(),
                display_name: kind.name(),
                entity: kind.id(),
                item_model: &kind.id().replace("create:", "create:item/"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}
pub(crate) fn add_states(c: Content, states: &mut StateIds) {
    for kind in Kind::ALL {
        for s in Bell::all(kind) {
            states.add(c, kind.id(), &s.props(), None);
            if let Some(id) = s.id(c) {
                states.large_bells.insert(id, s);
            }
        }
    }
}
pub(crate) fn place(args: Placement<'_>, s: Bell) -> Option<u32> {
    let pos = args.position;
    let world = args.world;
    let horizontal = crate::nearest_looking_direction(args.yaw, 0.0);
    // The host's native placement selector must return a state of the item
    // being placed. Convert after placement, keeping its chosen attachment.
    let kind = s.kind;
    let facing = if args.face < 2 { horizontal } else { args.face };
    let mount = match args.face {
        0 => Mount::Floor,
        1 => Mount::Ceiling,
        2..=5 => Mount::SingleWall,
        _ => return None,
    };
    let base = Bell {
        kind,
        mount,
        facing,
        powered: false,
    };
    let placed = base
        .viable(world, pos)
        .or_else(|| {
            Bell {
                mount: Mount::Floor,
                facing: horizontal,
                ..base
            }
            .viable(world, pos)
        })
        .or_else(|| {
            Bell {
                mount: Mount::Ceiling,
                facing: horizontal,
                ..base
            }
            .viable(world, pos)
        })?;
    placed.id(*CONTENT.get()?)
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    #[serde(rename = "EffectTicks")]
    effect: u8,
    #[serde(rename = "moddedmc:RingTicks")]
    age: u8,
    #[serde(
        rename = "moddedmc:RingingDirection",
        skip_serializing_if = "Option::is_none"
    )]
    direction: Option<u8>,
}
impl Data {
    fn load(world: World<'_>, pos: Pos) -> Self {
        let mut d = world
            .entity(pos)
            .and_then(|b| fastnbt::from_bytes::<Self>(&b).ok())
            .unwrap_or_default();
        d.effect = d.effect.min(EFFECT_TICKS);
        d.direction = d
            .direction
            .filter(|s| (2..6).contains(s) && d.age < RING_DURATION);
        d
    }
    fn save(self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|b| world.set_entity(pos, &b))
    }
    fn start(&mut self, kind: Kind, side: u8) -> bool {
        if kind == Kind::Haunted && self.direction.is_some() && self.age < RECHARGE {
            return false;
        }
        self.direction = Some(side);
        self.age = 0;
        if kind == Kind::Haunted {
            self.effect = EFFECT_TICKS;
        }
        true
    }
    fn tick(&mut self) {
        if self.direction.is_some() {
            self.age = self.age.saturating_add(1);
            if self.age >= RING_DURATION {
                self.direction = None;
                self.age = 0;
            }
        }
        self.effect = self.effect.saturating_sub(1);
    }
}
#[derive(Default)]
struct Runtime {
    kind: Option<Kind>,
    data: Data,
    display: ModelDisplay,
    dirty: bool,
}
struct Pulse {
    center: Pos,
    remaining: i16,
    distance: u8,
    added: Vec<Pos>,
}
impl Pulse {
    fn new(center: Pos, distance: u8) -> Self {
        Self {
            center,
            remaining: i16::from(distance * LAYER_TICKS),
            distance,
            added: Vec::new(),
        }
    }

    fn finished(&self) -> bool {
        self.remaining <= -WAITING_TICKS
    }

    // Empty geometric layers are skipped in the same tick. Occupancy is not
    // released until the post-expansion waiting interval finishes.
    fn tick(
        &mut self,
        occupied: &mut HashSet<Pos>,
        mut eligible: impl FnMut(Pos) -> bool,
        mut emit: impl FnMut(Pos),
    ) {
        self.remaining -= 1;
        if self.remaining < 0 || self.remaining % i16::from(LAYER_TICKS) != 0 {
            return;
        }
        loop {
            let index = usize::try_from(
                i16::from(self.distance) - 1 - self.remaining / i16::from(LAYER_TICKS),
            )
            .expect("pulse layer within its radius");
            let mut any = false;
            for &[x, y, z] in &layers()[index] {
                let p = Pos {
                    x: self.center.x + x,
                    y: self.center.y + y,
                    z: self.center.z + z,
                };
                if !eligible(p) {
                    continue;
                }
                any = true;
                if occupied.insert(p) {
                    self.added.push(p);
                    emit(p);
                }
            }
            if any || self.remaining == 0 {
                break;
            }
            self.remaining -= i16::from(LAYER_TICKS);
        }
    }
}

struct Warmup {
    last_seen: Instant,
    remaining: u8,
}

impl Warmup {
    fn tick(&mut self, now: Instant, game_time: i64) -> bool {
        if now.duration_since(self.last_seen) >= WARMUP_EXPIRY {
            self.remaining = HELD_WARMUP;
        }
        self.last_seen = now;
        let first = self.remaining == 1;
        self.remaining = self.remaining.saturating_sub(1);
        // The release uses != 0 rather than == 0 for its repeating gate.
        self.remaining == 0 && (first || game_time % HELD_RECHARGE != 0)
    }
}
// The movement actor runs before the level's stationary bell tick. Transfer
// short pulses to the same effect scheduler, independent of disassembly.
static MOUNTED_PULSES: Mutex<Vec<(usize, Pos)>> = Mutex::new(Vec::new());

pub(crate) fn mounted_pulse(world: World<'_>, center: Pos) {
    let mut pulses = MOUNTED_PULSES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if pulses.len() < 4096 {
        pulses.push((world.id(), center));
    }
}
#[derive(Default)]
pub(crate) struct Active {
    bells: HashMap<Pos, Runtime>,
    pulses: Vec<Pulse>,
    occupied: HashSet<Pos>,
    held: HashMap<[u8; 16], Warmup>,
}

impl Active {
    fn pulse(&mut self, center: Pos, distance: u8) {
        if self.pulses.len() < 4096 {
            self.pulses.push(Pulse::new(center, distance));
        }
    }

    fn held_pulses(&mut self, world: World<'_>, time: u64) {
        let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
            return;
        };
        let now = Instant::now();
        let game_time = world.game_time().unwrap_or(time as i64);
        self.held
            .retain(|_, warmup| now.duration_since(warmup.last_seen) < WARMUP_EXPIRY);
        for id in entities.players(world) {
            entities.with_entity(world, id, |player| {
                if player.flags() & ENTITY_ALIVE == 0
                    || !mobs.game_mode(player).is_some_and(|mode| mode != 3)
                {
                    return;
                }
                let holding = player
                    .player_selected_slot()
                    .and_then(|slot| player.player_inventory_item(slot))
                    .as_deref()
                    == Some(Kind::Haunted.id())
                    || player.player_inventory_item(40).as_deref() == Some(Kind::Haunted.id());
                if !holding {
                    return;
                }
                let (Some(uuid), Some(view)) = (mobs.uuid(player), player.view()) else {
                    return;
                };
                let warmup = self.held.entry(uuid).or_insert(Warmup {
                    last_seen: now,
                    remaining: HELD_WARMUP,
                });
                if warmup.tick(now, game_time) {
                    let [x, y, z] = view.position.map(|n| n.floor() as i32);
                    self.pulse(Pos { x, y, z }, HELD_DISTANCE);
                }
            });
        }
    }
}

fn sound(world: World<'_>, pos: Pos, name: &str, volume: f32, pitch: f32) {
    if let Some(e) = EFFECTS.get() {
        e.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            name,
            SOUND_BLOCKS,
            volume,
            pitch,
        );
    }
}
fn ring(world: World<'_>, pos: Pos, s: Bell, side: u8, active: &mut Active) -> bool {
    let runtime = active.bells.entry(pos).or_insert_with(|| Runtime {
        kind: Some(s.kind),
        data: Data::load(world, pos),
        ..Runtime::default()
    });
    let mut next = runtime.data;
    if !next.start(s.kind, side) || !next.save(world, pos) {
        return false;
    }
    runtime.data = next;
    runtime.dirty = true;
    let (name, vol, pitch) = s.kind.sound();
    sound(world, pos, name, vol, pitch);
    if s.kind == Kind::Haunted {
        active.pulse(pos, DISTANCE);
    }
    true
}
pub(crate) fn use_block(context: &UseBlock<'_>, s: Bell, active: &mut Active) -> BlockUseResult {
    if !context.main_hand || !s.can_ring(context.face, context.hit[1]) {
        return BlockUseResult::Pass;
    }
    if ring(context.world, context.position, s, context.face, active) {
        if let (Some(mobs), Some(player)) = (MOBS.get(), context.player) {
            mobs.award_stat(player, "minecraft:custom", "minecraft:bell_ring", 1);
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}
fn write(world: World<'_>, pos: Pos, s: Bell) -> bool {
    CONTENT.get().and_then(|&c| s.id(c)).is_some_and(|state| {
        world.write(&[BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
    })
}
pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    active: &mut Active,
    event: &ContentEvent,
) {
    let pos = event.position;
    let Some(&s) = states
        .large_bells
        .get(&read(world, pos))
        .filter(|_| event.reason != content::UNLOADED)
    else {
        if let Some(mut old) = active.bells.remove(&pos) {
            old.display.clear(world);
        }
        return;
    };
    let previous_kind = states.large_bells.get(&event.previous).map(|old| old.kind);
    let new_block = event.reason == content::STATE_CHANGED
        && states
            .large_bells
            .get(&event.state)
            .is_some_and(|new| new.kind == s.kind)
        && previous_kind != Some(s.kind);
    let runtime = active.bells.entry(pos).or_default();
    if runtime.kind != Some(s.kind) || (new_block && previous_kind.is_none()) {
        runtime.data = Data::load(world, pos);
        if new_block && s.kind == Kind::Haunted {
            let mut next = runtime.data;
            next.effect = EFFECT_TICKS;
            if next.save(world, pos) {
                runtime.data = next;
            }
        }
        runtime.kind = Some(s.kind);
    }
    runtime.dirty = true;
    if event.reason == content::NEIGHBOR_CHANGED || new_block {
        let kind = converted(s.kind, world, pos);
        let mut next = if event.reason == content::NEIGHBOR_CHANGED {
            let Some(next) = s.viable(world, pos) else {
                // Do not destroy a bell just because its supporting chunk is unloaded.
                if (0..6).any(|side| read(world, shift(pos, side)) == content::UNLOADED_STATE) {
                    return;
                }
                world.destroy(pos, true);
                return;
            };
            next
        } else {
            s
        };
        next.kind = kind;
        if event.reason == content::NEIGHBOR_CHANGED {
            next.powered = world.has_neighbor_signal(pos);
        }
        if next != s {
            if !write(world, pos, next) {
                return;
            }
            if kind != s.kind {
                sound(world, pos, "create:haunted_bell_convert", 1.0, 1.0);
                if let Some(e) = EFFECTS.get() {
                    e.particles(
                        world,
                        "minecraft:soul_fire_flame",
                        [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                        [0.2; 3],
                        0.1,
                        20,
                    );
                }
                // Conversion creates a new block entity; the Peculiar Bell's
                // swing is not the new Haunted Bell's cooldown or ring.
                runtime.kind = Some(kind);
                runtime.data = Data {
                    effect: EFFECT_TICKS,
                    ..Data::default()
                };
                runtime.data.save(world, pos);
            }
            if next.powered && !s.powered {
                let direction = if next.mount.wall() {
                    clockwise(next.facing, 1)
                } else {
                    next.facing
                };
                ring(world, pos, next, direction, active);
            }
        }
    }
}
fn swing(age: u8) -> f32 {
    let t = f32::from(age) / 1.5;
    1.2 * (t / std::f32::consts::PI).sin() / (2.5 + t / 3.0)
}
fn transform(pos: Pos, s: Bell, d: Data) -> ItemDisplay {
    let yaw = f32::from((s.yaw() + 180 + if s.mount.wall() { 90 } else { 0 }) % 360);
    let base = spin(1, yaw.to_radians());
    let rotation = d.direction.map_or(base, |dir| {
        let axis = clockwise(dir, 1) ^ 1;
        let sign = if axis.is_multiple_of(2) { -1.0 } else { 1.0 };
        compose(
            spin(usize::from(face_axis(axis)), swing(d.age) * sign),
            base,
        )
    });
    ItemDisplay {
        position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
        rotation,
        scale: 1.0,
        context: 0,
        interpolation: 1,
    }
}
fn layers() -> &'static Vec<Vec<[i32; 3]>> {
    static LAYERS: OnceLock<Vec<Vec<[i32; 3]>>> = OnceLock::new();
    LAYERS.get_or_init(|| {
        let mut layers = vec![vec![]; usize::from(DISTANCE)];
        let radius = i32::from(DISTANCE);
        for x in -radius..=radius {
            for y in -radius..=radius {
                for z in -radius..=radius {
                    let dist = f64::from(x * x + y * y + z * z).sqrt().round().max(1.0) as usize;
                    if dist <= layers.len() {
                        layers[dist - 1].push([x, y, z]);
                    }
                }
            }
        }
        layers
    })
}
fn soul_spawn_position(world: World<'_>, p: Pos) -> bool {
    world.face_sturdy(shift(p, 0), 1)
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
        && world.collision_shape(p).is_some_and(|boxes| {
            boxes.iter().all(|b| {
                b.max[0] <= 0.4
                    || b.min[0] >= 0.6
                    || b.max[1] <= 0.0
                    || b.min[1] >= 0.75
                    || b.max[2] <= 0.4
                    || b.min[2] >= 0.6
            })
        })
}

fn soul_particles(world: World<'_>, p: Pos) {
    // Vanilla-client soul particles approximate the original client-only
    // custom SoulParticle; test block light rather than sky brightness.
    if world.raw_brightness(p, 15) == Some(0)
        && let Some(e) = EFFECTS.get()
    {
        e.particles(
            world,
            "minecraft:soul",
            [p.x, p.y, p.z].map(|v| f64::from(v) + 0.5),
            [0.0; 3],
            0.0,
            1,
        );
    }
}
pub(crate) fn tick(world: World<'_>, states: &StateIds, active: &mut Active, time: u64) {
    MOUNTED_PULSES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|(id, center)| {
            if *id == world.id() {
                active.pulse(*center, HELD_DISTANCE);
                false
            } else {
                true
            }
        });
    active.held_pulses(world, time);
    for pulse in &mut active.pulses {
        pulse.tick(
            &mut active.occupied,
            |p| soul_spawn_position(world, p),
            |p| soul_particles(world, p),
        );
    }
    active.pulses.retain(|pulse| {
        if pulse.finished() {
            for pos in &pulse.added {
                active.occupied.remove(pos);
            }
            false
        } else {
            true
        }
    });
    active.bells.retain(|&pos, runtime| {
        let Some(&s) = states.large_bells.get(&read(world, pos)) else {
            runtime.display.clear(world);
            return false;
        };
        let previous = runtime.data;
        if runtime.data.direction.is_some() || runtime.data.effect > 0 {
            runtime.data.tick();
            if !runtime.data.save(world, pos) {
                runtime.data = previous;
            }
            runtime.dirty = true;
        }
        if runtime.data.effect > 0
            && time.is_multiple_of(4)
            && let Some(e) = EFFECTS.get()
        {
            e.particles(
                world,
                "minecraft:soul",
                [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                [0.3, 0.0, 0.3],
                0.04,
                1,
            );
        }
        if runtime.dirty || time.is_multiple_of(40) {
            runtime
                .display
                .show(world, s.kind.part(), &transform(pos, s, runtime.data));
            runtime.dirty = false;
        }
        true
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states_and_strike_axes() {
        for kind in Kind::ALL {
            assert_eq!(
                Bell::all(kind)
                    .map(Bell::props)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                32
            );
            for bell in Bell::all(kind) {
                assert!(!bell.can_ring(1, 0.5));
                assert!(!bell.can_ring(bell.facing, 0.82));
                assert_eq!(bell.can_ring(bell.facing, 0.5), !bell.mount.wall());
                assert_eq!(
                    bell.can_ring(clockwise(bell.facing, 1), 0.5),
                    bell.mount.wall()
                );
            }
        }
    }
    #[test]
    fn haunted_recharge_and_peculiar_retrigger() {
        let mut d = Data::default();
        assert!(d.start(Kind::Haunted, 2));
        for _ in 0..64 {
            d.tick();
        }
        assert!(!d.start(Kind::Haunted, 3));
        d.tick();
        assert!(d.start(Kind::Haunted, 3));
        assert_eq!(d.effect, 20);
        for _ in 0..74 {
            d.tick();
        }
        assert!(d.direction.is_none());
        assert!(d.start(Kind::Peculiar, 2));
        assert!(d.start(Kind::Peculiar, 4));
        assert_eq!(d.direction, Some(4));
    }
    #[test]
    fn pulse_shells_are_unique_and_bounded() {
        let mut seen = std::collections::HashSet::new();
        for (idx, layer) in layers().iter().enumerate() {
            for &[x, y, z] in layer {
                assert!(seen.insert([x, y, z]));
                assert_eq!(
                    f64::from(x * x + y * y + z * z).sqrt().round().max(1.0) as usize,
                    idx + 1
                );
            }
        }
    }

    #[test]
    fn held_pulse_warmup_and_released_repeating_gate() {
        let now = Instant::now();
        let mut warmup = Warmup {
            last_seen: now,
            remaining: HELD_WARMUP,
        };
        for i in 0..9 {
            assert!(!warmup.tick(now + Duration::from_millis(i * 50), i as i64 + 7));
        }
        assert!(warmup.tick(now + Duration::from_millis(450), 16));
        assert!(warmup.tick(now + Duration::from_millis(500), 17));
        assert!(!warmup.tick(now + Duration::from_millis(550), 24));
        assert!(!warmup.tick(now + Duration::from_millis(800), 25));
        assert_eq!(warmup.remaining, 9);
    }

    #[test]
    fn empty_shells_skip_and_occupied_positions_wait_for_pulse_expiry() {
        let center = Pos { x: 0, y: 0, z: 0 };
        let target = Pos { x: 3, y: 0, z: 0 };
        let mut occupied = HashSet::new();
        let mut emitted = Vec::new();
        let mut first = Pulse::new(center, 3);
        let mut second = Pulse::new(center, 3);
        for _ in 0..6 {
            first.tick(&mut occupied, |p| p == target, |p| emitted.push(p));
            second.tick(&mut occupied, |p| p == target, |p| emitted.push(p));
        }
        assert_eq!(first.remaining, 0);
        assert_eq!(second.remaining, 0);
        assert_eq!(emitted, vec![target]);
        assert!(occupied.contains(&target));
        for _ in 0..99 {
            first.tick(&mut occupied, |_| false, |_| panic!("waiting pulse"));
        }
        assert!(!first.finished());
        first.tick(&mut occupied, |_| false, |_| panic!("waiting pulse"));
        assert!(first.finished());
        for pos in first.added {
            occupied.remove(&pos);
        }
        assert!(occupied.is_empty());
        let mut third = Pulse::new(center, 3);
        for _ in 0..6 {
            third.tick(&mut occupied, |p| p == target, |p| emitted.push(p));
        }
        assert_eq!(emitted, vec![target, target]);
    }
}
