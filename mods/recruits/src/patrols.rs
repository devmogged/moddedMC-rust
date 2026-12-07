//! Natural Recruits and illager patrols from the upstream world spawners.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Command, Pos, RegistrationError, Registry,
    abi::heightmap,
    commands::{Argument, Node},
    content::{ContentEvent, World},
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::{Goal, MobAi, goal_control, goal_phase},
    mobs::MobsExtension,
    tick_count,
};

const CARAVAN_FOLLOW: u64 = 103;
const CARAVAN_DATA: &str = "recruits:caravan";

#[derive(serde::Serialize, serde::Deserialize)]
struct CaravanFollower {
    leader: [i8; 16],
}

pub(crate) fn register_caravan_ai(
    ai: MobAi,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for kind in ["minecraft:villager", "minecraft:wandering_trader"] {
        ai.add_vanilla_goal(
            reg,
            &Goal {
                kind,
                key: CARAVAN_FOLLOW,
                priority: 0,
                controls: goal_control::MOVE,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn caravan_member(mob: Entity<'_>) -> bool {
    mob.data(CARAVAN_DATA).is_some()
}

pub(crate) fn caravan_goal(
    key: u64,
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
) -> Option<bool> {
    if key != CARAVAN_FOLLOW {
        return None;
    }
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return Some(false);
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return Some(false);
    }
    let target = (|| {
        let follower: CaravanFollower = fastnbt::from_bytes(&mob.data(CARAVAN_DATA)?).ok()?;
        let uuid = follower.leader.map(|v| v as u8);
        let id = mobs.by_uuid(world, &uuid)?;
        entities
            .with_entity(world, id, |leader| {
                let state = crate::ai::state(leader)?;
                if state.owner.is_some()
                    || !state.patrol.as_ref().is_some_and(|p| p.leader)
                    || leader.flags() & ENTITY_ALIVE == 0
                {
                    return None;
                }
                leader.view().map(|v| v.position)
            })
            .flatten()
    })();
    let Some(target) = target else {
        return Some(false);
    };
    let Some(at) = mob.view().map(|v| v.position) else {
        return Some(false);
    };
    let separation = distance(at, target);
    let moving = separation > 64. && separation <= 128. * 128.;
    Some(match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => moving,
        goal_phase::START | goal_phase::TICK => {
            if moving && (phase == goal_phase::START || tick_count().is_multiple_of(20)) {
                let _ = ai.walk_to(mob, target, 1.05);
            }
            false
        }
        _ => false,
    })
}

fn caravan_cargo(kind: &str, seed: &mut u64) -> Vec<Vec<u8>> {
    let mut cargo = Vec::new();
    let groups: &[(&[&str], usize)] = match kind {
        "minecraft:llama" => &[
            (&["wheat", "wheat_seeds", "melon_seeds", "potato"], 4),
            (&["string", "leather", "arrow", "iron_chain"], 4),
            (&["cobblestone", "white_wool", "oak_wood", "brick"], 4),
        ],
        "minecraft:mule" => &[
            (
                &["bread", "cooked_beef", "cooked_chicken", "cooked_mutton"],
                4,
            ),
            (
                &["coal", "iron_ingot", "copper_ingot", "iron_chain", "clay"],
                4,
            ),
            (&["stone", "white_wool", "oak_wood", "brick"], 4),
            (&["sand", "sandstone", "glass", "barrel"], 3),
        ],
        _ => &[],
    };
    for (items, count) in groups {
        for _ in 0..*count {
            let name = items[random(seed, items.len() as u32) as usize];
            let quantity = random(seed, 64);
            if let Some(bytes) = stack(&format!("minecraft:{name}"))
                .and_then(|s| crate::model::with_stack_count(&s, quantity))
            {
                cargo.push(bytes);
            }
        }
    }
    cargo
}

fn spawn_caravan_civilians(world: World<'_>, position: [f64; 3], leader: [u8; 16], seed: &mut u64) {
    let (Some(mobs), Some(entities), Some(ai)) = (MOBS.get(), ENTITIES.get(), MOB_AI.get()) else {
        return;
    };
    let Ok(data) = fastnbt::to_bytes(&CaravanFollower {
        leader: leader.map(|v| v as i8),
    }) else {
        return;
    };
    for (index, kind) in std::iter::repeat_n("minecraft:villager", 7)
        .chain(std::iter::repeat_n("minecraft:wandering_trader", 2))
        .enumerate()
    {
        let Some(id) = mobs.spawn_with_reason(
            world,
            kind,
            position,
            moddedmc_api::equipment::vanilla_spawn_reason::PATROL,
        ) else {
            continue;
        };
        let admitted = entities
            .with_entity(world, id, |mob| {
                if !mobs.make_persistent(mob) || !mob.set_data(CARAVAN_DATA, &data) {
                    mob.discard();
                    return false;
                }
                true
            })
            .unwrap_or(false);
        let animal = match index {
            1 => Some("minecraft:llama"),
            2 | 4 => Some("minecraft:mule"),
            3 => Some("minecraft:horse"),
            _ => None,
        };
        if let Some(animal) = animal.filter(|_| admitted) {
            for _ in 0..2 {
                let Some(pack) = mobs.spawn_with_reason(
                    world,
                    animal,
                    position,
                    moddedmc_api::equipment::vanilla_spawn_reason::PATROL,
                ) else {
                    continue;
                };
                let cargo = caravan_cargo(animal, seed);
                let _ = entities.with_entity(world, pack, |mob| {
                    if !mobs.make_persistent(mob) || !ai.prepare_pack_animal(mob, id, &cargo) {
                        mob.discard();
                    }
                });
            }
        }
    }
}

use crate::{
    ENTITIES, MOB_AI, MOBS,
    model::{Class, Recruit, stack},
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct PatrolConfig {
    pub recruits: bool,
    pub recruit_chance: f64,
    pub recruit_minutes: u32,
    pub despawn_minutes: u32,
    pub pillagers: bool,
    pub pillager_chance: f64,
    pub pillager_minutes: u32,
}

impl Default for PatrolConfig {
    fn default() -> Self {
        Self {
            recruits: true,
            recruit_chance: 15.,
            recruit_minutes: 30,
            despawn_minutes: 45,
            pillagers: false,
            pillager_chance: 25.,
            pillager_minutes: 45,
        }
    }
}

impl PatrolConfig {
    pub fn parse(o: &serde_json::Map<String, serde_json::Value>) -> Option<Self> {
        let d = Self::default();
        let boolean = |key, default| o.get(key).map_or(Some(default), |v| v.as_bool());
        let chance = |key, default| {
            o.get(key).map_or(Some(default), |v| {
                v.as_f64().filter(|v| (0. ..=100.).contains(v))
            })
        };
        let minutes = |key, default: u32, max| {
            o.get(key).map_or(Some(default), |v| {
                v.as_u64()
                    .filter(|v| (1..=max).contains(v))
                    .map(|v| v as u32)
            })
        };
        Some(Self {
            recruits: boolean("ShouldRecruitPatrolsSpawn", d.recruits)?,
            recruit_chance: chance("RecruitPatrolsSpawnChance", d.recruit_chance)?,
            recruit_minutes: minutes("RecruitPatrolSpawnInterval", d.recruit_minutes, 60)?,
            despawn_minutes: minutes("RecruitPatrolDespawnTime", d.despawn_minutes, 1453)?,
            pillagers: boolean("ShouldPillagerPatrolsSpawn", d.pillagers)?,
            pillager_chance: chance("PillagerPatrolsSpawnChance", d.pillager_chance)?,
            pillager_minutes: minutes("PillagerPatrolSpawnInterval", d.pillager_minutes, 60)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Patrol {
    remaining: u32,
    // The group UUID is the commander UUID; followers have no route of their own.
    route: Vec<[i32; 3]>,
    index: usize,
    leader: bool,
}

impl Patrol {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.remaining.to_le_bytes());
        out.push(u8::from(self.leader));
        out.push(self.index as u8);
        out.push(self.route.len() as u8);
        for point in &self.route {
            for coordinate in point {
                out.extend_from_slice(&coordinate.to_le_bytes());
            }
        }
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        let remaining = u32::from_le_bytes(raw.get(..4)?.try_into().ok()?);
        let leader = match *raw.get(4)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let index = usize::from(*raw.get(5)?);
        let count = usize::from(*raw.get(6)?);
        if remaining > 1453 * 1200
            || count > 6
            || raw.len() != 7 + count * 12
            || index >= count.max(1)
            || (!leader && count != 0)
        {
            return None;
        }
        let mut route = Vec::with_capacity(count);
        for chunk in raw[7..].as_chunks::<12>().0 {
            let mut point = [0; 3];
            for (i, coordinate) in point.iter_mut().enumerate() {
                *coordinate = i32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().ok()?);
                if coordinate.unsigned_abs() >= 30_000_000 {
                    return None;
                }
            }
            route.push(point);
        }
        Some(Self {
            remaining,
            route,
            index,
            leader,
        })
    }

    fn advance(&mut self) {
        if !self.route.is_empty() {
            self.index = (self.index + 1) % self.route.len();
        }
    }
}

fn random(seed: &mut u64, bound: u32) -> u32 {
    // SplitMix64: no external RNG dependency or synchronized global RNG.
    *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut n = *seed;
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((n ^ (n >> 31)) % u64::from(bound)) as u32
}

type Member = (Class, bool);

const SPAWN_TAG: u64 = 1260;
const RECRUIT_SIZES: [(&str, u32); 6] = [
    ("tiny", 5),
    ("small", 0),
    ("medium", 10),
    ("large", 1),
    ("huge", 3),
    ("caravan", 12),
];
const ILLAGER_SIZES: [(&str, u32); 4] = [("tiny", 0), ("small", 8), ("medium", 1), ("large", 3)];

pub(crate) fn register_commands(nodes: &mut Vec<Node<'static>>) {
    let root = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "spawn",
        argument: Argument::Literal,
        tag: None,
    });
    for (offset, (kind, sizes)) in [
        ("recruitPatrol", RECRUIT_SIZES.as_slice()),
        ("pillagerPatrol", ILLAGER_SIZES.as_slice()),
    ]
    .into_iter()
    .enumerate()
    {
        let parent = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(root),
            name: kind,
            argument: Argument::Literal,
            tag: None,
        });
        for (index, (name, _)) in sizes.iter().enumerate() {
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: Argument::Literal,
                tag: Some(SPAWN_TAG + offset as u64 * 10 + index as u64),
            });
        }
    }
}

