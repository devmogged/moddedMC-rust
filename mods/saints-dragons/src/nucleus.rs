//! The Draconian Nucleus encounter and its controller.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, block_light, block_physics,
    content::{
        Block, BlockUpdate, Content, ContentEvent, ShapeBox, State, UNLOADED, UNLOADED_STATE,
        UPDATE_ALL, World,
    },
    effects::SOUND_BLOCKS,
    entities::{
        ENTITY_ALIVE, ENTITY_PLAYER, ENTITY_SNEAKING, Entity, EntityChange, SET_BODY_YAW,
        SET_HEAD_YAW, SET_YAW,
    },
    interaction::{
        PlayerBlockAction, PlayerBlockPermission, UseItem, UseMob, UseOnBlock, UseResult,
    },
    items::{Item, ItemDefaults},
    mobs::{self, MobLoot},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, EFFECTS, ENTITIES, MOBS, flight, roster, swarm};

pub const BLOCK: &str = "saintsdragons:draconian_nucleus";
pub const BLOCK_NAME: &str = "Draconian Nucleus";
pub const CONTROLLER: &str = "saintsdragons:draconian_controller";
pub const CONTROLLER_NAME: &str = "Draconian Controller";
const ENCOUNTER: &str = "saintsdragons:nucleus_encounter";
const WAVE_SIZES: [u8; 3] = [6, 9, 12];
fn wave_size(wave: u8) -> Option<u8> {
    let fallback = *WAVE_SIZES.get(usize::from(wave.checked_sub(1)?))?;
    Some(
        crate::dragon_config::extra(
            "draconian_swarm",
            &format!("wave_{wave}_count"),
            f64::from(fallback),
        )
        .round()
        .clamp(1.0, 50.0) as u8,
    )
}
const BAR: &str = "saintsdragons:swarm_wave";
const MUSIC: &str = "saintsdragons:swarm_battle_loop";
const SPAWN_OFFSETS: [[i32; 3]; 8] = [
    [0, 3, 0],
    [2, 3, 0],
    [-2, 3, 0],
    [0, 3, 2],
    [0, 3, -2],
    [2, 4, 2],
    [-2, 4, -2],
    [0, 5, 0],
];
const SHAPE: &[ShapeBox] = &[ShapeBox {
    min: [2; 3],
    max: [14; 3],
}];

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Encounter {
    owner: Option<[i8; 16]>,
    wave: u8,
    spawned: u8,
    members: Vec<[i8; 16]>,
    delay: u16,
    cooldown: u16,
    next_action: Option<i64>,
    cooldown_until: Option<i64>,
    effects_start: Option<i64>,
    complete: bool,
    music_start: i64,
    last_signal: i64,
}

impl Encounter {
    // Migrate countdowns saved by older versions once, at the first loaded tick.
    fn migrate_timers(&mut self, now: i64) -> bool {
        let mut changed = false;
        if self.next_action.is_none() {
            self.next_action = Some(now.saturating_add(i64::from(self.delay)));
            self.delay = 0;
            changed = true;
        }
        if self.cooldown_until.is_none() {
            self.cooldown_until = Some(now.saturating_add(i64::from(self.cooldown)));
            self.cooldown = 0;
            changed = true;
        }
        if self.effects_start.is_none() {
            self.effects_start = Some(now);
            changed = true;
        }
        changed
    }

    fn ready(&self, now: i64) -> bool {
        self.next_action.is_some_and(|at| now >= at)
    }

    fn cooling_down(&self, now: i64) -> bool {
        self.cooldown_until.is_some_and(|at| now < at)
    }

    // The released renderer selects SPAWN from hasActiveEncounter(), independently
    // of the delayed summon-particle deadline.
    fn encounter_active(&self) -> bool {
        self.wave > 0 && !self.complete
    }

    // DraconianNucleusBlockEntity.isHarvestable: finishing all waves unlocks a
    // natural nucleus; a controller nucleus can also be moved while dormant.
    fn harvestable(&self) -> bool {
        self.complete || (self.owner.is_some() && self.wave == 0)
    }

    fn smoke_active(&self, now: i64) -> bool {
        self.encounter_active() && self.effects_start.is_some_and(|start| now >= start)
    }
}

#[derive(Deserialize, Serialize)]
struct Link {
    position: [i32; 3],
}

// Player actions and world ticks both update encounter NBT.
static MUTATIONS: Mutex<()> = Mutex::new(());
static LAST_USED: LazyLock<Mutex<HashMap<[i8; 16], u64>>> = LazyLock::new(Mutex::default);
static LOOT: OnceLock<MobLoot> = OnceLock::new();

