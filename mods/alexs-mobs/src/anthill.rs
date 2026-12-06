//! Leafcutter anthill and fungus chamber interactions.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_physics,
    content::{
        self, Block, BlockMaterial, BlockUpdate, ContentEvent, State, World, WorldExtension,
    },
    effects,
    entities::{self, Entity},
    interaction::{BlockUseResult, UseOnBlock, UseResult},
    mob_ai, mobs, stacks, tags,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

pub(super) const HILL: &str = "alexsmobs:leafcutter_anthill";
pub(super) const CHAMBER: &str = "alexsmobs:leafcutter_ant_chamber";
pub(super) const PUPA: &str = "alexsmobs:leafcutter_ant_pupa";
const GONGYLIDIA: &str = "alexsmobs:gongylidia";
const STOMP: &str = "alexsmobs:stomp_leafcutter_anthill";
const SOIL: &str = "alexsmobs:leafcutter_pupa_usable_on";
const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
type HillSchedule = HashMap<&'static str, HashMap<Pos, i64>>;
static HILLS: LazyLock<Mutex<HillSchedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HILL_STATES: OnceLock<[(u32, i32); 4]> = OnceLock::new();

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Occupant {
    queen: bool,
    release: i64,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Colony {
    #[serde(default)]
    occupants: Vec<Occupant>,
}

pub(super) fn hill_selector(occupants: i32) -> String {
    format!("{HILL}[starting_ants={occupants}]")
}

fn initial_occupants(state: u32) -> Option<i32> {
    let content = content::require().ok()?;
    HILL_STATES
        .get_or_init(|| {
            [0, 3, 4, 5].map(|count| {
                (
                    content
                        .state(&hill_selector(count))
                        .unwrap_or(content::UNLOADED_STATE),
                    count,
                )
            })
        })
        .iter()
        .find_map(|&(id, count)| (id == state && id != content::UNLOADED_STATE).then_some(count))
}

pub(super) fn is_hill(state: u32) -> bool {
    initial_occupants(state).is_some()
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    for extension in [
        WorldExtension::CompareState,
        WorldExtension::CompareTransition,
        WorldExtension::ContentEntityTransaction,
        WorldExtension::DescribeState,
    ] {
        content.require_extension(extension)?;
    }
    block_physics::require()?.require_land()?;
    effects::require()?.require_game_events()?;
    stacks::require()?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(missing)?;
    for (id, name, entity, hardness, model, states) in [
        (
            HILL,
            "Leafcutter Anthill",
            HILL,
            0.75,
            "alexsmobs:block/leafcutter_anthill",
            [0, 3, 4, 5]
                .map(|count| format!("starting_ants={count}"))
                .to_vec(),
        ),
        (
            CHAMBER,
            "Leafcutter Ant Chamber",
            "",
            1.3,
            "alexsmobs:block/leafcutter_ant_chamber",
            (0..=5).map(|level| format!("fungus={level}")).collect(),
        ),
    ] {
        let states: Vec<_> = states
            .iter()
            .map(|properties| State {
                properties,
                physical: "minecraft:dirt",
                model: if properties == "fungus=5" {
                    "alexsmobs:block/leafcutter_ant_chamber_fungus"
                } else {
                    model
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity,
                item_model: model,
                states: &states,
            },
            None,
        )?;
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: "minecraft:gravel",
                hardness: Some(hardness),
                map_color: (id == CHAMBER).then_some("dirt"),
            },
        )?;
    }
    mobs::require()
        .map_err(missing)?
        .register_criterion_trigger(reg, STOMP)
}

fn offset(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5)
}

fn state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut states = [content::UNLOADED_STATE];
    (world.read(&[pos], &mut states) && states[0] != content::UNLOADED_STATE).then_some(states[0])
}

fn replace(world: World<'_>, pos: Pos, expected: u32, state: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_ALL,
        },
        expected,
        None,
    )
}