pub(crate) fn handles(tag: u64) -> bool {
    (SPAWN_TAG..SPAWN_TAG + RECRUIT_SIZES.len() as u64).contains(&tag)
        || (SPAWN_TAG + 10..SPAWN_TAG + 10 + ILLAGER_SIZES.len() as u64).contains(&tag)
}

pub(crate) fn command(tag: u64, command: Command<'_>) -> i32 {
    let Some(player) = command.player else {
        command.reply("Patrol spawning requires an online player");
        return 0;
    };
    let spawned = player
        .with_entity_context(|world, entity| {
            let at = entity.view()?.position;
            let point = at.map(|n| n.floor() as i32);
            let mut seed = tick_count() ^ (entity.id() as u64).rotate_left(19);
            if tag < SPAWN_TAG + 10 {
                let (_, roll) = RECRUIT_SIZES.get((tag - SPAWN_TAG) as usize)?;
                Some(spawn_recruits(
                    world,
                    point,
                    &mut seed,
                    crate::config::patrols().despawn_minutes,
                    Some(*roll),
                ))
            } else {
                let (_, roll) = ILLAGER_SIZES.get((tag - SPAWN_TAG - 10) as usize)?;
                Some(spawn_illagers(
                    world,
                    point,
                    at,
                    entity.id(),
                    &mut seed,
                    Some(*roll),
                ))
            }
        })
        .flatten()
        .unwrap_or(false);
    command.reply(if spawned {
        "Patrol spawned"
    } else {
        "Patrol could not spawn"
    });
    i32::from(spawned)
}

