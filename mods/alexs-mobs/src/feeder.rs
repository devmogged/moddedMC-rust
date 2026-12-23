//! BlockHummingbirdFeeder from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, ContentEvent, Placement, ShapeBox, State, World, WorldExtension,
    },
    entities::Entity,
    interaction::{self, BlockUseResult, UseBlock},
    mob_ai::{self, Goal, goal_control, goal_phase},
    tags,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

const ID: &str = "alexsmobs:hummingbird_feeder";
// The Java constant contains a typo; the released datapack uses this spelling.
const SWEETENERS: &str = "alexsmobs:hummingbird_feeder_sweeteners";
const BIRD: &str = "alexsmobs:hummingbird";
pub const SIP: u64 = 13;
pub const COOLDOWNS: u64 = 14;
pub const POLLINATE: u64 = 15;
const POLLINATES: &str = "alexsmobs:hummingbird_pollinates";
const POLLINATE_HEIGHTS: [i32; 17] = [-8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8];
type Feeders = HashMap<&'static str, HashSet<Pos>>;
static FULL: LazyLock<Mutex<Feeders>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static POLLINATABLE_CACHE: LazyLock<Mutex<HashMap<u32, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct BirdState {
    #[serde(rename = "HLPX", skip_serializing_if = "Option::is_none")]
    hlpx: Option<i32>,
    #[serde(rename = "HLPY", skip_serializing_if = "Option::is_none")]
    hlpy: Option<i32>,
    #[serde(rename = "HLPZ", skip_serializing_if = "Option::is_none")]
    hlpz: Option<i32>,
    #[serde(rename = "LocalX", skip_serializing_if = "Option::is_none")]
    local_x: Option<i32>,
    #[serde(rename = "LocalY", skip_serializing_if = "Option::is_none")]
    local_y: Option<i32>,
    #[serde(rename = "LocalZ", skip_serializing_if = "Option::is_none")]
    local_z: Option<i32>,
    #[serde(rename = "FlowerX", skip_serializing_if = "Option::is_none")]
    flower_x: Option<i32>,
    #[serde(rename = "FlowerY", skip_serializing_if = "Option::is_none")]
    flower_y: Option<i32>,
    #[serde(rename = "FlowerZ", skip_serializing_if = "Option::is_none")]
    flower_z: Option<i32>,
    #[serde(rename = "SearchX", skip_serializing_if = "Option::is_none")]
    search_x: Option<i32>,
    #[serde(rename = "SearchY", skip_serializing_if = "Option::is_none")]
    search_y: Option<i32>,
    #[serde(rename = "SearchZ", skip_serializing_if = "Option::is_none")]
    search_z: Option<i32>,
    #[serde(rename = "FlowerSearch", skip_serializing_if = "Option::is_none")]
    flower_search: Option<i32>,
    #[serde(rename = "FlowerIdle", skip_serializing_if = "Option::is_none")]
    flower_idle: Option<i32>,
    #[serde(rename = "FlowerTravel", skip_serializing_if = "Option::is_none")]
    flower_travel: Option<i32>,
    #[serde(rename = "CropsPollinated", skip_serializing_if = "Option::is_none")]
    crops_pollinated: Option<i32>,
    #[serde(rename = "PollinateCooldown", skip_serializing_if = "Option::is_none")]
    pollinate_cooldown: Option<i32>,
    #[serde(rename = "SipCooldown", skip_serializing_if = "Option::is_none")]
    sip_cooldown: Option<i32>,
    #[serde(rename = "RunCooldown", skip_serializing_if = "Option::is_none")]
    run_cooldown: Option<i32>,
    #[serde(rename = "LoopSoundTick", skip_serializing_if = "Option::is_none")]
    loop_sound_tick: Option<i32>,
    #[serde(rename = "IdleAtFlowerTime", skip_serializing_if = "Option::is_none")]
    idle_at_flower_time: Option<i32>,
}

const BIRD_CACHE_SHARDS: usize = 16;
const BIRD_CACHE_CAP: usize = 256;
static BIRD_CACHE: LazyLock<[Mutex<HashMap<i32, BirdState>>; BIRD_CACHE_SHARDS]> =
    LazyLock::new(|| std::array::from_fn(|_| Mutex::new(HashMap::new())));

