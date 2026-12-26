//! Leafcutter anthill and fungus chamber interactions.
pub(super) mod raid;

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
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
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
#[derive(Default)]
struct Nests {
    hills: HashMap<Pos, i64>,
    chambers: HashSet<Pos>,
}

type HillSchedule = HashMap<&'static str, Nests>;
static HILLS: LazyLock<Mutex<HillSchedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_HILLS: AtomicBool = AtomicBool::new(false);
static HILL_STATES: OnceLock<[(u32, i32); 4]> = OnceLock::new();

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Occupant {
    queen: bool,
    release: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved: Option<fastnbt::ByteArray>,
}

#[derive(Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Colony {
    #[serde(default)]
    occupants: Vec<Occupant>,
    #[serde(default)]
    leaves: u32,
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
    mobs::require_storage()?;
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
    pos.offset(x, y, z)
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    world.block_state(pos)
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
        occupants: (0..3.min(super::config::leafcutter_colony_size()))
            .map(|index| Occupant {
                queen: index == 0,
                release: now.saturating_add(101),
                saved: None,
            })
            .collect(),
        leaves: 0,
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
            .hills
            .insert(pos, next);
        HAS_HILLS.store(true, Ordering::Release);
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
            occupants: (0..(count as usize).min(super::config::leafcutter_colony_size()))
                .map(|index| Occupant {
                    queen: index == 0,
                    release: now.saturating_add((201 - super::random(599) as i64).max(0)),
                    saved: None,
                })
                .collect(),
            leaves: 0,
        };
        if !super::compare_block_entity_fields(world, pos, &snapshot, &colony) {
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
    let (Ok(content), Ok(mobs), Ok(entities), Ok(ai), Ok(storage)) = (
        content::require(),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mobs::require_storage(),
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
        let spawn = match &occupant.saved {
            Some(bytes) => {
                let bytes: Vec<_> = bytes.iter().map(|byte| *byte as u8).collect();
                storage.restore(world, super::insects::ANT, &bytes, at)
            }
            None => mobs.spawn(world, super::insects::ANT, at),
        };
        let Some(id) = spawn else {
            continue;
        };
        let initialized = entities
            .with_entity(world, id, |ant| {
                if occupant.saved.is_none() {
                    let saved = super::MobNbt::from([(
                        "Queen".into(),
                        Value::Byte(i8::from(occupant.queen)),
                    )]);
                    if !fastnbt::to_bytes(&saved)
                        .ok()
                        .is_some_and(|bytes| ant.set_data(super::insects::ANT, &bytes))
                    {
                        return false;
                    }
                }
                super::anthill_workers::set_home(
                    ant,
                    pos,
                    target.is_some() || occupant.queen,
                    world,
                )
            })
            .unwrap_or(false);
        let occupant = colony.occupants.remove(index);
        if !initialized || !super::compare_block_entity_fields(world, pos, &snapshot, &colony) {
            entities.with_entity(world, id, |ant| ant.discard());
            colony.occupants.insert(index, occupant);
            continue;
        }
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
        let Some(current) = world.entity_snapshot(pos) else {
            break;
        };
        if current.state != hill
            || fastnbt::from_bytes::<Colony>(&current.nbt).ok().as_ref() != Some(&colony)
        {
            break;
        }
        snapshot = current;
    }
    next
}

