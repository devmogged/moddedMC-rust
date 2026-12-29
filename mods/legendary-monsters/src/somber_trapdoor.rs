//! Somber TrapdoorBlock and SomberTrapdoorBlockEntity from release 2.2.4.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        Block, BlockMaterial, BlockUpdate, Content, ContentEvent, Placement, State, UNLOADED,
        UNLOADED_STATE, UPDATE_ALL, World,
    },
    effects::SOUND_BLOCKS,
    entities::Entity,
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
};

use crate::{CONTENT, EFFECTS, ENTITIES, PHYSICS};

pub const ID: &str = "legendary_monsters:somber_trapdoor";
const KEY: &str = "legendary_monsters:somber_key";
const MESSAGE: &str = "Right click the trapdoor with a Somber Key to break a lock";
const FACING: [&str; 4] = ["north", "east", "south", "west"];
// MathUtils.toTicks(1.17f) truncates the product, rather than rounding.
const OPEN_TICK: i32 = 23;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Door {
    facing: usize,
    middle: bool,
    open: bool,
    occupied: bool,
    locks: u8,
}

impl Door {
    fn properties(self) -> String {
        let part = if self.middle { "middle" } else { "up" };
        format!(
            "facing={},locks_unlocked={},occupied={},open={},part={part}",
            FACING[self.facing], self.locks, self.occupied, self.open
        )
    }

    fn state(self, c: Content) -> Option<u32> {
        c.state(&format!("{ID}[{}]", self.properties()))
    }
}

fn definitions() -> Vec<Door> {
    let mut states = Vec::with_capacity(96);
    for facing in 0..4 {
        for middle in [true, false] {
            for open in [false, true] {
                for occupied in [false, true] {
                    for locks in 0..=2 {
                        states.push(Door {
                            facing,
                            middle,
                            open,
                            occupied,
                            locks,
                        });
                    }
                }
            }
        }
    }
    states
}

fn decoded(state: u32) -> Option<Door> {
    static STATES: OnceLock<HashMap<u32, Door>> = OnceLock::new();
    let c = *CONTENT.get()?;
    STATES
        .get_or_init(|| {
            definitions()
                .into_iter()
                .filter_map(|door| Some((door.state(c)?, door)))
                .collect()
        })
        .get(&state)
        .copied()
}

fn footprint(center: Pos) -> [Pos; 9] {
    // Set the center last, matching setOpen; all eight offsets are unique.
    [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
        (0, 0),
    ]
    .map(|(x, z)| Pos {
        x: center.x + x,
        z: center.z + z,
        ..center
    })
}

fn facing_from_yaw(yaw: f32) -> usize {
    // Vanilla yaw 0 faces south; rotate clockwise for getStateForPlacement.
    ((yaw / 90.0).round() as i32 + 3).rem_euclid(4) as usize
}

pub fn place(p: &Placement<'_>) -> Option<u32> {
    let mut door = decoded(p.state)?;
    door.facing = facing_from_yaw(p.yaw);
    door.state(*CONTENT.get()?)
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = definitions()
        .into_iter()
        .map(|door| (door.properties(), door.open))
        .collect();
    let states: Vec<_> = props
        .iter()
        .map(|(properties, open)| State {
            properties,
            // Source is a non-occluding full cube while closed; empty collision
            // while open. Original animated renderer is not redistributable.
            physical: if *open {
                "minecraft:structure_void"
            } else {
                "minecraft:glass"
            },
            model: if *open {
                "moddedmc:block/empty"
            } else {
                "legendary_monsters:block/somber_trapdoor"
            },
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Somber Trapdoor",
            entity: ID,
            item_model: "legendary_monsters:item/somber_trapdoor",
            states: &states,
        },
        Some(super::blocks::place),
    )?;
    c.on_active_entity_tick_end(registry, &[ID], tick_pending)?;
    c.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:bedrock",
            map_color: None,
            hardness: Some(-1.),
        },
    )?;
    PHYSICS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .set(
            registry,
            ID,
            -1.,
            3_600_000.,
            false,
            "minecraft:netherite_block",
        )
}