pub fn require() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    block_physics::require()?;
    block_light::require()?;
    let _ = LOOT.set(mobs::require_loot()?);
    Ok(())
}

static STATE_IDS: OnceLock<(u32, u32)> = OnceLock::new();
static NUCLEI: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> = LazyLock::new(Mutex::default);
static HAS_NUCLEI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn block_states(original: bool) -> [State<'static>; 2] {
    let model = if original {
        "saintsdragons:block/draconian_nucleus"
    } else {
        "minecraft:block/obsidian"
    };
    let state = |properties, physical| State {
        properties,
        physical,
        model: if original { "" } else { model },
        rotating_model: if original { model } else { "" },
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: SHAPE,
    };
    [
        state("harvestable=false", "minecraft:bedrock"),
        state("harvestable=true", "minecraft:obsidian"),
    ]
}

// ModBlocks.DRACONIAN_NUCLEUS emits level eight for every state.
// Use the actual registered selectors so neither saved carrier changes.
fn register_light(
    states: &[State<'_>],
    mut set: impl FnMut(&str, u8) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    for state in states {
        set(&format!("{BLOCK}[{}]", state.properties), 8)?;
    }
    Ok(())
}

// ModBlocks.DRACONIAN_NUCLEUS uses COLOR_PURPLE for both states.
fn register_map_color(
    states: &[State<'_>],
    set: impl FnMut(&str, &str) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    crate::blocks::register_state_map_colors(BLOCK, states, "color_purple", set)
}

pub fn register(
    content: Content,
    items: ItemDefaults,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let original = cfg!(feature = "original-assets");
    let states = block_states(original);
    content.add_block(
        reg,
        &Block {
            id: BLOCK,
            display_name: BLOCK_NAME,
            entity: BLOCK,
            item_model: if original {
                "saintsdragons:item/draconian_nucleus"
            } else {
                "minecraft:block/obsidian"
            },
            states: &states,
        },
        None,
    )?;
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, BLOCK, 0.5, 0.5, false, "minecraft:slime_block")?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    register_light(&states, |selector, level| {
        light.set_emission(reg, selector, level)
    })?;
    register_map_color(&states, |selector, color| {
        content.set_state_map_color(reg, selector, color)
    })?;
    let components = HashMap::from([
        ("minecraft:max_stack_size", Value::Int(1)),
        (
            "minecraft:lore",
            Value::List(
                [
                    "",
                    "Pandora's Key",
                    "Right-click to summon the Draconian Swarm.",
                    "(Requires a Draconian Nucleus)",
                ]
                .into_iter()
                .map(|line| Value::String(line.into()))
                .collect(),
            ),
        ),
    ]);
    let defaults = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        (
            "components",
            Value::Compound(
                components
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect(),
            ),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items.add_item(
        reg,
        &Item {
            id: CONTROLLER,
            display_name: CONTROLLER_NAME,
            carrier: "minecraft:paper",
            model: if original {
                "saintsdragons:item/draconian_controller"
            } else {
                "minecraft:item/ender_pearl"
            },
        },
        &defaults,
    )
}

fn states() -> Option<(u32, u32)> {
    if let Some(ids) = STATE_IDS.get() {
        return Some(*ids);
    }
    let content = CONTENT.get()?;
    let ids = (
        content.state("saintsdragons:draconian_nucleus[harvestable=false]")?,
        content.state("saintsdragons:draconian_nucleus[harvestable=true]")?,
    );
    Some(*STATE_IDS.get_or_init(|| ids))
}

/// Deny a locked Survival break before drops or durability change. Confirm the
/// encounter itself too: an old or mismatched open state is not authorization.
pub fn allow_break(event: &PlayerBlockPermission<'_>) -> bool {
    if event.action == PlayerBlockAction::Place || event.creative {
        return true;
    }
    let Some((locked, open)) = states() else {
        return false;
    };
    event.state != locked
        && (event.state != open || load(event.world, event.position).harvestable())
}

fn track(world: World<'_>, pos: Pos) {
    HAS_NUCLEI.store(true, std::sync::atomic::Ordering::Relaxed);
    NUCLEI
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_default()
        .insert(pos);
}

fn set_harvestable(world: World<'_>, pos: Pos, value: bool) {
    if let Some((locked, open)) = states() {
        let state = if value { open } else { locked };
        let mut current = [0];
        if world.read(&[pos], &mut current)
            && current[0] != state
            && [locked, open].contains(&current[0])
        {
            world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: UPDATE_ALL,
            }]);
        }
    }
}