fn composition(roll: u32) -> Vec<Member> {
    use Class::{
        Bowman as B, Crossbowman as C, Horseman as H, Nomad as N, Recruit as R, Shieldman as S,
    };
    let mut units = Vec::new();
    let mut add = |class, count, banner| units.extend(std::iter::repeat_n((class, banner), count));
    match roll {
        0 | 9 => {
            add(R, 2, false);
            add(S, 1, true);
            add(B, 2, false);
        }
        1 | 2 => {
            add(R, 3, false);
            add(S, 2, true);
            add(B, 2, false);
            add(C, 2, false);
            add(H, 2, true);
            add(N, 2, false);
        }
        3 | 4 => {
            add(R, 3, false);
            add(S, 3, true);
            add(B, 3, false);
            add(C, 3, false);
            add(H, 1, true);
            add(H, 2, false);
            add(N, 3, false);
        }
        5 | 6 => {
            add(R, 1, false);
            add(S, 1, true);
            add(B, 1, false);
        }
        7 | 8 => {
            add(R, 1, false);
            add(H, 2, true);
            add(N, 2, false);
        }
        10 | 11 => {
            add(R, 1, false);
            add(S, 2, true);
            add(B, 1, false);
            add(C, 1, false);
            add(H, 1, true);
            add(N, 1, false);
        }
        _ => {
            add(R, 3, false);
            add(S, 1, false);
            add(S, 1, true);
            add(H, 1, true);
            add(H, 2, false);
            add(N, 3, false);
        }
    }
    units
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn center(pos: [i32; 3]) -> [f64; 3] {
    [
        f64::from(pos[0]) + 0.5,
        f64::from(pos[1]),
        f64::from(pos[2]) + 0.5,
    ]
}

fn surface(world: World<'_>, origin: [i32; 3], spread: i32, seed: &mut u64) -> Option<[i32; 3]> {
    let x = origin[0] + random(seed, (spread * 2) as u32) as i32 - spread;
    let z = origin[2] + random(seed, (spread * 2) as u32) as i32 - spread;
    let y = world.surface_height(x, z, heightmap::WORLD_SURFACE)?;
    let feet = Pos { x, y, z };
    let below = Pos { y: y - 1, ..feet };
    if world.block_solid(below) != Some(true)
        || world.fluid_id(below).as_deref() != Some("minecraft:empty")
    {
        return None;
    }
    for dx in 0..=1 {
        for dz in 0..=1 {
            for dy in 0..=2 {
                let pos = Pos {
                    x: x + dx,
                    y: y + dy,
                    z: z + dz,
                };
                if !world
                    .collision_shape(pos)
                    .is_some_and(|shape| shape.is_empty())
                    || world.fluid_id(pos).as_deref() != Some("minecraft:empty")
                {
                    return None;
                }
            }
        }
    }
    Some([x, y, z])
}

fn openness(world: World<'_>, point: [i32; 3]) -> usize {
    let mut open = 0;
    for dx in -3..=3 {
        for dz in -3..=3 {
            for dy in 0..=1 {
                let pos = Pos {
                    x: point[0] + dx,
                    y: point[1] + dy,
                    z: point[2] + dz,
                };
                if world
                    .collision_shape(pos)
                    .is_some_and(|shape| shape.is_empty())
                {
                    open += 1;
                }
            }
        }
    }
    open
}

fn generate_route(world: World<'_>, origin: [i32; 3], seed: &mut u64) -> Vec<[i32; 3]> {
    (0..4 + random(seed, 3))
        .filter_map(|_| {
            (0..5)
                .filter_map(|_| surface(world, origin, 50, seed))
                .max_by_key(|point| openness(world, *point))
        })
        .collect()
}

fn nearest_waypoint(route: &[[i32; 3]], position: [f64; 3]) -> usize {
    route
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            distance(center(**a), position).total_cmp(&distance(center(**b), position))
        })
        .map_or(0, |(index, _)| index)
}