fn write_parts(world: World<'_>, center: Pos, door: Door, include_center: bool) -> bool {
    let Some(&c) = CONTENT.get() else {
        return false;
    };
    let (Some(side), Some(middle)) = (
        Door {
            middle: false,
            ..door
        }
        .state(c),
        Door {
            middle: true,
            ..door
        }
        .state(c),
    ) else {
        return false;
    };
    let positions = footprint(center);
    let mut before = [0; 9];
    if !world.read(&positions, &mut before) || before.contains(&UNLOADED_STATE) {
        return false;
    }
    let count = if include_center { 9 } else { 8 };
    let updates: Vec<_> = positions[..count]
        .iter()
        .enumerate()
        .filter_map(|(i, &position)| {
            let state = if i == 8 { middle } else { side };
            (state != before[i]).then_some(BlockUpdate {
                position,
                state,
                flags: UPDATE_ALL,
            })
        })
        .collect();
    world.write(&updates) == updates.len()
}

pub fn placed(world: World<'_>, _: Entity<'_>, center: Pos, state: u32) {
    if let Some(door) = decoded(state).filter(|door| door.middle) {
        // Only successful native player placement may create the surrounding cells.
        write_parts(world, center, door, false);
    }
}

fn key_held(context: &UseBlock<'_>) -> bool {
    context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
        .is_some_and(|stack| stack.get("id") == Some(&Value::String(KEY.into())))
}

// One actual active block-entity tick may advance the source animation by one.
// A return after inactivity must not catch up the ticks that the entity missed.
fn next_animation(tick: i32, last: i64, now: i64) -> Option<i32> {
    if !(0..=OPEN_TICK).contains(&tick) || now == last {
        return None;
    }
    Some((tick + i32::from(now > last)).min(OPEN_TICK))
}

fn tick_pending(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) {
    let Some(door) = decoded(state).filter(|door| door.middle && !door.open && door.locks == 1)
    else {
        return;
    };
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snapshot| snapshot.state == state && snapshot.incarnation == incarnation)
    else {
        return;
    };
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return;
    };
    let (Some(Value::Int(tick)), Some(Value::Long(last))) =
        (data.get("animationTick"), data.get("lastGameTime"))
    else {
        return;
    };
    let Some(next) = next_animation(*tick, *last, now) else {
        return;
    };
    data.insert("animationTick".into(), Value::Int(next));
    data.insert("lastGameTime".into(), Value::Long(now));
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return;
    };
    if world.compare_entity(pos, &snapshot, &bytes) && next == OPEN_TICK {
        write_parts(
            world,
            pos,
            Door {
                open: true,
                locks: 2,
                ..door
            },
            true,
        );
    }
}

fn save_animation(world: World<'_>, pos: Pos, tick: i32, time: i64) -> bool {
    fastnbt::to_bytes(&HashMap::from([
        ("animationTick", Value::Int(tick)),
        ("lastGameTime", Value::Long(time)),
    ]))
    .is_ok_and(|bytes| world.set_entity(pos, &bytes))
}

pub fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(door) = decoded(context.state) else {
        return BlockUseResult::Pass;
    };
    if !door.middle
        || door.open
        || door.locks != 0
        || !key_held(context)
        || context.stack.count() == 0
    {
        return BlockUseResult::Fail;
    }
    // Persist the in-progress animation before consuming the survival key.
    let Some(time) = context.world.game_time() else {
        return BlockUseResult::Fail;
    };
    if !save_animation(context.world, context.position, 0, time)
        || !write_parts(
            context.world,
            context.position,
            Door { locks: 1, ..door },
            true,
        )
    {
        return BlockUseResult::Fail;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    if let (Some(effects), Some(view)) = (
        EFFECTS.get(),
        context.player.and_then(|player| player.view()),
    ) {
        effects.play_sound(
            context.world,
            view.position,
            "minecraft:block.chain.place",
            SOUND_BLOCKS,
            1.,
            0.75,
        );
    }
    BlockUseResult::Success
}

