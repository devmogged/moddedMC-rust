//! Spike trap block callbacks and the Swinging Axe's server hitbox from 2.2.4.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_ticks::{BlockTicks, ScheduledBlock},
    content::{
        BlockUpdate, ContentEvent, LOADED, NeighborShape, STATE_CHANGED, UPDATE_CLIENTS, World,
        WorldExtension, placement,
    },
    entities::{ENTITY_LIVING, Entity},
    tags::Tags,
};

use crate::{CONTENT, EFFECTS, ENTITIES, MOBS};

const SMALL: &str = "legendary_monsters:small_spike_trap_block";
const BIG: &str = "legendary_monsters:big_spike_trap_block";
const AXE: &str = "legendary_monsters:swinging_axe";
const IMPALE: &str = "legendary_monsters:impale";
const CUT: &str = "legendary_monsters:cut";
const ARMOR_TEAM: &str = "legendary_monsters:possessed_armor_team";
const SPIKE_SOUND: &str = "legendary_monsters:dagger_throw";
const AXE_SWING: &str = "legendary_monsters:posessed_paladin_swing";
const AXE_HIT: &str = "legendary_monsters:weapon_impact";
const BLOCK_SOUND_SOURCE: u8 = 4;

static TICKS: OnceLock<BlockTicks> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Half {
    Single,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
struct Spike {
    half: Half,
    powered: bool,
    pressure: bool,
}

impl Spike {
    fn read(state: u32) -> Option<Self> {
        let description = CONTENT.get()?.describe_state(state)?;
        let (id, properties) = description.split_once('[')?;
        let half = match id {
            SMALL => Half::Single,
            BIG if properties.contains("half=lower") => Half::Lower,
            BIG => Half::Upper,
            _ => return None,
        };
        Some(Self {
            half,
            powered: properties.contains("powered=true"),
            pressure: properties.contains("power_on_step=true"),
        })
    }

    fn state(self) -> Option<u32> {
        let properties = format!("power_on_step={},powered={}", self.pressure, self.powered);
        let selector = match self.half {
            Half::Single => format!("{SMALL}[{properties}]"),
            Half::Lower => format!("{BIG}[half=lower,{properties}]"),
            Half::Upper => format!("{BIG}[half=upper,{properties}]"),
        };
        CONTENT.get()?.state(&selector)
    }

    fn switch(self, world: World<'_>, pos: Pos, old: u32, first_upper: bool) {
        let changed = Self {
            powered: !self.powered,
            ..self
        };
        let Some(state) = changed.state() else { return };
        let own = BlockUpdate {
            position: pos,
            state,
            flags: UPDATE_CLIENTS,
        };
        let upper = Pos {
            y: pos.y + 1,
            ..pos
        };
        let upper_update = if self.half == Half::Lower {
            block_at(world, upper)
                .and_then(Spike::read)
                .filter(|other| other.half == Half::Upper)
                .and_then(|_| {
                    Self {
                        half: Half::Upper,
                        ..changed
                    }
                    .state()
                })
                .map(|state| BlockUpdate {
                    position: upper,
                    state,
                    flags: UPDATE_CLIENTS,
                })
        } else {
            None
        };

        if first_upper && let Some(upper) = upper_update {
            world.write(&[upper]);
        }
        if world.compare_transition(own, old, None)
            && !first_upper
            && let Some(upper) = upper_update
        {
            world.write(&[upper]);
        }
    }
}

fn block_at(world: World<'_>, position: Pos) -> Option<u32> {
    let mut state = UNLOADED_STATE;
    world
        .read(&[position], std::slice::from_mut(&mut state))
        .then_some(state)
        .filter(|state| *state != UNLOADED_STATE)
}

fn sound(world: World<'_>, pos: Pos, id: &str, volume: f32, pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, center(pos), id, BLOCK_SOUND_SOURCE, volume, pitch);
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn eligible(entity: Entity<'_>) -> bool {
    entity
        .view()
        .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
        && TAGS.get().is_some_and(|tags| {
            let id = MOBS
                .get()
                .and_then(|mobs| mobs.kind(entity))
                .unwrap_or_else(|| entity.type_id());
            !tags.contains("entity_type", ARMOR_TEAM, id)
        })
}

fn inside(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    let Some(spike) = Spike::read(state) else {
        return;
    };
    if !eligible(entity) {
        return;
    }
    if spike.powered {
        let damage = if spike.half == Half::Single {
            8.0
        } else {
            12.0
        };
        entity.hurt(IMPALE, damage);
    } else if spike.pressure && MOBS.get().and_then(|mobs| mobs.game_mode(entity)) != Some(1) {
        sound(world, pos, SPIKE_SOUND, 1.0, 1.0);
        spike.switch(world, pos, state, true);
    }
}

fn neighbor_changed(world: World<'_>, pos: Pos, state: u32) {
    let Some(spike) = Spike::read(state) else {
        return;
    };
    let power = world.has_neighbor_signal(pos);
    match (spike.powered, power) {
        (true, false) => {
            if let Some(ticks) = TICKS.get() {
                ticks.schedule(world, pos, 0);
            }
        }
        (false, true) => {
            sound(world, pos, SPIKE_SOUND, 1.0, 1.0);
            spike.switch(world, pos, state, false);
        }
        _ => {}
    }
}

struct SpikeTicks;

impl ScheduledBlock for SpikeTicks {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(neighbor_changed);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        if let Some(spike) = Spike::read(state)
            && spike.powered
            && !world.has_neighbor_signal(pos)
        {
            spike.switch(world, pos, state, false);
        }
    }
}

fn update_shape(query: NeighborShape<'_>) -> Option<u32> {
    let spike = Spike::read(query.state)?;
    let expected = match (spike.half, query.direction) {
        (Half::Lower, 1) => Half::Upper,
        (Half::Upper, 0) => Half::Lower,
        (Half::Single, _) => {
            TICKS.get()?.schedule(query.world, query.position, 20);
            return None;
        }
        _ => return None,
    };
    if Spike::read(query.neighbor_state).is_some_and(|other| other.half == expected) {
        None
    } else {
        CONTENT.get()?.state("minecraft:air")
    }
}

fn upper_placement(query: placement::UpperPlacement<'_>) -> Option<u32> {
    if query.upper_before == UNLOADED_STATE {
        return None;
    }
    Spike {
        half: Half::Upper,
        powered: false,
        pressure: false,
    }
    .state()
}

fn axe_state(state: u32) -> Option<(bool, bool)> {
    let description = CONTENT.get()?.describe_state(state)?;
    let (id, properties) = description.split_once('[')?;
    (id == AXE).then(|| {
        let circle = properties.contains("axe_circling=true");
        let east_west = properties.contains("facing=east") || properties.contains("facing=west");
        (circle, east_west)
    })
}

type Bounds = ([f64; 3], [f64; 3]);

fn blade(age: i32, pos: Pos, circle: bool, east_west: bool) -> ([f64; 3], Bounds) {
    let [x, y, z] = center(pos);
    let y = y - 3.0;
    if circle {
        let (sin, cos) = (f64::from(age) * 0.25).sin_cos();
        let point = [x + 2.25 * sin, y, z + 2.25 * cos];
        let inward = [-sin * 0.75, 0.0, -cos * 0.75];
        let half = [0.3, 0.5, 0.3];
        let min = std::array::from_fn(|i| point[i] - half[i] + inward[i].min(0.0));
        let max = std::array::from_fn(|i| point[i] + half[i] + inward[i].max(0.0));
        return (point, (min, max));
    }
    let swing = f64::from(((f64::from(age) * 0.1).sin() as f32) * 3.0);
    let (sin, cos) = 1.0_f64.sin_cos();
    let [dx, dz] = if east_west {
        [swing, 0.0]
    } else {
        [swing * cos, swing * sin]
    };
    let point = [x + dx, y + swing * swing / 8.0, z + dz];
    let half = [0.5, 0.25, 0.5];
    let min = std::array::from_fn(|i| point[i] - half[i]);
    let max = std::array::from_fn(|i| point[i] + half[i]);
    (point, (min, max))
}

fn axe_placed(world: World<'_>, pos: Pos, _: u32) {
    if let Some(ticks) = TICKS.get() {
        ticks.schedule(world, pos, 1);
    }
}

struct AxeTicks;

impl ScheduledBlock for AxeTicks {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(axe_placed);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let (Some((circle, east_west)), Some(ticks), Some(entities)) =
            (axe_state(state), TICKS.get(), ENTITIES.get())
        else {
            return;
        };
        let mut nbt = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
            .unwrap_or_default();
        let age = match nbt.get("tick") {
            Some(Value::Int(tick)) => *tick,
            _ => 0,
        };
        let ([x, y, z], (min, max)) = blade(age, pos, circle, east_west);
        nbt.insert("tick".into(), Value::Int(age.wrapping_add(1)));
        nbt.insert("px".into(), Value::Double(x));
        nbt.insert("py".into(), Value::Double(y));
        nbt.insert("pz".into(), Value::Double(z));
        if fastnbt::to_bytes(&nbt).is_ok_and(|bytes| world.set_entity(pos, &bytes)) {
            if age % 30 == 0 {
                sound(world, pos, AXE_SWING, 1.0, 0.7);
            }
            for id in entities.entities_matching(
                world,
                min,
                max,
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::abi::ENTITY_NON_LIVING,
            ) {
                entities.with_entity(world, id, |entity| {
                    if eligible(entity) && entity.hurt(CUT, 13.0) {
                        sound(world, pos, AXE_HIT, 3.0, 1.0);
                    }
                });
            }
        }
        ticks.schedule(world, pos, 1);
    }
}

