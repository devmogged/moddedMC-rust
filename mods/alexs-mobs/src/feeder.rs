//! BlockHummingbirdFeeder from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, ContentEvent, Placement, ShapeBox, State, World,
        WorldExtension, placement,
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
type Feeders = HashMap<&'static str, HashSet<Pos>>;
static FULL: LazyLock<Mutex<Feeders>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    placement::require()?;
    for extension in [
        WorldExtension::CompareState,
        WorldExtension::SupportFaces,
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
        None,
    )?;
    placement::require()
        .map_err(missing)?
        .set(reg, ID, player_place_feeder, |_| false, true)?;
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

fn number(state: &super::MobNbt, key: &str) -> i32 {
    match state.get(key) {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

fn next_loop_sound(tick: i32) -> (bool, i32) {
    (tick == 0, if tick >= 27 { 0 } else { tick + 1 })
}

fn position(state: &super::MobNbt, keys: [&str; 3]) -> Option<Pos> {
    let [
        Some(Value::Int(x)),
        Some(Value::Int(y)),
        Some(Value::Int(z)),
    ] = keys.map(|key| state.get(key))
    else {
        return None;
    };
    Some(Pos {
        x: *x,
        y: *y,
        z: *z,
    })
}

const MEMORY: [&str; 3] = ["HLPX", "HLPY", "HLPZ"];
pub(super) fn remembered_feeder(mob: Entity<'_>) -> Option<Pos> {
    position(&load_bird_nbt(mob), MEMORY)
}
const LOCAL: [&str; 3] = ["LocalX", "LocalY", "LocalZ"];
const FLOWER: [&str; 3] = ["FlowerX", "FlowerY", "FlowerZ"];
const POLLINATE_Y_OFFSETS: [i32; 17] = [0, -1, 1, -2, 2, -3, 3, -4, 4, -5, 5, -6, 6, -7, 7, -8, 8];
const SEARCH_BATCH: usize = 256;
const BIRD_CACHE_SHARDS: usize = 16;
const BIRD_CACHE_SHARD_CAP: usize = 256;

#[derive(Default)]
struct BirdTransient {
    loop_sound_tick: i32,
    flower_search: usize,
    search_origin: Option<Pos>,
}

struct BirdNbtEntry {
    raw: Vec<u8>,
    parsed: super::MobNbt,
}

fn transient_shard(entity_id: i32) -> &'static Mutex<HashMap<i32, BirdTransient>> {
    static SHARDS: std::sync::OnceLock<[Mutex<HashMap<i32, BirdTransient>>; BIRD_CACHE_SHARDS]> =
        std::sync::OnceLock::new();
    let shards = SHARDS.get_or_init(|| std::array::from_fn(|_| Mutex::new(HashMap::new())));
    &shards[(entity_id.cast_unsigned() as usize) & (BIRD_CACHE_SHARDS - 1)]
}

fn nbt_shard(entity_id: i32) -> &'static Mutex<HashMap<i32, BirdNbtEntry>> {
    static SHARDS: std::sync::OnceLock<[Mutex<HashMap<i32, BirdNbtEntry>>; BIRD_CACHE_SHARDS]> =
        std::sync::OnceLock::new();
    let shards = SHARDS.get_or_init(|| std::array::from_fn(|_| Mutex::new(HashMap::new())));
    &shards[(entity_id.cast_unsigned() as usize) & (BIRD_CACHE_SHARDS - 1)]
}

fn load_bird_nbt(mob: Entity<'_>) -> super::MobNbt {
    let raw = mob.data(BIRD).unwrap_or_default();
    if raw.is_empty() {
        return super::MobNbt::new();
    }
    let id = mob.id();
    if id != 0 {
        let guard = nbt_shard(id)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get(&id)
            && entry.raw == raw
        {
            return entry.parsed.clone();
        }
    }
    let parsed = fastnbt::from_bytes::<super::MobNbt>(&raw).unwrap_or_default();
    if id != 0 {
        let mut guard = nbt_shard(id)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= BIRD_CACHE_SHARD_CAP && !guard.contains_key(&id) {
            guard.clear();
        }
        guard.insert(
            id,
            BirdNbtEntry {
                raw,
                parsed: parsed.clone(),
            },
        );
    }
    parsed
}