fn equipment(state: &mut Recruit, banner: bool, seed: &mut u64) {
    let class = state.class;
    let leader = class == Class::PatrolLeader;
    if leader || class == Class::Crossbowman || random(seed, 2) == 0 {
        let weapon = match class {
            Class::PatrolLeader => match random(seed, 8) {
                1 => "minecraft:iron_axe",
                2 | 3 => "minecraft:golden_axe",
                4 | 5 => "minecraft:golden_sword",
                _ => "minecraft:iron_sword",
            },
            Class::Bowman | Class::Nomad => "minecraft:bow",
            Class::Crossbowman => "minecraft:crossbow",
            _ => match random(seed, 8) {
                1 => "minecraft:stone_axe",
                2 | 3 => "minecraft:iron_sword",
                _ => "minecraft:stone_sword",
            },
        };
        state.equipment[0] = stack(weapon);
        state.equipment[2] = stack(if leader {
            "minecraft:iron_boots"
        } else {
            "minecraft:chainmail_boots"
        });
        state.equipment[3] = stack(if leader {
            "minecraft:iron_leggings"
        } else {
            "minecraft:chainmail_leggings"
        });
        state.equipment[4] = stack(if matches!(class, Class::Bowman | Class::Nomad) {
            "minecraft:chainmail_chestplate"
        } else {
            "minecraft:iron_chestplate"
        });
        state.equipment[5] = if leader {
            stack("minecraft:iron_helmet")
        } else {
            None
        };
        if class == Class::Recruit && random(seed, 8) >= 4 {
            state.equipment[1] = stack("minecraft:shield");
        }
        if matches!(class, Class::Bowman | Class::Nomad | Class::Crossbowman) {
            state.arrows = 24 + random(seed, 32) as u8;
        }
    }
    if banner {
        state.equipment[5] = stack("minecraft:green_banner");
    }
}