fn load(world: World<'_>, pos: Pos) -> Encounter {
    world
        .entity(pos)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

fn save(world: World<'_>, pos: Pos, state: &Encounter) -> bool {
    fastnbt::to_bytes(state).is_ok_and(|bytes| world.set_entity(pos, &bytes))
}

pub fn placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    let Some((locked, open)) = states() else {
        return;
    };
    if ![locked, open].contains(&state) {
        return;
    }
    let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(player)) else {
        return;
    };
    set_harvestable(world, pos, true);
    save(
        world,
        pos,
        &Encounter {
            owner: Some(owner.map(|byte| byte as i8)),
            ..Encounter::default()
        },
    );
    track(world, pos);
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

#[derive(Clone, Copy)]
struct SummonSound {
    pos: Pos,
    event: &'static str,
    time: i64,
}

static RECENT_SOUNDS: LazyLock<Mutex<HashMap<usize, Vec<SummonSound>>>> =
    LazyLock::new(Mutex::default);

fn claim_sound(recent: &mut Vec<SummonSound>, pos: Pos, event: &'static str, now: i64) -> bool {
    recent.retain(|sound| now >= sound.time && now.saturating_sub(sound.time) <= 10);
    if recent.iter().any(|sound| {
        sound.event == event
            && flight::length_squared(flight::offset(center(pos), center(sound.pos))) <= 1600.0
    }) {
        return false;
    }
    recent.push(SummonSound {
        pos,
        event,
        time: now,
    });
    true
}

fn sound(world: World<'_>, pos: Pos, event: &'static str) {
    if let Some(effects) = EFFECTS.get() {
        let claimed = claim_sound(
            RECENT_SOUNDS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(world.id())
                .or_default(),
            pos,
            event,
            game_time(world),
        );
        if claimed {
            effects.play_sound(world, center(pos), event, SOUND_BLOCKS, 3.0, 1.0);
        }
    }
}

fn begin(world: World<'_>, pos: Pos, data: &mut Encounter) {
    let now = game_time(world);
    data.wave = 1;
    data.spawned = 0;
    data.next_action = Some(now.saturating_add(220));
    data.effects_start = Some(now.saturating_add(200));
    data.music_start = now.saturating_add(250);
    data.last_signal = 0;
    sound(
        world,
        pos,
        if cfg!(feature = "original-assets") {
            "saintsdragons:draconian_nucleus_summon"
        } else {
            "minecraft:block.respawn_anchor.charge"
        },
    );
    set_harvestable(world, pos, false);
    animate(world, pos, data.encounter_active());
}

fn animate(world: World<'_>, pos: Pos, active: bool) {
    if cfg!(feature = "original-assets")
        && let Some(effects) = EFFECTS.get()
    {
        effects.block_animation(world, pos, if active { "spawn" } else { "idle" });
    }
}

// DraconianNucleusBlockEntity.spawnNucleusSmoke: one chance in five per tick,
// with a narrow plume rising from just above the block.
fn smoke_sample(pos: Pos, random: [f64; 4]) -> ([f64; 3], [f64; 3]) {
    let [x, z, drift_x, drift_z] = random.map(|value| value - 0.5);
    (
        [
            f64::from(pos.x) + 0.5 + x * 0.18,
            f64::from(pos.y) + 1.05,
            f64::from(pos.z) + 0.5 + z * 0.18,
        ],
        [drift_x * 0.006, 0.035, drift_z * 0.006],
    )
}

fn smoke(world: World<'_>, pos: Pos, data: &Encounter, now: i64) {
    if !data.smoke_active(now) || crate::ai::random(5) != 0 {
        return;
    }
    let Some(effects) = EFFECTS.get() else { return };
    let (at, velocity) = smoke_sample(
        pos,
        std::array::from_fn(|_| crate::ai::random(1_000_000) as f64 / 1_000_000.0),
    );
    if cfg!(feature = "original-assets") {
        effects.custom_particles(
            world,
            "saintsdragons:draconian_nucleus_particle",
            at,
            velocity,
            1.0,
            0,
            32.0,
        );
    } else {
        effects.particles(world, "minecraft:smoke", at, velocity, 1.0, 0);
    }
}

fn game_time(world: World<'_>) -> i64 {
    world
        .game_time()
        .unwrap_or_else(|| i64::try_from(tick_count()).unwrap_or(i64::MAX))
}