fn soil(content: content::Content, state: u32) -> bool {
    content.describe_state(state).is_some_and(|block| {
        tags::require().is_ok_and(|tags| {
            tags.contains("block", SOIL, block.split('[').next().unwrap_or(&block))
        })
    })
}

pub fn use_pupa(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(content), Some(now)) = (content::require(), click.world.game_time()) else {
        return UseResult::Fail;
    };
    let pos = click.position;
    let below = offset(pos, [0, -1, 0]);
    let (Some(old), Some(old_below), Some(hill), Some(chamber)) = (
        state_at(click.world, pos),
        state_at(click.world, below),
        content.state(HILL),
        content.state(CHAMBER),
    ) else {
        return UseResult::Pass;
    };
    if !soil(content, old) || !soil(content, old_below) {
        return UseResult::Pass;
    }
    let colony = Colony {
        occupants: (0..3)
            .map(|index| Occupant {
                queen: index == 0,
                release: now.saturating_add(101),
            })
            .collect(),
    };
    let Ok(bytes) = fastnbt::to_bytes(&colony) else {
        return UseResult::Fail;
    };
    if click.stack.count() == 0 || !replace(click.world, pos, old, hill) {
        return UseResult::Fail;
    }
    if !replace(click.world, below, old_below, chamber) {
        replace(click.world, pos, hill, old);
        return UseResult::Fail;
    }
    if !click.world.set_entity(pos, &bytes) {
        replace(click.world, below, chamber, old_below);
        replace(click.world, pos, hill, old);
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    schedule(click.world, pos, now.saturating_add(101));
    click.world.emit_game_event(
        "minecraft:block_place",
        center(pos),
        click.player.map(Entity::id),
    );
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            click.world,
            center(pos),
            "minecraft:item.axe.strip",
            effects::SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    UseResult::Success
}

fn schedule(world: World<'_>, pos: Pos, next: i64) {
    if let Some(dimension) = world.dimension_id() {
        HILLS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(dimension)
            .or_default()
            .insert(pos, next);
    }
}

fn open_exit(world: World<'_>, pos: Pos) -> bool {
    world
        .collision_shape(offset(pos, [0, 1, 0]))
        .is_some_and(|shape| shape.is_empty())
}

fn initialize_generated_colony(world: World<'_>, pos: Pos) -> Option<()> {
    let snapshot = world.entity_snapshot(pos)?;
    let count = initial_occupants(snapshot.state)?;
    if count == 0 {
        return Some(());
    }
    let hill = content::require().ok()?.state(HILL)?;
    let now = world.game_time()?;
    if fastnbt::from_bytes::<Colony>(&snapshot.nbt)
        .map_or(true, |colony| colony.occupants.is_empty())
    {
        let colony = Colony {
            occupants: (0..count)
                .map(|index| Occupant {
                    queen: index == 0,
                    release: now.saturating_add((201 - super::random(599) as i64).max(0)),
                })
                .collect(),
        };
        let bytes = fastnbt::to_bytes(&colony).ok()?;
        if !world.compare_entity(pos, &snapshot, &bytes) {
            return None;
        }
    }
    world.compare_state(pos, snapshot.state, hill).then_some(())
}