fn recruit_state(class: Class, position: [f64; 3], banner: bool, seed: &mut u64) -> Recruit {
    let mut state = Recruit::with_spawn_seed(class, position, *seed);
    state.cost = match class {
        Class::Recruit => 9,
        Class::Shieldman => 12,
        Class::Bowman | Class::Crossbowman => 16,
        Class::Horseman | Class::Nomad => 30,
        _ => 50,
    };
    state.hunger = 80;
    state.morale = if matches!(class, Class::Horseman | Class::Nomad) {
        75
    } else {
        65
    };
    state.level = random(seed, if class == Class::PatrolLeader { 4 } else { 3 }).max(1) as u16;
    state.xp = random(seed, 120);
    equipment(&mut state, banner, seed);
    state
}

fn spawn_recruits(
    world: World<'_>,
    point: [i32; 3],
    seed: &mut u64,
    minutes: u32,
    forced_roll: Option<u32>,
) -> bool {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    let roll = forced_roll.unwrap_or_else(|| random(seed, 13));
    let position = center(point);
    let route = generate_route(world, point, seed);
    let Some(leader_id) = mobs.spawn(world, Class::PatrolLeader.profile().id, position) else {
        return false;
    };
    let group = entities
        .with_entity(world, leader_id, |leader| {
            let uuid = mobs.uuid(leader)?;
            let mut state = recruit_state(Class::PatrolLeader, position, false, seed);
            state.roll_spawn_bonuses(world);
            state.group = Some(uuid);
            let index = nearest_waypoint(&route, position);
            state.patrol = Some(Patrol {
                remaining: minutes * 1200,
                route,
                index,
                leader: true,
            });
            initialize(
                leader,
                &state,
                if roll == 12 {
                    "Caravan Leader"
                } else {
                    "Patrol Leader"
                },
            )
            .then_some(uuid)
        })
        .flatten();
    let Some(group) = group else {
        let _ = entities.with_entity(world, leader_id, |mob| mob.discard());
        return false;
    };
    for (class, banner) in composition(roll) {
        let Some(id) = mobs.spawn(world, class.profile().id, position) else {
            continue;
        };
        let mut state = recruit_state(class, position, banner, seed);
        state.roll_spawn_bonuses(world);
        state.group = Some(group);
        state.patrol = Some(Patrol {
            remaining: minutes * 1200,
            route: Vec::new(),
            index: 0,
            leader: false,
        });
        let _ = entities.with_entity(world, id, |mob| {
            if !initialize(
                mob,
                &state,
                if roll == 12 {
                    "Caravan Guard"
                } else {
                    "Patrol"
                },
            ) {
                mob.discard();
            }
        });
    }
    if roll == 12 {
        spawn_caravan_civilians(world, position, group, seed);
    }
    true
}

fn initialize(mob: Entity<'_>, state: &Recruit, name: &str) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    let initialized = mobs.set_state(mob, &state.encode())
        && crate::units::sync_equipment_attributes(mob, state)
        && mobs.make_persistent(mob)
        && mob.set_custom_name(&serde_json::json!({"text": name}).to_string()) == Some(true);
    if initialized {
        crate::ai::sync_level_attributes(mob, state);
    }
    initialized
}

#[derive(Default)]
struct Timer {
    next: Option<u64>,
}