impl BirdState {
    fn memory(self) -> Option<Pos> {
        Some(Pos {
            x: self.hlpx?,
            y: self.hlpy?,
            z: self.hlpz?,
        })
    }

    fn set_memory(&mut self, pos: Pos) {
        self.hlpx = Some(pos.x);
        self.hlpy = Some(pos.y);
        self.hlpz = Some(pos.z);
    }

    fn local(self) -> Option<Pos> {
        Some(Pos {
            x: self.local_x?,
            y: self.local_y?,
            z: self.local_z?,
        })
    }

    fn set_local(&mut self, pos: Pos) {
        self.local_x = Some(pos.x);
        self.local_y = Some(pos.y);
        self.local_z = Some(pos.z);
    }

    fn clear_local(&mut self) {
        self.local_x = None;
        self.local_y = None;
        self.local_z = None;
        self.idle_at_flower_time = None;
    }

    fn flower(self) -> Option<Pos> {
        Some(Pos {
            x: self.flower_x?,
            y: self.flower_y?,
            z: self.flower_z?,
        })
    }

    fn set_flower(&mut self, pos: Pos) {
        self.flower_x = Some(pos.x);
        self.flower_y = Some(pos.y);
        self.flower_z = Some(pos.z);
    }

    fn clear_flower(&mut self) {
        self.flower_x = None;
        self.flower_y = None;
        self.flower_z = None;
        self.flower_idle = None;
        self.flower_travel = None;
    }

    fn search_origin(self) -> Option<Pos> {
        Some(Pos {
            x: self.search_x?,
            y: self.search_y?,
            z: self.search_z?,
        })
    }

    fn set_search_origin(&mut self, pos: Pos) {
        self.search_x = Some(pos.x);
        self.search_y = Some(pos.y);
        self.search_z = Some(pos.z);
    }