fn nearby_players(world: World<'_>, pos: Pos) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    let (min, max) = nucleus_bounds(pos, 64.0);
    entities
        .entities_matching(
            world,
            min,
            max,
            -1,
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter(|&id| {
            entities.with_entity(world, id, |e| {
                e.flags() & ENTITY_ALIVE != 0
                    && e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0)
            }) == Some(true)
        })
        .collect()
}

fn wave_progress(data: &Encounter) -> f32 {
    let size = wave_size(data.wave).unwrap_or(1);
    f32::from(
        u8::try_from(data.members.len())
            .unwrap_or(u8::MAX)
            .min(size),
    ) / f32::from(size)
}

fn signal(world: World<'_>, pos: Pos, data: &mut Encounter, now: i64) -> bool {
    if !signal_due(data, now) {
        return false;
    }
    data.last_signal = now;
    let Some(effects) = EFFECTS.get() else {
        return true;
    };
    let title =
        serde_json::json!({"text": format!("Draconian Swarm - Wave {}", data.wave)}).to_string();
    for player in nearby_players(world, pos) {
        effects.boss_bar(world, player, BAR, &title, wave_progress(data), 2, 0, 40);
        if cfg!(feature = "original-assets") && now >= data.music_start {
            effects.loop_music(world, player, MUSIC, 0.8, 0.035, 0.025, 60);
        }
    }
    true
}

fn signal_due(data: &Encounter, now: i64) -> bool {
    data.spawned > 0 && (now < data.last_signal || now.saturating_sub(data.last_signal) >= 20)
}

fn stop_display(world: World<'_>, pos: Pos) {
    let Some(effects) = EFFECTS.get() else { return };
    for player in nearby_players(world, pos) {
        effects.remove_boss_bar(world, player, BAR);
        effects.stop_music(world, player, MUSIC);
    }
}

fn nucleus_bounds(pos: Pos, radius: f64) -> ([f64; 3], [f64; 3]) {
    let at = center(pos);
    let extent = radius + 0.5;
    (at.map(|v| v - extent), at.map(|v| v + extent))
}

fn survival_near(world: World<'_>, pos: Pos) -> bool {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return false;
    };
    let (min, max) = nucleus_bounds(pos, 20.0);
    entities.players(world).into_iter().any(|id| {
        entities.with_entity(world, id, |e| {
            e.flags() & ENTITY_ALIVE != 0
                && e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0)
                && mobs.game_mode(e) == Some(0)
                && e.body().is_some_and(|body| {
                    (0..3).all(|i| body.min[i] < max[i] && body.max[i] > min[i])
                })
        }) == Some(true)
    })
}

pub fn tick(world: World<'_>, _time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_NUCLEI.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some((locked, open)) = states() else {
        return;
    };
    let positions = {
        let mut index = NUCLEI.lock().unwrap_or_else(PoisonError::into_inner);
        if events.is_empty() && !index.contains_key(&world.id()) {
            return;
        }
        let positions = index.entry(world.id()).or_default();
        for event in events {
            if event.reason != UNLOADED && [locked, open].contains(&event.state) {
                positions.insert(event.position);
            } else if [locked, open].contains(&event.previous) {
                positions.remove(&event.position);
            }
        }
        let list = positions.iter().copied().collect::<Vec<_>>();
        HAS_NUCLEI.store(
            index.values().any(|s| !s.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        list
    };
    for pos in positions {
        let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut data) = load_current_nucleus_encounter(world, pos) else {
            continue;
        };
        let now = game_time(world);
        let migrated = data.migrate_timers(now);
        animate(world, pos, data.encounter_active());
        smoke(world, pos, &data, now);
        if data.complete {
            if migrated {
                save(world, pos, &data);
            }
            continue;
        }
        let signalled = data.wave > 0 && signal(world, pos, &mut data, now);
        if data.wave == 0 {
            if !data.cooling_down(now)
                && data.owner.is_none()
                && now.rem_euclid(20) == 0
                && survival_near(world, pos)
            {
                begin(world, pos, &mut data);
            } else {
                if migrated {
                    save(world, pos, &data);
                }
                continue;
            }
        } else if wave_size(data.wave).is_some_and(|size| data.spawned < size) && !data.ready(now) {
            if migrated || signalled {
                save(world, pos, &data);
            }
            continue;
        } else if let Some(wave_size) = wave_size(data.wave) {
            if data.spawned < wave_size {
                if let Some(uuid) = spawn(world, pos, data.spawned, data.owner.is_some()) {
                    if data.wave == 1 && data.spawned == 0 {
                        award_near(world, pos, "encounter_draconian_swarm");
                    }
                    if data.wave > 1 && data.spawned == 0 && cfg!(feature = "original-assets") {
                        sound(
                            world,
                            pos,
                            "saintsdragons:draconian_nucleus_summon_phase_2_and_3",
                        );
                    }
                    data.spawned += 1;
                    data.members.push(uuid);
                }
                data.next_action = Some(now.saturating_add(10));
            } else if data.members.is_empty() {
                if data.wave == 3 {
                    data.complete = true;
                    data.music_start = 0;
                    stop_display(world, pos);
                    animate(world, pos, false);
                    set_harvestable(world, pos, true);
                    award_near(world, pos, "vanquish_draconian_swarm");
                } else {
                    data.wave += 1;
                    data.spawned = 0;
                    data.next_action = Some(now.saturating_add(40));
                    data.effects_start = Some(now);
                    if data.music_start == 0 {
                        data.music_start = now.saturating_add(30);
                    }
                }
            } else {
                if migrated || signalled {
                    save(world, pos, &data);
                }
                continue;
            }
        } else {
            continue;
        }
        save(world, pos, &data);
    }
}