impl Timer {
    fn due(&mut self, now: u64, minutes: u32) -> bool {
        if self.next.is_some_and(|next| now >= next) {
            self.next = Some(now.saturating_add(u64::from(minutes) * 1200));
            true
        } else {
            self.next
                .get_or_insert_with(|| now.saturating_add(u64::from(minutes) * 1200));
            false
        }
    }
}

#[derive(Default)]
struct Timers {
    recruits: Timer,
    pillagers: Timer,
}

static TIMERS: OnceLock<Mutex<HashMap<&'static str, Timers>>> = OnceLock::new();

// Includes the first pillager, which is the leader.
fn illager_composition(roll: u32) -> [usize; 3] {
    match roll {
        1 | 2 => [7, 0, 3],
        3 | 4 => [14, 3, 7],
        8 | 9 => [3, 1, 1],
        _ => [7, 1, 4],
    }
}

fn outside_village(
    [x, y, z]: [i32; 3],
    close_to_village: impl FnOnce(Pos, u32) -> Option<bool>,
) -> bool {
    // An unavailable query cannot establish that the candidate is outside a village.
    close_to_village(Pos { x, y, z }, 2) == Some(false)
}

fn admit_illager_patrol_member(
    persistent: bool,
    configure: impl FnOnce() -> bool,
    discard: impl FnOnce(),
) -> bool {
    let admitted = persistent && configure();
    if !admitted {
        discard();
    }
    admitted
}

fn spawn_illagers(
    world: World<'_>,
    point: [i32; 3],
    target: [f64; 3],
    player: i32,
    seed: &mut u64,
    forced_roll: Option<u32>,
) -> bool {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    if mobs
        .require_extension(MobsExtension::RaiderPatrolState)
        .is_err()
    {
        return false;
    }
    let [x, y, z] = target;
    // Approximate getOnPos with the exposed player position and vanilla's ground offset.
    let target = Pos {
        x: x.floor() as i32,
        y: (y - 1.0e-5).floor() as i32,
        z: z.floor() as i32,
    };
    let mut position = center(point);
    position[1] += 2.;
    for (kind, count) in [
        "minecraft:pillager",
        "minecraft:witch",
        "minecraft:vindicator",
    ]
    .into_iter()
    .zip(illager_composition(
        forced_roll.unwrap_or_else(|| random(seed, 10)),
    )) {
        for index in 0..count {
            let leader = kind == "minecraft:pillager" && index == 0;
            let id = mobs.spawn_with_reason(
                world,
                kind,
                position,
                moddedmc_api::equipment::vanilla_spawn_reason::PATROL,
            );
            let admitted = id.and_then(|id| {
                entities.with_entity(world, id, |mob| {
                    if !admit_illager_patrol_member(
                        mobs.make_persistent(mob),
                        // Java's PATROL finalization makes each raider eligible.
                        || mobs.configure_raider_patrol_state(mob, target, leader, true),
                        || {
                            mob.discard();
                        },
                    ) {
                        return false;
                    }
                    if leader {
                        let _ = mob.set_custom_name(r#"{"text":"Pillager Leader"}"#);
                    }
                    true
                })
            });
            if leader && admitted != Some(true) {
                return false;
            }
        }
    }
    if let Some(effects) = crate::EFFECTS.get() {
        let _ = effects.play_sound(
            world,
            position,
            "minecraft:event.raid.horn",
            moddedmc_api::abi::SOUND_BLOCKS,
            15.,
            2.,
        );
    }
    let _ = entities.with_entity(world, player, |p| {
        mobs.message(p, "A Pillager Patrol Spawned next to you!", false)
    });
    true
}

pub(crate) fn tick(world: World<'_>, time: u64, _: &[ContentEvent]) {
    let config = crate::config::patrols();
    let (Some(dimension), Some(mobs), Some(entities)) =
        (world.dimension_id(), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    let (recruits_due, pillagers_due) = {
        let mut timers = TIMERS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let timers = timers.entry(dimension).or_default();
        (
            config.recruits && timers.recruits.due(time, config.recruit_minutes),
            config.pillagers && timers.pillagers.due(time, config.pillager_minutes),
        )
    };
    if (!recruits_due && !pillagers_due)
        || mobs.boolean_gamerule(world, "minecraft:spawn_patrols") != Some(true)
    {
        return;
    }
    let mut seed = time ^ (world.id() as u64).rotate_left(21);
    let players = entities.players(world);
    if players.is_empty() {
        return;
    }
    for (illagers, due, chance) in [
        (false, recruits_due, config.recruit_chance),
        (true, pillagers_due, config.pillager_chance),
    ] {
        if !due || f64::from(random(&mut seed, 100)) >= chance {
            continue;
        }
        let player = players[random(&mut seed, players.len() as u32) as usize];
        let Some(position) = entities
            .with_entity(world, player, |e| {
                (e.flags() & ENTITY_ALIVE != 0)
                    .then(|| e.view().map(|v| v.position))
                    .flatten()
            })
            .flatten()
        else {
            continue;
        };
        let origin = position.map(|n| n.floor() as i32);
        if let Some(point) = (0..10).find_map(|_| {
            surface(world, origin, 90, &mut seed).filter(|point| {
                !illagers
                    || outside_village(*point, |pos, sections| {
                        if mobs.raid_environment_allows_start(world, pos) != Some(true) {
                            return None;
                        }
                        mobs.close_to_village(world, pos, sections)
                    })
            })
        }) && distance(center(point), position) > 200.
        {
            if illagers {
                spawn_illagers(world, point, position, player, &mut seed, None);
            } else {
                spawn_recruits(world, point, &mut seed, config.despawn_minutes, None);
            }
        }
    }
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(patrol), Some(ai), Some(mobs), Some(entities)) =
        (&state.patrol, MOB_AI.get(), MOBS.get(), ENTITIES.get())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let target = if patrol.leader {
        patrol.route.get(patrol.index).copied().map(center)
    } else {
        state
            .group
            .and_then(|uuid| mobs.by_uuid(world, &uuid))
            .and_then(|id| {
                entities
                    .with_entity(world, id, |leader| {
                        let s = crate::ai::state(leader)?;
                        (s.owner.is_none()
                            && s.group == state.group
                            && leader.flags() & ENTITY_ALIVE != 0)
                            .then(|| leader.view().map(|v| v.position))
                            .flatten()
                    })
                    .flatten()
            })
    };
    let Some(target) = target else { return false };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            if phase == goal_phase::START || tick_count().is_multiple_of(20) {
                let Some(position) = mob.view().map(|v| v.position) else {
                    return false;
                };
                if distance(position, target) <= if patrol.leader { 5. } else { 9. } {
                    ai.stop(mob);
                    if patrol.leader {
                        let mut updated = state.clone();
                        if let Some(patrol) = updated.patrol.as_mut() {
                            patrol.advance();
                        }
                        let _ = mobs.set_state(mob, &updated.encode());
                    }
                } else {
                    let _ = ai.walk_to(mob, target, if patrol.leader { 1. } else { 0.7 });
                }
            }
            false
        }
        _ => false,
    }
}