pub fn destroy(context: &PlayerWillDestroy<'_>) {
    let Some(door) = decoded(context.state).filter(|door| door.middle && context.creative) else {
        return;
    };
    let center = context.position;
    let (x, z) = [(0, -1), (1, 0), (0, 1), (-1, 0)][door.facing];
    let mut neighbor = [0];
    if !context.world.read(
        &[Pos {
            x: center.x + x,
            z: center.z + z,
            ..center
        }],
        &mut neighbor,
    ) || !decoded(neighbor[0]).is_some_and(|part| !part.middle)
    {
        return;
    }
    let Some(air) = CONTENT.get().and_then(|c| c.state("minecraft:air")) else {
        return;
    };
    // Source creative center destruction clears the eight surrounding cells,
    // only when the facing-adjacent cell is still an UP part.
    let positions = footprint(center);
    let updates: Vec<_> = positions[..8]
        .iter()
        .map(|&position| BlockUpdate {
            position,
            state: air,
            flags: UPDATE_ALL,
        })
        .collect();
    context.world.write(&updates);
}

#[derive(Default)]
struct WorldDoors {
    cells: HashMap<Pos, Door>,
    last_game_time: Option<i64>,
}

type Index = HashMap<usize, WorldDoors>;
static LOADED: OnceLock<Mutex<Index>> = OnceLock::new();
static HAS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn near_cell(pos: Pos, min: [f64; 3], max: [f64; 3]) -> bool {
    [pos.x, pos.y, pos.z]
        .into_iter()
        .enumerate()
        .all(|(i, coordinate)| {
            let coordinate = f64::from(coordinate);
            max[i] > coordinate - 1.75 && min[i] < coordinate + 2.75
        })
}

pub fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let index = LOADED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut doors = {
        let mut map = index.lock().unwrap_or_else(|e| e.into_inner());
        let doors = map.remove(&world.id()).unwrap_or_default();
        HAS_LOADED.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
        doors
    };
    for event in events {
        if event.reason != UNLOADED
            && let Some(door) = decoded(event.state)
        {
            doors.cells.insert(event.position, door);
        } else {
            doors.cells.remove(&event.position);
        }
    }
    let time = world.game_time();
    // The general callback runs before simulation advances the game time. It owns
    // proximity messages only; pending door animation runs at simulation end.
    // One message per player/game tick is observably equivalent to the nine
    // identical messages. Avoid allocating an entity query buffer per cell.
    if !doors.cells.is_empty()
        && let Some(now) = time
        && time != doors.last_game_time
        && now % 20 == 0
        && let Some(entities) = ENTITIES.get()
    {
        for id in entities.players(world) {
            entities.with_entity(world, id, |entity| {
                if entity.body().is_some_and(|body| {
                    doors
                        .cells
                        .keys()
                        .any(|&pos| near_cell(pos, body.min, body.max))
                }) && let Some(player) = entity.as_player()
                {
                    player.action_bar(MESSAGE);
                }
            });
        }
    }
    doors.last_game_time = time;
    if !doors.cells.is_empty() {
        index
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(world.id(), doors);
        HAS_LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod timing_tests {
    use super::next_animation;

    #[test]
    fn pending_door_counts_only_one_active_simulation_tick() {
        assert_eq!(next_animation(0, 405, 405), None);
        assert_eq!(next_animation(0, 405, 406), Some(1));
        assert_eq!(next_animation(5, 410, 2_000), Some(6));
        assert_eq!(next_animation(22, 427, 428), Some(23));
        assert_eq!(next_animation(23, 428, 429), Some(23));
        assert_eq!(next_animation(5, 410, 409), Some(5));
        assert_eq!(next_animation(-1, 410, 411), None);
        assert_eq!(next_animation(24, 410, 411), None);
    }
}