fn release(
    world: World<'_>,
    pos: Pos,
    select: impl Fn(&Occupant) -> bool,
    target: Option<Entity<'_>>,
) -> Option<i64> {
    let (Ok(content), Ok(mobs), Ok(entities), Ok(ai)) = (
        content::require(),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
    ) else {
        return None;
    };
    let hill = content.state(HILL)?;
    initialize_generated_colony(world, pos)?;
    let mut snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != hill {
        return None;
    }
    let mut colony = fastnbt::from_bytes::<Colony>(&snapshot.nbt).ok()?;
    let mut next = None;
    for index in (0..colony.occupants.len()).rev() {
        let occupant = &colony.occupants[index];
        if !select(occupant) {
            continue;
        }
        let mut at = center(pos);
        at[1] += 0.5;
        let Some(id) = mobs.spawn(world, super::insects::ANT, at) else {
            continue;
        };
        let saved = super::MobNbt::from([("Queen".into(), Value::Byte(i8::from(occupant.queen)))]);
        let initialized = entities
            .with_entity(world, id, |ant| {
                if let Ok(bytes) = fastnbt::to_bytes(&saved) {
                    ant.set_data(super::insects::ANT, &bytes)
                } else {
                    false
                }
            })
            .unwrap_or(false);
        let occupant = colony.occupants.remove(index);
        let updated = fastnbt::to_bytes(&colony)
            .ok()
            .filter(|bytes| initialized && world.compare_entity(pos, &snapshot, bytes));
        let Some(bytes) = updated else {
            entities.with_entity(world, id, |ant| ant.discard());
            colony.occupants.insert(index, occupant);
            continue;
        };
        snapshot.nbt = bytes;
        if let Some(target) = target
            && target
                .view()
                .is_some_and(|view| super::pack2_items::distance(view.position, at) <= 4.)
        {
            entities.with_entity(world, id, |ant| {
                ai.set_target(world, ant, Some(target.id()))
            });
        }
        world.emit_game_event("minecraft:block_activate", center(pos), Some(id));
        if let Ok(effects) = effects::require() {
            effects.play_sound(
                world,
                center(pos),
                "minecraft:block.beehive.exit",
                effects::SOUND_BLOCKS,
                1.,
                1.,
            );
        }
        next = Some(0);
    }
    next
}

fn anger_nearby(world: World<'_>, pos: Pos, target: i32) {
    let (Ok(mobs), Ok(entities), Ok(ai)) =
        (mobs::require(), entities::require(), mob_ai::require())
    else {
        return;
    };
    let [x, y, z] = center(pos);
    for id in entities.entities_matching(
        world,
        [x - 20.5, y - 6.5, z - 20.5],
        [x + 20.5, y + 6.5, z + 20.5],
        target,
        0,
    ) {
        entities.with_entity(world, id, |ant| {
            if mobs.kind(ant) == Some(super::insects::ANT) && ai.target(ant).is_none() {
                ai.set_target(world, ant, Some(target));
            }
        });
    }
}

pub fn land(world: World<'_>, pos: Pos, _: u32, entity: Entity<'_>, _: f64) {
    let (Ok(mobs), Some(view)) = (mobs::require(), entity.view()) else {
        return;
    };
    if view.kind & entities::ENTITY_LIVING == 0 || mobs.kind(entity) == Some("alexsmobs:maned_wolf")
    {
        return;
    }
    anger_nearby(world, pos, entity.id());
    release(world, pos, |_| true, Some(entity));
    if view.kind & entities::ENTITY_PLAYER != 0 {
        mobs.fire_criterion_trigger(entity, STOMP, "{}");
    }
}

pub fn use_block(
    click: &mut moddedmc_api::interaction::UseBlock<'_>,
    block: &str,
) -> Option<BlockUseResult> {
    let content = content::require().ok()?;
    if block.split('[').next() == Some(HILL) {
        let item = click
            .stack
            .read()
            .and_then(|bytes| super::pack2_items::item(&bytes));
        if item.as_deref() == Some(GONGYLIDIA)
            && open_exit(click.world, click.position)
            && release(click.world, click.position, |ant| ant.queen, None).is_some()
            && !click.creative
        {
            click.stack.shrink(1);
        }
        return Some(BlockUseResult::Success);
    }
    if !block.starts_with(CHAMBER) {
        return None;
    }
    let Some(full) = content.state(&format!("{CHAMBER}[fungus=5]")) else {
        return Some(BlockUseResult::Fail);
    };
    if click.state != full {
        return Some(BlockUseResult::Fail);
    }
    let (Some(empty), Ok(stacks)) = (content.state(CHAMBER), stacks::require()) else {
        return Some(BlockUseResult::Fail);
    };
    let drop = super::MobNbt::from([
        ("id".into(), Value::String(GONGYLIDIA.into())),
        ("count".into(), Value::Int(1)),
    ]);
    if let Ok(bytes) = fastnbt::to_bytes(&drop)
        && click.world.compare_state(click.position, full, empty)
    {
        if stacks
            .spawn(click.world, center(click.position), [0.; 3], &bytes)
            .is_none()
        {
            click.world.compare_state(click.position, empty, full);
            return Some(BlockUseResult::Fail);
        }
        harvest_chamber(click.world, click.position, content, empty);
        return Some(BlockUseResult::Success);
    }
    Some(BlockUseResult::Fail)
}