pub(crate) fn maintain(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    let (Some(patrol), Some(mobs), Some(entities)) = (&state.patrol, MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    if patrol.remaining != 0 {
        let mut updated = state.clone();
        if let Some(patrol) = updated.patrol.as_mut() {
            patrol.remaining = patrol.remaining.saturating_sub(20);
        }
        let _ = mobs.set_state(mob, &updated.encode());
        return;
    }
    // Each 20-tick check represents 20 independent 1/800 despawn rolls.
    let mut seed = tick_count() ^ (mob.id() as u64).rotate_left(32);
    if (0..20).all(|_| random(&mut seed, 800) != 0) {
        return;
    }
    let Some(position) = mob.view().map(|v| v.position) else {
        return;
    };
    let nearest = entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |p| {
                    p.view().map(|v| distance(v.position, position))
                })
                .flatten()
        })
        .min_by(f64::total_cmp);
    if nearest.is_some_and(|squared| squared > 32. * 32.) {
        mob.discard();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illager_patrol_admits_only_persistent_configured_members() {
        for (persistent, configured, expected) in [
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            let mut configure_called = false;
            let mut discarded = false;
            let admitted = admit_illager_patrol_member(
                persistent,
                || {
                    configure_called = true;
                    configured
                },
                || discarded = true,
            );
            assert_eq!(configure_called, persistent);
            assert_eq!((admitted, discarded), (expected, !expected));
        }
    }

    #[test]
    fn illager_patrol_requires_confirmed_distance_from_village() {
        for (proximity, allowed) in [(Some(true), false), (Some(false), true), (None, false)] {
            let outside = outside_village([-17, 70, 33], |pos, sections| {
                assert_eq!(
                    pos,
                    Pos {
                        x: -17,
                        y: 70,
                        z: 33
                    }
                );
                assert_eq!(sections, 2);
                proximity
            });
            assert_eq!(outside, allowed);
        }
    }

    #[test]
    fn patrol_commands_cover_source_sizes_with_unique_tags() {
        let mut nodes = Vec::new();
        register_commands(&mut nodes);
        let tags: std::collections::HashSet<_> = nodes.iter().filter_map(|node| node.tag).collect();
        assert_eq!(tags.len(), 10);
        for tag in tags {
            assert!(handles(tag));
            assert!(
                !crate::upkeep::handles(tag),
                "patrol and upkeep share command tag {tag}"
            );
        }
        assert!(!handles(SPAWN_TAG + 6));
        assert!(!handles(SPAWN_TAG + 14));
        assert_eq!(
            RECRUIT_SIZES.map(|(_, roll)| composition(roll).len()),
            [3, 5, 7, 13, 18, 11]
        );
    }

    #[test]
    fn upstream_weights_and_group_sizes() {
        assert_eq!(
            (0..13).map(|r| composition(r).len()).collect::<Vec<_>>(),
            [5, 13, 13, 18, 18, 3, 3, 5, 5, 5, 7, 7, 11]
        );
        assert_eq!(
            composition(3)
                .iter()
                .filter(|(class, _)| *class == Class::Horseman)
                .count(),
            3
        );
    }

    #[test]
    fn timer_has_initial_delay_and_resets_after_attempt() {
        let mut timer = Timer::default();
        assert!(!timer.due(100, 1));
        assert!(!timer.due(1299, 1));
        assert!(timer.due(1300, 1));
        assert!(!timer.due(1300, 1));
        assert!(timer.due(2500, 1));
    }

    #[test]
    fn illager_weights_and_independent_timers() {
        assert_eq!(
            (0..10).map(illager_composition).collect::<Vec<_>>(),
            [
                [7, 1, 4],
                [7, 0, 3],
                [7, 0, 3],
                [14, 3, 7],
                [14, 3, 7],
                [7, 1, 4],
                [7, 1, 4],
                [7, 1, 4],
                [3, 1, 1],
                [3, 1, 1],
            ]
        );
        let mut timers = Timers::default();
        assert!(!timers.recruits.due(0, 30));
        assert!(!timers.pillagers.due(0, 45));
        assert!(timers.recruits.due(36_000, 30));
        assert!(!timers.pillagers.due(36_000, 45));
        assert!(timers.pillagers.due(54_000, 45));
        assert!(!timers.recruits.due(54_000, 30));
    }

    #[test]
    fn route_round_trips_and_hiring_clears_patrol() {
        let mut s = Recruit::new(Class::PatrolLeader, [0.; 3]);
        s.group = Some([1; 16]);
        s.patrol = Some(Patrol {
            remaining: 100,
            route: vec![[10, 0, 0], [0, 0, 0]],
            index: 1,
            leader: true,
        });
        assert_eq!(nearest_waypoint(&[[10, 0, 0], [0, 0, 0]], [0.; 3]), 1);
        assert_eq!(Recruit::decode(&s.encode()), Some(s.clone()));
        s.patrol.as_mut().expect("patrol").advance();
        assert_eq!(s.patrol.as_ref().expect("patrol").index, 0);
        assert!(s.hire([2; 16], [0.; 3]));
        assert!(s.patrol.is_none());
    }

    #[test]
    fn config_and_equipment_match_source_ranges() {
        let d = PatrolConfig::default();
        assert!(d.recruits && !d.pillagers);
        assert!((d.recruit_chance - 15.).abs() < f64::EPSILON);
        assert_eq!(d.recruit_minutes, 30);
        assert_eq!(d.despawn_minutes, 45);
        let mut seed = 42;
        let s = recruit_state(Class::PatrolLeader, [0.; 3], false, &mut seed);
        assert_eq!(s.cost, 50);
        assert_eq!(s.hunger, 80);
        assert_eq!(
            crate::model::item_id(s.equipment[5].as_deref().expect("helmet")).as_deref(),
            Some("minecraft:iron_helmet")
        );
    }
}