pub fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    for event in events {
        if matches!(event.reason, LOADED | STATE_CHANGED) && axe_state(event.state).is_some() {
            axe_placed(world, event.position, event.state);
        }
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let ticks = moddedmc_api::block_ticks::require()?;
    ticks.require_neighbor()?;
    let _ = TICKS.set(ticks);
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    placement::require_double_height()?;
    let content = moddedmc_api::content::require()?;
    content.require_neighbor_shape()?;
    content.require_extension(WorldExtension::NeighborSignal)?;
    content.require_extension(WorldExtension::CompareTransition)
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ticks = TICKS.get().ok_or(missing)?;
    for id in [SMALL, BIG] {
        ticks.register::<SpikeTicks>(registry, id)?;
    }
    ticks.register::<AxeTicks>(registry, AXE)?;
    placement::require().map_err(|_| missing)?.set(
        registry,
        BIG,
        |_| {
            Spike {
                half: Half::Lower,
                powered: false,
                pressure: false,
            }
            .state()
        },
        |_| false,
        false,
    )?;
    placement::require_double_height()
        .map_err(|_| missing)?
        .set(registry, BIG, upper_placement)?;
    CONTENT
        .get()
        .ok_or(missing)?
        .on_neighbor_shape(registry, update_shape)?;
    ENTITIES
        .get()
        .ok_or(missing)?
        .on_entity_inside(registry, inside)
}