    fn load(mob: Entity<'_>) -> Self {
        let id = mob.id();
        if id != 0
            && let Ok(shard) = BIRD_CACHE[(id as usize) & (BIRD_CACHE_SHARDS - 1)].lock()
            && let Some(&cached) = shard.get(&id)
        {
            return cached;
        }
        let state = mob
            .data(BIRD)
            .and_then(|b| fastnbt::from_bytes::<Self>(&b).ok())
            .unwrap_or_default();
        if id != 0
            && let Ok(mut shard) = BIRD_CACHE[(id as usize) & (BIRD_CACHE_SHARDS - 1)].lock()
        {
            if shard.len() >= BIRD_CACHE_CAP && !shard.contains_key(&id) {
                shard.clear();
            }
            shard.insert(id, state);
        }
        state
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let ok = fastnbt::to_bytes(&self).is_ok_and(|bytes| mob.set_data(BIRD, &bytes));
        let id = mob.id();
        if ok
            && id != 0
            && let Ok(mut shard) = BIRD_CACHE[(id as usize) & (BIRD_CACHE_SHARDS - 1)].lock()
        {
            if shard.len() >= BIRD_CACHE_CAP && !shard.contains_key(&id) {
                shard.clear();
            }
            shard.insert(id, self);
        }
        ok
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    for extension in [
        WorldExtension::CompareState,
        WorldExtension::FaceSturdy,
        WorldExtension::Raycast,
        WorldExtension::Bonemeal,
    ] {
        content.require_extension(extension)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Feeder {
    contents: u8,
    hanging: bool,
    waterlogged: bool,
}

impl Feeder {
    fn all() -> impl Iterator<Item = Self> {
        (0..4).flat_map(|contents| {
            [false, true].into_iter().flat_map(move |hanging| {
                [false, true].into_iter().map(move |waterlogged| Self {
                    contents,
                    hanging,
                    waterlogged,
                })
            })
        })
    }

    fn properties(self) -> String {
        format!(
            "contents={},hanging={},waterlogged={}",
            self.contents, self.hanging, self.waterlogged
        )
    }

    fn id(self, content: content::Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }

    fn filled(self, ingredient: Ingredient) -> Option<Self> {
        let contents = match (self.contents, ingredient) {
            (0, Ingredient::Water) => 1,
            (0, Ingredient::Sweetener) => 2,
            (1, Ingredient::Sweetener) | (2, Ingredient::Water) => 3,
            _ => return None,
        };
        Some(Self { contents, ..self })
    }
}

#[derive(Clone, Copy)]
enum Ingredient {
    Water,
    Sweetener,
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(missing)?;
    let variants: Vec<_> = Feeder::all().collect();
    let properties: Vec<_> = variants.iter().map(|state| state.properties()).collect();
    let states: Vec<_> = variants
        .iter()
        .zip(&properties)
        .map(|(state, properties)| State {
            properties,
            // Non-luminous waterloggable physical carrier; the source shape
            // and material are registered independently below.
            physical: if state.waterlogged {
                "minecraft:iron_chain[axis=y,waterlogged=true]"
            } else {
                "minecraft:iron_chain[axis=y,waterlogged=false]"
            },
            model: if state.hanging {
                "minecraft:block/lantern_hanging"
            } else {
                "minecraft:block/lantern"
            },
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: if state.hanging {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 16, 12],
                }]
            } else {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 12, 12],
                }]
            },
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Hummingbird Feeder",
            entity: "",
            item_model: "minecraft:item/lantern",
            states: &states,
        },
        Some(place),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:lantern",
            hardness: Some(0.5),
            map_color: Some("color_orange"),
        },
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_block(reg, use_feeder)?;
    content.on_tick(reg, track_feeders)?;
    let ai = mob_ai::require().map_err(missing)?;
    for (key, priority, controls) in [
        (SIP, 4, goal_control::MOVE | goal_control::JUMP),
        (POLLINATE, 4, goal_control::MOVE | goal_control::JUMP),
        (COOLDOWNS, 0, 0),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: BIRD,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

fn full_state(content: content::Content, id: u32) -> Option<Feeder> {
    Feeder::all()
        .filter(|s| s.contents == 3)
        .find(|s| s.id(content) == Some(id))
}

fn track_feeders(world: World<'_>, now: u64, events: &[ContentEvent]) {
    super::anthill::tick(world, now, events);
    super::carver::tick(world, now);
    super::triops::tick_eggs(world, events);
    super::pack6f_blocks::tick(world, events);
    super::sculk_boomer::tick(world, now, events);
    super::skunk_spray::tick(world);
    super::sea_bear::tick_spawner(world);
    super::pupfish_colony::tick(world, now);
    super::pack6_weapons::tick(world);
    super::cachalot_whale::tick_beached_spawner(world, now);
    if let Ok(es) = moddedmc_api::entities::require() {
        let players = es.players(world);
        if !players.is_empty() {
            super::jerboa::tick_fleet(world, es, &players);
            super::pack6k_items::tick(world, es, &players);
            super::equipment::tick_shells(world, es, &players, now);
            super::tendon_whip::tick_players(world, es, &players);
        }
    }
    if events.is_empty() {
        return;
    }
    super::rainbow_glass::tick(world, events);
    super::pack6j_blocks::tick(world, events);
    super::pack6m_blocks::tick(world, events);
    super::gust::restore_maker_ticks(world, events);
    super::pack3_peel::check_support(world, events);
    let (Some(dimension), Ok(content)) = (world.dimension_id(), content::require()) else {
        return;
    };
    let mut index = FULL.lock().unwrap_or_else(|e| e.into_inner());
    let positions = index.entry(dimension).or_default();
    for event in events {
        if event.reason != content::UNLOADED && full_state(content, event.state).is_some() {
            positions.insert(event.position);
        } else {
            positions.remove(&event.position);
        }
    }
}

fn full_at(world: World<'_>, content: content::Content, pos: Pos) -> Option<(u32, Feeder)> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    Some((state[0], full_state(content, state[0])?))
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn nearest(world: World<'_>, content: content::Content, position: [f64; 3]) -> Option<Pos> {
    let origin = position.map(f64::floor);
    let index = FULL.lock().unwrap_or_else(|e| e.into_inner());
    index
        .get(world.dimension_id()?)?
        .iter()
        .copied()
        .filter(|p| distance_squared(origin, [p.x.into(), p.y.into(), p.z.into()]) <= 64. * 64.)
        .filter(|p| full_at(world, content, *p).is_some())
        .min_by(|a, b| {
            distance_squared(position, [a.x.into(), a.y.into(), a.z.into()]).total_cmp(
                &distance_squared(position, [b.x.into(), b.y.into(), b.z.into()]),
            )
        })
}

fn next_loop_sound(tick: i32) -> (bool, i32) {
    (tick == 0, if tick >= 27 { 0 } else { tick + 1 })
}

pub(super) fn remembered_feeder(mob: Entity<'_>) -> Option<Pos> {
    BirdState::load(mob).memory()
}
const SEARCH_BATCH: usize = 256;
static SEARCH: LazyLock<Vec<[i32; 3]>> = LazyLock::new(|| {
    let mut offsets = Vec::new();
    for x in -32i32..=32 {
        for z in -32i32..=32 {
            for y in -8i32..=8 {
                offsets.push([x, y, z]);
            }
        }
    }
    offsets.sort_unstable_by_key(|[x, y, z]| x * x + y * y + z * z);
    offsets
});

fn flower_center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

fn pollinatable(content: content::Content, id: u32) -> bool {
    if id == moddedmc_api::abi::UNLOADED_STATE {
        return false;
    }
    if let Ok(cache) = POLLINATABLE_CACHE.lock()
        && let Some(&hit) = cache.get(&id)
    {
        return hit;
    }
    let result = content.describe_state(id).is_some_and(|s| {
        tags::require()
            .is_ok_and(|tags| tags.contains("block", POLLINATES, s.split('[').next().unwrap_or(&s)))
    });
    if let Ok(mut cache) = POLLINATABLE_CACHE.lock() {
        cache.insert(id, result);
    }
    result
}

fn visible(world: World<'_>, mob: Entity<'_>, mut from: [f64; 3], pos: Pos) -> bool {
    from[1] += mob.eye_height().unwrap_or(0.4);
    world
        .raycast(from, flower_center(pos), Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none() || block == Some(pos))
}

fn search_flower(
    world: World<'_>,
    content: content::Content,
    mob: Entity<'_>,
    view: [f64; 3],
    state: &mut BirdState,
) -> Option<Pos> {
    let here = Pos {
        x: view[0].floor() as i32,
        y: view[1].floor() as i32,
        z: view[2].floor() as i32,
    };
    let origin = state
        .search_origin()
        .filter(|p| distance_squared(flower_center(*p), view) <= 9.)
        .unwrap_or(here);
    let mut start = state.flower_search.unwrap_or(0).max(0) as usize;
    if state.search_origin() != Some(origin) || start >= SEARCH.len() {
        start = 0;
    }
    if start == 0
        && let Some(None) = world.find_tagged_block(origin, 32, &POLLINATE_HEIGHTS, POLLINATES)
    {
        return None;
    }
    state.set_search_origin(origin);
    let end = (start + SEARCH_BATCH).min(SEARCH.len());
    let slice = &SEARCH[start..end];
    let len = slice.len();
    let mut positions = [Pos { x: 0, y: 0, z: 0 }; SEARCH_BATCH];
    for (slot, [x, y, z]) in positions[..len].iter_mut().zip(slice) {
        *slot = Pos {
            x: origin.x.saturating_add(*x),
            y: origin.y.saturating_add(*y),
            z: origin.z.saturating_add(*z),
        };
    }
    let mut states = [0u32; SEARCH_BATCH];
    state.flower_search = Some(end as i32);
    if !world.read(&positions[..len], &mut states[..len]) {
        return None;
    }
    let mut last_id = moddedmc_api::abi::UNLOADED_STATE;
    let mut last_ok = false;
    for (&pos, &id) in positions[..len].iter().zip(&states[..len]) {
        let ok = if id == last_id {
            last_ok
        } else {
            last_id = id;
            last_ok = pollinatable(content, id);
            last_ok
        };
        if ok && visible(world, mob, view, pos) {
            state.flower_search = None;
            return Some(pos);
        }
    }
    None
}

fn pollination_count(state: &mut BirdState) -> bool {
    let crops = state.crops_pollinated.unwrap_or(0).saturating_add(1);
    let grow = crops > 3;
    state.crops_pollinated = Some(if grow { 0 } else { crops });
    state.pollinate_cooldown = Some(200);
    grow
}

fn pollination(
    world: World<'_>,
    content: content::Content,
    ai: mob_ai::MobAi,
    mob: Entity<'_>,
    view: [f64; 3],
    state: &mut BirdState,
    phase: u32,
) -> bool {
    let ready = state.pollinate_cooldown.unwrap_or(0) <= 0
        && moddedmc_api::mobs::require().is_ok_and(|mobs| mobs.age(mob).unwrap_or(0) >= 0);
    let target = state.flower();
    let valid = |pos| {
        let mut block = [0];
        (world.read(&[pos], &mut block)
            && pollinatable(content, block[0])
            && visible(world, mob, view, pos))
        .then_some(block[0])
    };
    match phase {
        goal_phase::CAN_START if ready => {
            if let Some(pos) = search_flower(world, content, mob, view, state) {
                state.set_flower(pos);
                state.flower_idle = Some(0);
                state.flower_travel = Some(0);
                return true;
            }
        }
        goal_phase::CONTINUE => {
            return ready
                && state.flower_travel.unwrap_or(0) < 1200
                && target.and_then(valid).is_some();
        }
        goal_phase::STOP => {
            state.clear_flower();
        }
        goal_phase::TICK if ready => {
            if let Some(pos) = target
                && let Some(id) = valid(pos)
            {
                let center = flower_center(pos);
                let close = (view[0].floor() - f64::from(pos.x)).powi(2)
                    + (view[2].floor() - f64::from(pos.z)).powi(2)
                    < 9.
                    && (view[1] - f64::from(pos.y)).abs() <= 2.;
                if close {
                    ai.look_at(mob, center);
                    let idle = state.flower_idle.unwrap_or(0);
                    if idle >= 20 {
                        if let Ok(effects) = moddedmc_api::effects::require() {
                            effects.particles(
                                world,
                                "minecraft:happy_villager",
                                center,
                                [0.3; 3],
                                0.,
                                8,
                            );
                        }
                        if pollination_count(state)
                            && content.describe_state(id).is_some_and(|s| {
                                matches!(
                                    s.split('[').next(),
                                    Some(
                                        "minecraft:wheat"
                                            | "minecraft:carrots"
                                            | "minecraft:potatoes"
                                            | "minecraft:beetroots"
                                            | "minecraft:torchflower_crop"
                                    )
                                )
                            })
                        {
                            world.bonemeal(pos, id);
                        }
                    } else {
                        state.flower_idle = Some(idle + 1);
                    }
                } else {
                    let speed = if distance_squared(view, center) >= 3. {
                        0.3
                    } else {
                        1.
                    };
                    ai.move_control_target(mob, [center[0], center[1] + 0.5, center[2]], speed);
                    state.flower_travel = Some(state.flower_travel.unwrap_or(0).saturating_add(1));
                }
            }
        }
        _ => (),
    }
    false
}

pub fn goal(key: u64, phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(content), Ok(ai), Some(view)) = (content::require(), mob_ai::require(), mob.view())
    else {
        return false;
    };
    let mut state = BirdState::load(mob);
    let old = state;
    let ready = state.sip_cooldown.unwrap_or(0) <= 0;
    let result = if key == COOLDOWNS {
        if phase == goal_phase::TICK {
            let (play, next) = next_loop_sound(state.loop_sound_tick.unwrap_or(0));
            if play {
                super::desert::mob_sound(world, mob, "alexsmobs:hummingbird_loop", 0.33);
            }
            state.loop_sound_tick = Some(next);
            if let Some(n) = state.sip_cooldown
                && n > 0
            {
                state.sip_cooldown = Some(n - 1);
            }
            if let Some(n) = state.pollinate_cooldown
                && n > 0
            {
                state.pollinate_cooldown = Some(n - 1);
            }
        }
        matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
    } else if key == POLLINATE {
        pollination(world, content, ai, mob, view.position, &mut state, phase)
    } else {
        match phase {
            goal_phase::CAN_START if ready => {
                let delay = state.run_cooldown.unwrap_or(0);
                if delay > 0 {
                    // The release resets the delay on a failed canUse, even while counting it down.
                    state.run_cooldown = Some(400 + super::random(600) as i32);
                    false
                } else if let Some(pos) = state
                    .memory()
                    .filter(|p| full_at(world, content, *p).is_some())
                    .or_else(|| nearest(world, content, view.position))
                {
                    state.set_local(pos);
                    true
                } else {
                    state.run_cooldown = Some(400 + super::random(600) as i32);
                    false
                }
            }
            goal_phase::CONTINUE => {
                ready
                    && state
                        .local()
                        .is_some_and(|p| full_at(world, content, p).is_some())
            }
            goal_phase::STOP => {
                state.clear_local();
                false
            }
            goal_phase::TICK => {
                if let Some(pos) = state.local()
                    && let Some((id, feeder)) = full_at(world, content, pos)
                {
                    let center = [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.1,
                        f64::from(pos.z) + 0.5,
                    ];
                    let above = view.position[1] > f64::from(pos.y);
                    let target = if above && !view.on_ground {
                        center
                    } else {
                        [
                            f64::from(pos.x) + super::random(4) as f64 - 2.,
                            view.position[1] + 1.,
                            f64::from(pos.z) + super::random(4) as f64 - 2.,
                        ]
                    };
                    ai.move_control_target(mob, target, 1.);
                    if above && distance_squared(view.position, center) < 2.5 * 2.5 {
                        ai.look_at(mob, center);
                        state.set_memory(pos);
                        let idle = state.idle_at_flower_time.unwrap_or(0) + 1;
                        state.idle_at_flower_time = Some(idle);
                        if idle > 55 {
                            let crops = state.crops_pollinated.unwrap_or(0);
                            if crops > 2
                                && super::random(25) == 0
                                && let Some(empty) = (Feeder {
                                    contents: 0,
                                    ..feeder
                                })
                                .id(content)
                            {
                                world.compare_state(pos, id, empty);
                            }
                            state.crops_pollinated = Some(crops.saturating_add(1));
                            state.sip_cooldown = Some(120 + super::random(1200) as i32);
                            state.pollinate_cooldown =
                                Some((old.pollinate_cooldown.unwrap_or(0) / 3).max(0));
                            state.run_cooldown = Some(400 + super::random(600) as i32);
                            state.clear_local();
                        }
                    }
                }
                false
            }
            _ => false,
        }
    };
    if state != old && !state.save(mob) {
        return false;
    }
    result
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    let content = content::require().ok()?;
    let name = content.describe_state(placement.state)?;
    if name.split('[').next() == Some(super::pack6n_table::ID) {
        return super::pack6n_table::place(placement);
    }
    if name.split('[').next() == Some(super::pack6m_blocks::MUCUS) {
        return super::pack6m_blocks::place(placement);
    }
    if name.split('[').next() == Some(super::rainbow_glass::ID) {
        return super::rainbow_glass::place(placement);
    }
    if name.starts_with(super::pack6f_blocks::CAPSID)
        || name.starts_with(super::pack6f_blocks::BEAK)
        || name.starts_with(super::pack6f_blocks::EFFIGY)
    {
        return super::pack6f_blocks::place(placement);
    }
    if name.starts_with("alexsmobs:gustmaker") {
        return super::gust::place(placement);
    }
    if name.split('[').next() == Some(super::sculk_boomer::ID) {
        return super::sculk_boomer::place(placement);
    }
    if content.state(super::pack3_peel::ID) == Some(placement.state) {
        return super::pack3_peel::place(placement);
    }
    let waterlogged = placement.world.fluid_id(placement.position)?.as_str() == "minecraft:water";
    let prefer_hanging = placement.pitch < 0.;
    // shortcut: full-face support approximates vanilla center support; the
    // placement ABI cannot reject an unsupported placement.
    for hanging in [prefer_hanging, !prefer_hanging] {
        let support = Pos {
            y: placement.position.y + if hanging { 1 } else { -1 },
            ..placement.position
        };
        if placement
            .world
            .face_sturdy(support, if hanging { 0 } else { 1 })
        {
            return Feeder {
                contents: 0,
                hanging,
                waterlogged,
            }
            .id(content);
        }
    }
    None
}

fn water_bottle(stack: &super::MobNbt) -> bool {
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:potion") {
        return false;
    }
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(potion)) = components.get("minecraft:potion_contents") else {
        return false;
    };
    // ItemStack.isSameItemSameTags with a freshly created water bottle.
    components.len() == 1
        && potion.len() == 1
        && matches!(potion.get("potion"), Some(Value::String(id)) if id == "minecraft:water")
}