fn spawn(world: World<'_>, origin: Pos, number: u8, controller_summoned: bool) -> Option<[i8; 16]> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let (member, _) = swarm::MEMBERS[usize::from(number) % swarm::MEMBERS.len()];
    for i in 0..SPAWN_OFFSETS.len() {
        let [x, y, z] = SPAWN_OFFSETS[(usize::from(number) + i) % SPAWN_OFFSETS.len()];
        let pos = Pos {
            x: origin.x + x,
            y: origin.y + y,
            z: origin.z + z,
        };
        let at = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ];
        let kind = format!("saintsdragons:{member}");
        if !entities.mob_spawn_clear(world, &kind, at) {
            continue;
        }
        let id = roster::spawn(world, &kind, at)?;
        return entities.with_entity(world, id, |mob| {
            let yaw = crate::ai::random(360_000) as f32 / 1000.0;
            mob.change(&EntityChange {
                mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                ..Default::default()
            });
            let uuid = mobs.uuid(mob)?.map(|byte| byte as i8);
            let link = fastnbt::to_bytes(&Link {
                position: [origin.x, origin.y, origin.z],
            })
            .ok()?;
            if !mob.set_data(ENCOUNTER, &link)
                || (controller_summoned && !LOOT.get().is_some_and(|loot| loot.suppress(mob)))
            {
                mob.discard();
                return None;
            }
            mobs.make_persistent(mob);
            swarm::play_spawn_animation(mob);
            Some(uuid)
        })?;
    }
    None
}

pub fn combat_center(mob: Entity<'_>) -> Option<[f64; 3]> {
    let link: Link = fastnbt::from_bytes(&mob.data(ENCOUNTER)?).ok()?;
    Some(link.position.map(|v| f64::from(v) + 0.5))
}

pub fn clean_up(world: World<'_>, mob: Entity<'_>) -> bool {
    // AbstractDraconianSwarmEntity.tickNucleusLeash checks on every server tick.
    // Death already removes the UUID from the active list; leave its animation alone.
    if mob.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    let Some(link) = mob
        .data(ENCOUNTER)
        .and_then(|bytes| fastnbt::from_bytes::<Link>(&bytes).ok())
    else {
        return false;
    };
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return false;
    };
    let [x, y, z] = link.position;
    let pos = Pos { x, y, z };
    let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
        return false;
    }
    let active = states().is_some_and(|(a, b)| [a, b].contains(&state[0]))
        && active_member(&load(world, pos), uuid.map(|byte| byte as i8));
    !active && mob.discard()
}

fn active_member(encounter: &Encounter, uuid: [i8; 16]) -> bool {
    encounter.wave > 0 && !encounter.complete && encounter.members.contains(&uuid)
}

pub fn defeated(world: World<'_>, mob: Entity<'_>) {
    let Some(link) = mob
        .data(ENCOUNTER)
        .and_then(|bytes| fastnbt::from_bytes::<Link>(&bytes).ok())
    else {
        return;
    };
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    let [x, y, z] = link.position;
    let pos = Pos { x, y, z };
    let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut data = load(world, pos);
    let before = data.members.len();
    data.members.retain(|id| id != &uuid.map(|byte| byte as i8));
    if before != data.members.len() {
        save(world, pos, &data);
    }
}