pub(super) fn neighboring_hill(world: World<'_>, at: [f64; 3]) -> Option<Pos> {
    if !HAS_HILLS.load(Ordering::Acquire) {
        return None;
    }
    let dimension = world.dimension_id()?;
    HILLS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(dimension)?
        .hills
        .keys()
        .copied()
        .filter_map(|pos| {
            let distance = super::pack2_items::distance(at, center(pos));
            (distance <= 20.).then_some((pos, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(pos, _)| pos)
}

pub(super) fn loaded_hill(world: World<'_>, pos: Pos) -> bool {
    state_at(world, pos).is_some_and(is_hill)
}

fn wolf_hill_distance(origin: Pos, hill: Pos) -> Option<i64> {
    let delta = [
        i64::from(hill.x) - i64::from(origin.x),
        i64::from(hill.y) - i64::from(origin.y),
        i64::from(hill.z) - i64::from(origin.z),
    ];
    if delta.iter().any(|x| x.abs() >= 10) {
        return None;
    }
    let squared: i64 = delta.into_iter().map(|x| x * x).sum();
    (squared < 100).then_some(squared)
}

pub(super) fn wolf_pollination_hill(world: World<'_>, origin: Pos) -> Option<Pos> {
    if !HAS_HILLS.load(Ordering::Acquire) {
        return None;
    }
    let dimension = world.dimension_id()?;
    let mut nearby: Vec<_> = HILLS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(dimension)?
        .hills
        .keys()
        .copied()
        .filter_map(|pos| wolf_hill_distance(origin, pos).map(|distance| (distance, pos)))
        .collect();
    nearby.sort_unstable_by_key(|(distance, pos)| (*distance, pos.y, pos.z, pos.x));
    nearby
        .into_iter()
        .map(|(_, pos)| pos)
        .find(|&pos| loaded_hill(world, pos))
}

pub(super) fn return_ant(
    world: World<'_>,
    pos: Pos,
    mob: Entity<'_>,
    queen: bool,
    carrying: bool,
) -> bool {
    let (Ok(storage), Some(now), Some(snapshot)) = (
        mobs::require_storage(),
        world.game_time(),
        world.entity_snapshot(pos),
    ) else {
        return false;
    };
    if initial_occupants(snapshot.state) != Some(0) {
        return false;
    }
    let mut colony = fastnbt::from_bytes::<Colony>(&snapshot.nbt).unwrap_or_default();
    let capacity = super::config::leafcutter_colony_size();
    if colony.occupants.len() >= capacity {
        return false;
    }
    let Some(saved) = storage.save(mob) else {
        return false;
    };
    let release = now.saturating_add(if carrying { 101 } else { 201 });
    if carrying {
        colony.leaves = colony.leaves.saturating_add(1);
        if colony.leaves >= super::config::leafcutter_repopulate_feedings()
            && colony.occupants.len().saturating_add(2) <= capacity
            && active_workers(world, pos).saturating_add(colony.occupants.len())
                < capacity.div_ceil(2)
            && colony.occupants.iter().any(|ant| ant.queen)
        {
            colony.leaves = 0;
            colony.occupants.push(Occupant {
                queen: false,
                release,
                saved: None,
            });
        }
    }
    colony.occupants.push(Occupant {
        queen,
        release,
        saved: Some(fastnbt::ByteArray::new(
            saved.into_iter().map(|byte| byte as i8).collect(),
        )),
    });
    if !super::compare_block_entity_fields(world, pos, &snapshot, &colony) {
        return false;
    }
    if !mob.discard() {
        if let Some(current) = world.entity_snapshot(pos)
            && current.incarnation == snapshot.incarnation
            && fastnbt::from_bytes::<Colony>(&current.nbt).is_ok_and(|current| current == colony)
        {
            world.compare_entity(pos, &current, &snapshot.nbt);
        }
        return false;
    }
    schedule(world, pos, now);
    if carrying && random_probability() < super::config::leafcutter_fungus_grow_chance() {
        grow_fungus(world, pos);
    }
    world.emit_game_event("minecraft:block_activate", center(pos), None);
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            center(pos),
            "minecraft:block.beehive.enter",
            effects::SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    true
}

fn random_probability() -> f64 {
    super::random(1 << 24) as f64 / (1 << 24) as f64
}

fn active_workers(world: World<'_>, pos: Pos) -> usize {
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return 0;
    };
    let point = center(pos);
    entities
        .entities_matching(
            world,
            point.map(|v| v - 32.),
            point.map(|v| v + 32.),
            -1,
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter(|&id| {
            entities.with_entity(world, id, |ant| mobs.kind(ant) == Some(super::insects::ANT))
                == Some(true)
        })
        .count()
}

fn chamber_states() -> Option<&'static [u32; 6]> {
    static STATES: OnceLock<[u32; 6]> = OnceLock::new();
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = content::require().ok()?;
    let mut states = [0; 6];
    for (level, state) in states.iter_mut().enumerate() {
        *state = content.state(&format!("{CHAMBER}[fungus={level}]"))?;
    }
    Some(STATES.get_or_init(|| states))
}

fn bottom_chamber(world: World<'_>, hill: Pos, states: &[u32; 6]) -> Pos {
    let mut bottom = offset(hill, [0, -1, 0]);
    while bottom.y > 0
        && state_at(world, offset(bottom, [0, -1, 0])).is_some_and(|state| states.contains(&state))
    {
        bottom.y -= 1;
    }
    bottom
}

// Shared release growth selection for both a returning ant and a shaking wolf.
fn select_fungus_growth(
    hill: Pos,
    bottom: Pos,
    mut unfilled: impl FnMut(Pos) -> Option<usize>,
    mut pick: impl FnMut(usize) -> usize,
) -> Option<(Pos, usize)> {
    if let Some(level) = unfilled(bottom) {
        return Some((bottom, level));
    }
    for y in bottom.y..=hill.y {
        let mut available = Vec::new();
        // Preserve the existing port's sibling traversal and single random choice.
        for dx in -4..=4 {
            for dz in -4..=4 {
                let pos = Pos {
                    x: hill.x + dx,
                    y,
                    z: hill.z + dz,
                };
                if let Some(level) = unfilled(pos) {
                    available.push((pos, level));
                }
            }
        }
        if !available.is_empty() {
            return available.get(pick(available.len())).copied();
        }
    }
    None
}

fn unfilled_chamber_level(states: &[u32], state: u32) -> Option<usize> {
    states.get(..5)?.iter().position(|&id| id == state)
}

fn grow_fungus(world: World<'_>, hill: Pos) {
    let Some(states) = chamber_states() else {
        return;
    };
    let bottom = bottom_chamber(world, hill, states);
    let unfilled =
        |pos| state_at(world, pos).and_then(|state| unfilled_chamber_level(states, state));
    if let Some((pos, level)) = select_fungus_growth(hill, bottom, unfilled, |count| {
        super::random(count as u64) as usize
    }) {
        world.compare_state(pos, states[level], states[level + 1]);
    }
}

fn has_residents(nbt: &[u8]) -> bool {
    fastnbt::from_bytes::<Colony>(nbt).is_ok_and(|colony| !colony.occupants.is_empty())
}

pub(super) fn pollinate_fungus(world: World<'_>, hill: Pos) {
    let Some(snapshot) = world.entity_snapshot(hill) else {
        return;
    };
    if is_hill(snapshot.state) && has_residents(&snapshot.nbt) {
        grow_fungus(world, hill);
    }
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
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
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
    let Some(empty) = content.state(CHAMBER) else {
        return Some(BlockUseResult::Fail);
    };
    if reward_fungus(click.world, click.position, full, empty, click.position) {
        harvest_chamber(click.world, click.position, content, empty);
        return Some(BlockUseResult::Success);
    }
    Some(BlockUseResult::Fail)
}

// A chamber can be eaten by an anteater or harvested by a player. Claim
// exactly the observed mature state before paying, and roll back on failure.
fn reward_fungus(world: World<'_>, pos: Pos, full: u32, next: u32, drop_at: Pos) -> bool {
    let Ok(stacks) = stacks::require() else {
        return false;
    };
    let drop = super::MobNbt::from([
        ("id".into(), Value::String(GONGYLIDIA.into())),
        ("count".into(), Value::Int(1)),
    ]);
    let Ok(bytes) = fastnbt::to_bytes(&drop) else {
        return false;
    };
    if !replace(world, pos, full, next) {
        return false;
    }
    if stacks
        .spawn(world, center(drop_at), [0.; 3], &bytes)
        .is_none()
    {
        replace(world, pos, next, full);
        return false;
    }
    true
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
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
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
    if events.is_empty() && (!now.is_multiple_of(10) || !HAS_HILLS.load(Ordering::Acquire)) {
        return;
    }
    let (Some(dimension), Some(game_time)) = (world.dimension_id(), world.game_time()) else {
        return;
    };
    let mut index = HILLS.lock().unwrap_or_else(|error| error.into_inner());
    if events.is_empty() && !index.contains_key(&dimension) {
        return;
    }
    let nests = index.entry(dimension).or_default();
    let chambers = chamber_states();
    for event in events {
        let loaded = event.reason != content::UNLOADED;
        if loaded && is_hill(event.state) {
            nests.hills.entry(event.position).or_insert(game_time);
        } else {
            nests.hills.remove(&event.position);
        }
        if loaded && chambers.is_some_and(|ids| ids.contains(&event.state)) {
            nests.chambers.insert(event.position);
        } else {
            nests.chambers.remove(&event.position);
        }
    }
    if nests.hills.is_empty() && nests.chambers.is_empty() {
        index.remove(&dimension);
        HAS_HILLS.store(!index.is_empty(), Ordering::Release);
        return;
    }
    HAS_HILLS.store(true, Ordering::Release);
    if !now.is_multiple_of(10) {
        return;
    }
    let ready: Vec<_> = nests
        .hills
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

#[cfg(test)]
mod pollination_tests {
    use super::*;

    #[test]
    fn search_uses_strict_three_dimensional_ten_block_radius() {
        let origin = Pos { x: 0, y: 100, z: 0 };
        assert_eq!(
            wolf_hill_distance(origin, Pos { x: 6, y: 106, z: 4 }),
            Some(88)
        );
        assert_eq!(wolf_hill_distance(origin, Pos { x: 6, y: 108, z: 0 }), None);
        assert_eq!(wolf_hill_distance(origin, Pos { x: 0, y: 110, z: 0 }), None);
        assert_eq!(
            wolf_hill_distance(
                origin,
                Pos {
                    x: i32::MIN,
                    y: 100,
                    z: 0,
                }
            ),
            None
        );
    }

    #[test]
    fn direct_bottom_wins_and_fallback_uses_earliest_tier_including_hill_level() {
        let hill = Pos { x: 3, y: 14, z: 5 };
        let bottom = Pos { y: 11, ..hill };
        let sibling = Pos { x: 4, ..bottom };
        let highest = Pos { z: 9, ..hill };
        let direct = |p| {
            if p == bottom {
                Some(3)
            } else if p == sibling {
                Some(4)
            } else {
                None
            }
        };
        assert_eq!(
            select_fungus_growth(hill, bottom, direct, |_| panic!("bottom needs no draw")),
            Some((bottom, 3))
        );
        let fallback = |p| {
            if p == sibling {
                Some(4)
            } else if p == highest {
                Some(2)
            } else {
                None
            }
        };
        assert_eq!(
            select_fungus_growth(hill, bottom, fallback, |n| {
                assert_eq!(n, 1);
                0
            }),
            Some((sibling, 4))
        );
        assert_eq!(
            select_fungus_growth(
                hill,
                bottom,
                |p| (p == highest).then_some(2),
                |n| {
                    assert_eq!(n, 1);
                    0
                }
            ),
            Some((highest, 2))
        );
        assert_eq!(
            select_fungus_growth(hill, bottom, |_| None, |_| panic!("no eligible chamber")),
            None
        );
    }

    #[test]
    fn growth_admits_only_actual_unfilled_chamber_states() {
        let states = [10, 11, 12, 13, 14, 15];
        assert_eq!(unfilled_chamber_level(&states, 10), Some(0));
        assert_eq!(unfilled_chamber_level(&states, 14), Some(4));
        assert_eq!(unfilled_chamber_level(&states, 15), None);
        assert_eq!(unfilled_chamber_level(&states, 16), None);
    }

    #[test]
    fn pollination_residents_are_checked_from_the_actual_colony_payload() {
        let mut colony = Colony::default();
        assert!(!has_residents(&fastnbt::to_bytes(&colony).unwrap()));
        assert!(!has_residents(&[]));
        colony.occupants.push(Occupant {
            queen: false,
            release: 1200,
            saved: None,
        });
        assert!(has_residents(&fastnbt::to_bytes(&colony).unwrap()));
    }
}