fn harvest_chamber(world: World<'_>, pos: Pos, content: content::Content, empty: u32) {
    let lit = content.state("minecraft:shroomlight").is_some_and(|lamp| {
        (-1..=1).any(|x| {
            (-1..=1)
                .any(|y| (-1..=1).any(|z| state_at(world, offset(pos, [x, y, z])) == Some(lamp)))
        })
    });
    if !lit && let Ok(entities) = entities::require() {
        let [x, y, z] = center(pos);
        let players: Vec<_> = entities
            .entities_matching(
                world,
                [x - 20.5, y - 6.5, z - 20.5],
                [x + 20.5, y + 6.5, z + 20.5],
                -1,
                0,
            )
            .into_iter()
            .filter(|&id| {
                entities
                    .with_entity(world, id, |entity| {
                        entity
                            .view()
                            .is_some_and(|view| view.kind & entities::ENTITY_PLAYER != 0)
                    })
                    .unwrap_or(false)
            })
            .collect();
        if !players.is_empty() {
            anger_nearby(
                world,
                pos,
                players[super::random(players.len() as u64) as usize],
            );
        }
    }
    if super::random(2) == 0 {
        let direction = if state_at(world, offset(pos, [0, 1, 0])) == content.state(HILL) {
            0
        } else {
            super::random(6) as usize
        };
        let neighbor = offset(pos, NEIGHBORS[direction]);
        if !world.can_see_sky(neighbor)
            && let Some(previous) = state_at(world, neighbor)
            && soil(content, previous)
        {
            replace(world, neighbor, previous, empty);
        }
    }
}

pub fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    if world.can_see_sky(offset(pos, [0, 1, 0]))
        && let Some(dirt) = content::require()
            .ok()
            .and_then(|content| content.state("minecraft:dirt"))
    {
        replace(world, pos, state, dirt);
    }
}

pub fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    let (Some(dimension), Some(game_time)) = (world.dimension_id(), world.game_time()) else {
        return;
    };
    let mut index = HILLS.lock().unwrap_or_else(|error| error.into_inner());
    let due = index.entry(dimension).or_default();
    for event in events {
        if event.reason != content::UNLOADED && is_hill(event.state) {
            due.entry(event.position).or_insert(game_time);
        } else {
            due.remove(&event.position);
        }
    }
    if !now.is_multiple_of(10) {
        return;
    }
    let ready: Vec<_> = due
        .iter()
        .filter_map(|(&pos, &time)| (time <= game_time).then_some(pos))
        .collect();
    drop(index);
    for pos in ready {
        if initialize_generated_colony(world, pos).is_none() {
            continue;
        }
        let colony = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<Colony>(&bytes).ok())
            .unwrap_or_default();
        let next = colony
            .occupants
            .iter()
            .filter(|ant| !ant.queen)
            .map(|ant| ant.release)
            .min()
            .unwrap_or(i64::MAX);
        if next <= game_time && open_exit(world, pos) {
            release(
                world,
                pos,
                |ant| !ant.queen && ant.release <= game_time,
                None,
            );
        }
        schedule(
            world,
            pos,
            if next <= game_time {
                game_time.saturating_add(10)
            } else {
                next
            },
        );
    }
}