/// `awardNearbyAdvancement`: living players in the nucleus block's box inflated by 64.
fn award_near(world: World<'_>, pos: Pos, advancement: &str) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in nearby_players(world, pos) {
        entities.with_entity(world, id, |player| {
            crate::advancements::award(player, advancement, advancement);
        });
    }
}

// A persisted encounter member UUID alone does not grant custody of the
// currently resolved entity. Only a registered swarm actor linked to this
// exact nucleus may be discarded during controller cancellation.
fn discard_owned_member(
    kind: Option<&str>,
    actual_uuid: Option<[u8; 16]>,
    expected_uuid: [u8; 16],
    origin: Pos,
    saved_link: impl FnOnce() -> Option<Vec<u8>>,
    discard: impl FnOnce() -> bool,
) -> bool {
    let swarm_kind = kind
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .is_some_and(|kind| swarm::MEMBERS.iter().any(|(name, _)| *name == kind));
    if !swarm_kind || actual_uuid != Some(expected_uuid) {
        return false;
    }
    saved_link()
        .and_then(|bytes| fastnbt::from_bytes::<Link>(&bytes).ok())
        .is_some_and(|link| link.position == [origin.x, origin.y, origin.z] && discard())
}

// A cached controller position is only a candidate. Recheck the exact live
// registered nucleus state before reading its generic content block entity.
fn with_current_nucleus<T>(
    registered: Option<(u32, u32)>,
    read_state: impl FnOnce() -> Option<u32>,
    load_encounter: impl FnOnce() -> T,
) -> Option<T> {
    let (locked, open) = registered?;
    let state = read_state()?;
    (state != UNLOADED_STATE && [locked, open].contains(&state)).then(load_encounter)
}

fn load_current_nucleus_encounter(world: World<'_>, pos: Pos) -> Option<Encounter> {
    with_current_nucleus(
        states(),
        || {
            let mut state = [UNLOADED_STATE];
            world.read(&[pos], &mut state).then_some(state[0])
        },
        || load(world, pos),
    )
}