fn save_bird_nbt(mob: Entity<'_>, state: &super::MobNbt) -> bool {
    let Ok(bytes) = fastnbt::to_bytes(state) else {
        return false;
    };
    if !mob.set_data(BIRD, &bytes) {
        return false;
    }
    let id = mob.id();
    if id != 0 {
        let mut guard = nbt_shard(id)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= BIRD_CACHE_SHARD_CAP && !guard.contains_key(&id) {
            guard.clear();
        }
        guard.insert(
            id,
            BirdNbtEntry {
                raw: bytes,
                parsed: state.clone(),
            },
        );
    }
    true
}

static POLLINATABLE_CACHE: LazyLock<Mutex<(u64, HashMap<u32, bool>)>> =
    LazyLock::new(|| Mutex::new((0, HashMap::new())));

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
fn remember(state: &mut super::MobNbt, keys: [&str; 3], pos: Pos) {
    for (key, n) in keys.into_iter().zip([pos.x, pos.y, pos.z]) {
        state.insert(key.into(), Value::Int(n));
    }
}

fn clear_local(state: &mut super::MobNbt) {
    for key in LOCAL {
        state.remove(key);
    }
    state.remove("IdleAtFlowerTime");
}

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
    let generation = super::resource_generation();
    if generation != 0 {
        let guard = POLLINATABLE_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.0 == generation
            && let Some(&cached) = guard.1.get(&id)
        {
            return cached;
        }
    }
    let matched = content.describe_state(id).is_some_and(|s| {
        tags::require()
            .is_ok_and(|tags| tags.contains("block", POLLINATES, s.split('[').next().unwrap_or(&s)))
    });
    if generation != 0 && super::resource_generation() == generation {
        let mut guard = POLLINATABLE_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.0 != generation {
            guard.0 = generation;
            guard.1.clear();
        }
        if guard.1.len() >= 4096 {
            guard.1.clear();
        }
        guard.1.insert(id, matched);
    }
    matched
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
) -> Option<Pos> {
    let here = Pos {
        x: view[0].floor() as i32,
        y: view[1].floor() as i32,
        z: view[2].floor() as i32,
    };
    let id = mob.id();
    let (origin, start) = if id != 0 {
        let mut guard = transient_shard(id)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= BIRD_CACHE_SHARD_CAP && !guard.contains_key(&id) {
            guard.clear();
        }
        let entry = guard.entry(id).or_default();
        let origin = entry
            .search_origin
            .filter(|p| distance_squared(flower_center(*p), view) <= 9.)
            .unwrap_or(here);
        let mut start = entry.flower_search;
        if entry.search_origin != Some(origin) || start >= SEARCH.len() {
            start = 0;
        }
        entry.search_origin = Some(origin);
        (origin, start)
    } else {
        (here, 0)
    };
    if start == 0
        && let Some(None) = world.find_tagged_block(origin, 32, &POLLINATE_Y_OFFSETS, POLLINATES)
    {
        return None;
    }
    let end = (start + SEARCH_BATCH).min(SEARCH.len());
    let slice = &SEARCH[start..end];
    let mut positions = [Pos::default(); SEARCH_BATCH];
    for (dst, &[x, y, z]) in positions.iter_mut().zip(slice) {
        *dst = Pos {
            x: origin.x.saturating_add(x),
            y: origin.y.saturating_add(y),
            z: origin.z.saturating_add(z),
        };
    }
    let count = slice.len();
    let mut states = [0_u32; SEARCH_BATCH];
    if id != 0 {
        let mut guard = transient_shard(id)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(&id) {
            entry.flower_search = end;
        }
    }
    if !world.read(&positions[..count], &mut states[..count]) {
        return None;
    }
    for (&pos, &state_id) in positions[..count].iter().zip(&states[..count]) {
        if pollinatable(content, state_id) && visible(world, mob, view, pos) {
            if id != 0 {
                let mut guard = transient_shard(id)
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(entry) = guard.get_mut(&id) {
                    entry.flower_search = 0;
                }
            }
            return Some(pos);
        }
    }
    None
}

fn pollination_count(state: &mut super::MobNbt) -> bool {
    let crops = number(state, "CropsPollinated").saturating_add(1);
    let grow = crops > 3;
    state.insert(
        "CropsPollinated".into(),
        Value::Int(if grow { 0 } else { crops }),
    );
    state.insert("PollinateCooldown".into(), Value::Int(200));
    grow
}