fn use_feeder(click: &mut UseBlock<'_>) -> BlockUseResult {
    let Ok(content) = content::require() else {
        return BlockUseResult::Pass;
    };
    if let Some(block) = content.describe_state(click.state)
        && let Some(result) = super::anthill::use_block(click, &block)
            .or_else(|| super::terrapin::stack_eggs(click, &block))
    {
        return result;
    }
    if content
        .describe_state(click.state)
        .is_some_and(|name| name.starts_with(super::skunk_spray::SPRAY))
    {
        return super::skunk_spray::bottle_collect(click);
    }
    if content
        .describe_state(click.state)
        .is_some_and(|state| state.split('[').next() == Some(super::pack6n_table::ID))
    {
        return super::transmutation::use_block(click);
    }
    if content
        .describe_state(click.state)
        .is_some_and(|name| name.starts_with(super::pack6f_blocks::CAPSID))
    {
        return super::pack6f_blocks::use_capsid(click);
    }
    let Some(state) = Feeder::all().find(|state| state.id(content) == Some(click.state)) else {
        return BlockUseResult::Pass;
    };
    let Some(stack) = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
    else {
        return BlockUseResult::Fail;
    };
    let ingredient = if water_bottle(&stack) {
        Ingredient::Water
    } else if matches!(stack.get("id"), Some(Value::String(id)) if tags::require().is_ok_and(|tags| tags.contains("item", SWEETENERS, id)))
    {
        Ingredient::Sweetener
    } else {
        return BlockUseResult::Fail;
    };
    let Some(next) = state.filled(ingredient).and_then(|state| state.id(content)) else {
        return BlockUseResult::Fail;
    };
    if click.stack.count() == 0 || !click.world.compare_state(click.position, click.state, next) {
        return BlockUseResult::Fail;
    }
    if !click.creative {
        if matches!(ingredient, Ingredient::Water) {
            let bottle = super::MobNbt::from([
                ("id".into(), Value::String("minecraft:glass_bottle".into())),
                ("count".into(), Value::Int(1)),
            ]);
            if !fastnbt::to_bytes(&bottle).is_ok_and(|bytes| click.give(&bytes)) {
                click.world.compare_state(click.position, next, click.state);
                return BlockUseResult::Fail;
            }
        }
        click.stack.shrink(1);
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bird_state_nbt_roundtrip_matches_legacy_keys() {
        let legacy = super::super::MobNbt::from([
            ("HLPX".into(), Value::Int(12)),
            ("HLPY".into(), Value::Int(64)),
            ("HLPZ".into(), Value::Int(-30)),
            ("LocalX".into(), Value::Int(1)),
            ("LocalY".into(), Value::Int(2)),
            ("LocalZ".into(), Value::Int(3)),
            ("FlowerX".into(), Value::Int(4)),
            ("FlowerY".into(), Value::Int(5)),
            ("FlowerZ".into(), Value::Int(6)),
            ("SearchX".into(), Value::Int(7)),
            ("SearchY".into(), Value::Int(8)),
            ("SearchZ".into(), Value::Int(9)),
            ("FlowerSearch".into(), Value::Int(512)),
            ("FlowerIdle".into(), Value::Int(11)),
            ("FlowerTravel".into(), Value::Int(22)),
            ("CropsPollinated".into(), Value::Int(3)),
            ("PollinateCooldown".into(), Value::Int(150)),
            ("SipCooldown".into(), Value::Int(40)),
            ("RunCooldown".into(), Value::Int(500)),
            ("LoopSoundTick".into(), Value::Int(19)),
            ("IdleAtFlowerTime".into(), Value::Int(33)),
        ]);
        let bytes = fastnbt::to_bytes(&legacy).expect("legacy encode");
        let decoded: BirdState = fastnbt::from_bytes(&bytes).expect("typed decode");
        assert_eq!(
            decoded.memory(),
            Some(Pos {
                x: 12,
                y: 64,
                z: -30
            })
        );
        assert_eq!(decoded.local(), Some(Pos { x: 1, y: 2, z: 3 }));
        assert_eq!(decoded.flower(), Some(Pos { x: 4, y: 5, z: 6 }));
        assert_eq!(decoded.search_origin(), Some(Pos { x: 7, y: 8, z: 9 }));
        assert_eq!(decoded.flower_search, Some(512));
        assert_eq!(decoded.loop_sound_tick, Some(19));

        let reencoded = fastnbt::to_bytes(&decoded).expect("typed encode");
        let roundtripped: super::super::MobNbt =
            fastnbt::from_bytes(&reencoded).expect("legacy decode");
        assert_eq!(roundtripped, legacy);
    }
}