fn change_encounters(world: World<'_>, player: Entity<'_>, sneaking: bool) -> bool {
    let (Some(view), Some(mobs), Some(entities)) = (player.view(), MOBS.get(), ENTITIES.get())
    else {
        return false;
    };
    let Some(owner) = mobs.uuid(player).map(|id| id.map(|byte| byte as i8)) else {
        return false;
    };
    let nearby = NUCLEI
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&world.id())
        .map(|positions| {
            positions
                .iter()
                .copied()
                .filter(|pos| {
                    flight::length_squared(flight::offset(center(*pos), view.position))
                        <= 64.0 * 64.0
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut changed = false;
    let now = game_time(world);
    for pos in &nearby {
        let Some(mut data) = load_current_nucleus_encounter(world, *pos) else {
            continue;
        };
        if data.owner != Some(owner) || data.wave == 0 || data.complete {
            continue;
        }
        for member in data.members.drain(..) {
            let uuid = member.map(|byte| byte as u8);
            if let Some(id) = mobs.by_uuid(world, &uuid) {
                entities.with_entity(world, id, |mob| {
                    discard_owned_member(
                        mobs.kind(mob),
                        mobs.uuid(mob),
                        uuid,
                        *pos,
                        || mob.data(ENCOUNTER),
                        || mob.discard(),
                    )
                });
            }
        }
        stop_display(world, *pos);
        animate(world, *pos, false);
        data = Encounter {
            owner: Some(owner),
            cooldown_until: Some(now.saturating_add(1200)),
            ..Encounter::default()
        };
        set_harvestable(world, *pos, true);
        changed |= save(world, *pos, &data);
    }
    if changed || sneaking {
        return changed;
    }
    for pos in nearby {
        let Some(mut data) = load_current_nucleus_encounter(world, pos) else {
            continue;
        };
        let migrated = data.migrate_timers(now);
        if data.owner != Some(owner) || data.wave > 0 || data.complete || data.cooling_down(now) {
            if migrated {
                save(world, pos, &data);
            }
            continue;
        }
        begin(world, pos, &mut data);
        changed |= save(world, pos, &data);
        crate::advancements::award(player, "summon_draconian_swarm", "summon_draconian_swarm");
    }
    changed
}

fn activate(world: World<'_>, player: Entity<'_>, sneaking: bool) -> bool {
    let Some(owner) = MOBS
        .get()
        .and_then(|mobs| mobs.uuid(player))
        .map(|id| id.map(|b| b as i8))
    else {
        return false;
    };
    let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut last = LAST_USED.lock().unwrap_or_else(PoisonError::into_inner);
    let now = tick_count();
    if last.get(&owner).is_some_and(|until| *until > now)
        || !change_encounters(world, player, sneaking)
    {
        return false;
    }
    last.retain(|_, until| *until > now);
    last.insert(owner, now + 40);
    true
}

pub fn use_on_mob(click: &UseMob<'_>) -> UseResult {
    if click
        .player
        .is_some_and(|player| activate(click.world, player, click.sneaking))
    {
        click.cooldown(CONTROLLER, 40);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub fn use_item(click: &mut UseItem<'_>) -> UseResult {
    if click
        .player
        .is_some_and(|p| activate(click.world, p, p.flags() & ENTITY_SNEAKING != 0))
    {
        click.cooldown(40);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub fn use_on_block(click: &UseOnBlock<'_>) -> Option<UseResult> {
    if click.item != CONTROLLER {
        return None;
    }
    let activated = click
        .player
        .map(|p| activate(click.world, p, click.sneaking));
    let result = controller_block_result(activated);
    if result == UseResult::Success {
        click.cooldown(40);
    }
    Some(result)
}

fn controller_block_result(activated: Option<bool>) -> UseResult {
    match activated {
        None => UseResult::Pass,
        Some(true) => UseResult::Success,
        Some(false) => UseResult::Fail,
    }
}

#[cfg(test)]
mod light_tests {
    use super::*;

    #[test]
    fn both_actual_nucleus_states_register_eight_without_replacing_carriers() {
        for original in [false, true] {
            let states = block_states(original);
            assert_eq!(
                states.each_ref().map(|s| (s.properties, s.physical)),
                [
                    ("harvestable=false", "minecraft:bedrock"),
                    ("harvestable=true", "minecraft:obsidian"),
                ]
            );
            let mut calls = Vec::new();
            assert_eq!(
                register_light(&states, |selector, level| {
                    calls.push((selector.to_owned(), level));
                    Ok(())
                }),
                Ok(())
            );
            assert_eq!(
                calls,
                [
                    (
                        "saintsdragons:draconian_nucleus[harvestable=false]".to_owned(),
                        8
                    ),
                    (
                        "saintsdragons:draconian_nucleus[harvestable=true]".to_owned(),
                        8
                    ),
                ]
            );
        }
    }

    #[test]
    fn both_actual_nucleus_state_selectors_register_purple_map_color() {
        for original in [false, true] {
            let states = block_states(original);
            let mut calls = Vec::new();
            assert_eq!(
                register_map_color(&states, |selector, color| {
                    calls.push((selector.to_owned(), color.to_owned()));
                    Ok(())
                }),
                Ok(())
            );
            assert_eq!(
                calls,
                [
                    (
                        "saintsdragons:draconian_nucleus[harvestable=false]".to_owned(),
                        "color_purple".to_owned()
                    ),
                    (
                        "saintsdragons:draconian_nucleus[harvestable=true]".to_owned(),
                        "color_purple".to_owned()
                    ),
                ]
            );
        }
    }

    #[test]
    fn native_light_registration_errors_propagate_without_silent_fallback() {
        let states = block_states(false);
        let mut calls = 0;
        assert_eq!(
            register_light(&states, |_, _| {
                calls += 1;
                Err(RegistrationError::InvalidDefinition)
            }),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(calls, 1);

        calls = 0;
        assert_eq!(
            register_light(&states, |_, _| {
                calls += 1;
                if calls == 2 {
                    Err(RegistrationError::DuplicateId)
                } else {
                    Ok(())
                }
            }),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(calls, 2);
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::cell::Cell;

    const UUID: [u8; 16] = [0xa5; 16];
    const ORIGIN: Pos = Pos { x: 4, y: 67, z: -8 };

    fn link_at(pos: Pos) -> Vec<u8> {
        fastnbt::to_bytes(&Link {
            position: [pos.x, pos.y, pos.z],
        })
        .unwrap()
    }

    #[test]
    fn foreign_kind_and_stale_uuid_never_read_link_or_discard() {
        for (kind, actual_uuid) in [
            (None, Some(UUID)),
            (Some("minecraft:zombie"), Some(UUID)),
            (Some("saintsdragons:cindervane"), Some(UUID)),
            (Some("fixture:latcher"), Some(UUID)),
            (Some("saintsdragons:latcher"), None),
            (Some("saintsdragons:latcher"), Some([0x5a; 16])),
        ] {
            let reads = Cell::new(0);
            let discards = Cell::new(0);
            assert!(!discard_owned_member(
                kind,
                actual_uuid,
                UUID,
                ORIGIN,
                || {
                    reads.set(reads.get() + 1);
                    Some(link_at(ORIGIN))
                },
                || {
                    discards.set(discards.get() + 1);
                    true
                },
            ));
            assert_eq!((reads.get(), discards.get()), (0, 0));
        }
    }

    #[test]
    fn same_kind_without_exact_origin_link_is_not_discarded() {
        for saved in [
            None,
            Some(b"not nbt".to_vec()),
            Some(link_at(Pos { x: 5, ..ORIGIN })),
            Some(link_at(Pos { y: 68, ..ORIGIN })),
            Some(link_at(Pos { z: -9, ..ORIGIN })),
        ] {
            assert!(!discard_owned_member(
                Some("saintsdragons:latcher"),
                Some(UUID),
                UUID,
                ORIGIN,
                || saved,
                || panic!("unowned actor discarded"),
            ));
        }
    }

    #[test]
    fn exact_swarm_members_are_discarded_once_and_refusal_is_preserved() {
        for (member, _) in swarm::MEMBERS {
            let kind = format!("saintsdragons:{member}");
            for native_result in [false, true] {
                let discards = Cell::new(0);
                assert_eq!(
                    discard_owned_member(
                        Some(&kind),
                        Some(UUID),
                        UUID,
                        ORIGIN,
                        || Some(link_at(ORIGIN)),
                        || {
                            discards.set(discards.get() + 1);
                            native_result
                        },
                    ),
                    native_result
                );
                assert_eq!(discards.get(), 1);
            }
        }
    }
}

#[cfg(test)]
mod harvest_tests {
    use super::Encounter;

    #[test]
    fn harvest_requires_completed_waves_or_an_idle_controller() {
        let mut data = Encounter::default();
        assert!(!data.harvestable());
        data.owner = Some([1; 16]);
        assert!(data.harvestable());
        for wave in 1..=3 {
            data.wave = wave;
            assert!(!data.harvestable());
        }
        data.owner = None;
        assert!(!data.harvestable());
        data.complete = true;
        assert!(data.harvestable());
    }
}

#[cfg(test)]
mod controller_state_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn controller_load_requires_exact_live_registered_state() {
        let registered = (71, 72);
        for (ids, state, expected_reads) in [
            (None, Some(71), 0),
            (Some(registered), None, 1),
            (Some(registered), Some(UNLOADED_STATE), 1),
            (Some(registered), Some(70), 1),
            (Some(registered), Some(73), 1),
        ] {
            let reads = Cell::new(0);
            let loads = Cell::new(0);
            assert_eq!(
                with_current_nucleus(
                    ids,
                    || {
                        reads.set(reads.get() + 1);
                        state
                    },
                    || {
                        loads.set(loads.get() + 1);
                        10
                    },
                ),
                None
            );
            assert_eq!(reads.get(), expected_reads);
            assert_eq!(loads.get(), 0);
        }
    }

    #[test]
    fn both_locked_and_open_states_keep_the_existing_load() {
        for state in [71, 72] {
            let reads = Cell::new(0);
            let loads = Cell::new(0);
            assert_eq!(
                with_current_nucleus(
                    Some((71, 72)),
                    || {
                        reads.set(reads.get() + 1);
                        Some(state)
                    },
                    || {
                        loads.set(loads.get() + 1);
                        10
                    },
                ),
                Some(10)
            );
            assert_eq!(reads.get(), 1);
            assert_eq!(loads.get(), 1);
        }
    }
}

#[cfg(test)]
mod tick_state_tests {
    use super::*;

    #[test]
    fn cached_tick_candidates_load_only_current_nuclei_in_order() {
        let mut loaded = Vec::new();
        let mut admitted = Vec::new();
        for (candidate, state) in [
            (1, Some(71)),
            (2, Some(70)),
            (3, None),
            (4, Some(UNLOADED_STATE)),
            (5, Some(72)),
        ] {
            let Some(value) = with_current_nucleus(
                Some((71, 72)),
                || state,
                || {
                    loaded.push(candidate);
                    candidate
                },
            ) else {
                continue;
            };
            admitted.push(value);
        }
        assert_eq!(loaded, [1, 5]);
        assert_eq!(admitted, loaded);
    }
}