fn pollination(
    world: World<'_>,
    content: content::Content,
    ai: mob_ai::MobAi,
    mob: Entity<'_>,
    view: [f64; 3],
    state: &mut super::MobNbt,
    phase: u32,
) -> bool {
    let ready = number(state, "PollinateCooldown") <= 0
        && moddedmc_api::mobs::require().is_ok_and(|mobs| mobs.age(mob).unwrap_or(0) >= 0);
    let target = position(state, FLOWER);
    let valid = |pos| {
        let mut block = [0];
        (world.read(&[pos], &mut block)
            && pollinatable(content, block[0])
            && visible(world, mob, view, pos))
        .then_some(block[0])
    };
    match phase {
        goal_phase::CAN_START if ready => {
            if let Some(pos) = search_flower(world, content, mob, view) {
                remember(state, FLOWER, pos);
                state.insert("FlowerIdle".into(), Value::Int(0));
                state.insert("FlowerTravel".into(), Value::Int(0));
                return true;
            }
        }
        goal_phase::CONTINUE => {
            return ready
                && number(state, "FlowerTravel") < 1200
                && target.and_then(valid).is_some();
        }
        goal_phase::STOP => {
            for key in FLOWER.into_iter().chain(["FlowerIdle", "FlowerTravel"]) {
                state.remove(key);
            }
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
                    let idle = number(state, "FlowerIdle");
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
                        state.insert("FlowerIdle".into(), Value::Int(idle + 1));
                    }
                } else {
                    let speed = if distance_squared(view, center) >= 3. {
                        0.3
                    } else {
                        1.
                    };
                    ai.move_control_target(mob, [center[0], center[1] + 0.5, center[2]], speed);
                    state.insert(
                        "FlowerTravel".into(),
                        Value::Int(number(state, "FlowerTravel").saturating_add(1)),
                    );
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
    let mut state = load_bird_nbt(mob);
    let old = state.clone();
    let ready = number(&state, "SipCooldown") <= 0;
    let result = if key == COOLDOWNS {
        if phase == goal_phase::TICK {
            let id = mob.id();
            let play = if id != 0 {
                let mut guard = transient_shard(id)
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.len() >= BIRD_CACHE_SHARD_CAP && !guard.contains_key(&id) {
                    guard.clear();
                }
                let entry = guard.entry(id).or_default();
                let (play, next) = next_loop_sound(entry.loop_sound_tick);
                entry.loop_sound_tick = next;
                play
            } else {
                let (play, next) = next_loop_sound(number(&state, "LoopSoundTick"));
                state.insert("LoopSoundTick".into(), Value::Int(next));
                play
            };
            if play {
                super::desert::mob_sound(world, mob, "alexsmobs:hummingbird_loop", 0.33);
            }
            for key in ["SipCooldown", "PollinateCooldown"] {
                let n = number(&state, key);
                if n > 0 {
                    state.insert(key.into(), Value::Int(n - 1));
                }
            }
        }
        matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
    } else if key == POLLINATE {
        pollination(world, content, ai, mob, view.position, &mut state, phase)
    } else {
        match phase {
            goal_phase::CAN_START if ready => {
                let delay = number(&state, "RunCooldown");
                if delay > 0 {
                    // The release resets the delay on a failed canUse, even while counting it down.
                    state.insert(
                        "RunCooldown".into(),
                        Value::Int(400 + super::random(600) as i32),
                    );
                    false
                } else if let Some(pos) = position(&state, MEMORY)
                    .filter(|p| full_at(world, content, *p).is_some())
                    .or_else(|| nearest(world, content, view.position))
                {
                    remember(&mut state, LOCAL, pos);
                    true
                } else {
                    state.insert(
                        "RunCooldown".into(),
                        Value::Int(400 + super::random(600) as i32),
                    );
                    false
                }
            }
            goal_phase::CONTINUE => {
                ready
                    && position(&state, LOCAL).is_some_and(|p| full_at(world, content, p).is_some())
            }
            goal_phase::STOP => {
                clear_local(&mut state);
                false
            }
            goal_phase::TICK => {
                if let Some(pos) = position(&state, LOCAL)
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
                        remember(&mut state, MEMORY, pos);
                        let idle = number(&state, "IdleAtFlowerTime") + 1;
                        state.insert("IdleAtFlowerTime".into(), Value::Int(idle));
                        if idle > 55 {
                            let crops = number(&state, "CropsPollinated");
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
                            state.insert(
                                "CropsPollinated".into(),
                                Value::Int(crops.saturating_add(1)),
                            );
                            state.insert(
                                "SipCooldown".into(),
                                Value::Int(120 + super::random(1200) as i32),
                            );
                            state.insert(
                                "PollinateCooldown".into(),
                                Value::Int((number(&old, "PollinateCooldown") / 3).max(0)),
                            );
                            state.insert(
                                "RunCooldown".into(),
                                Value::Int(400 + super::random(600) as i32),
                            );
                            clear_local(&mut state);
                        }
                    }
                }
                false
            }
            _ => false,
        }
    };
    if state != old && !save_bird_nbt(mob, &state) {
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
    None
}

fn prefer_hanging(replacing_clicked: bool, face: u8, pitch: f32) -> bool {
    // BlockPlaceContext prioritizes the opposite of an adjacent clicked face.
    // The feeder skips horizontal directions, so a vertical face wins over look.
    match (replacing_clicked, face) {
        (false, 0) => true,
        (false, 1) => false,
        _ => pitch < 0.,
    }
}

fn feeder_placement(
    pos: Pos,
    prefer_hanging: bool,
    water_source: bool,
    mut can_support_center: impl FnMut(Pos, u8) -> Option<bool>,
) -> Option<Feeder> {
    for hanging in [prefer_hanging, !prefer_hanging] {
        let direction = u8::from(hanging); // down to standing support, up to hanging support
        let support = pos.offset(0, if hanging { 1 } else { -1 }, 0);
        if can_support_center(support, direction ^ 1)? {
            return Some(Feeder {
                contents: 0,
                hanging,
                waterlogged: water_source,
            });
        }
    }
    None
}

fn player_place_feeder(ctx: placement::Context<'_>) -> Option<u32> {
    let hit = ctx.hit;
    let content = content::require().ok()?;
    if !Feeder::all().any(|variant| variant.id(content) == Some(hit.default_state)) {
        return None;
    }
    feeder_placement(
        hit.position,
        prefer_hanging(
            hit.clicked_position == hit.position,
            hit.clicked_face,
            hit.pitch,
        ),
        hit.water_source,
        |pos, face| ctx.world.can_support_center(pos, face),
    )?
    .id(content)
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
mod placement_tests {
    use super::{Feeder, feeder_placement, prefer_hanging};
    use moddedmc_api::Pos;

    #[test]
    fn adjacent_clicked_vertical_face_precedes_look_but_same_cell_does_not() {
        assert!(prefer_hanging(false, 0, 70.));
        assert!(!prefer_hanging(false, 1, -70.));
        assert!(!prefer_hanging(true, 0, 70.));
        assert!(prefer_hanging(true, 1, -70.));
        assert!(prefer_hanging(false, 4, -35.));
        assert!(!prefer_hanging(false, 5, 35.));
    }

    #[test]
    fn center_support_selects_the_supported_end_and_preserves_the_source_flag() {
        let pos = Pos { x: 1, y: 40, z: 2 };
        let mut checked = Vec::new();
        let feeder = feeder_placement(pos, true, true, |support, face| {
            checked.push((support, face));
            Some(face == 1)
        });
        assert_eq!(
            checked,
            [(pos.offset(0, 1, 0), 0), (pos.offset(0, -1, 0), 1)]
        );
        assert_eq!(
            feeder,
            Some(Feeder {
                contents: 0,
                hanging: false,
                waterlogged: true,
            })
        );
        assert_eq!(
            feeder_placement(pos, true, false, |support, face| {
                assert_eq!((support, face), (pos.offset(0, 1, 0), 0));
                Some(true)
            }),
            Some(Feeder {
                contents: 0,
                hanging: true,
                waterlogged: false,
            })
        );
        assert_eq!(
            feeder_placement(pos, false, false, |_, _| Some(false)),
            None
        );
        let mut queried = 0;
        assert_eq!(
            feeder_placement(pos, false, true, |_, _| {
                queried += 1;
                None
            }),
            None
        );
        assert_eq!(queried, 1);
    }
}
