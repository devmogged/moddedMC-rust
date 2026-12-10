//! The Draconian Nucleus encounter and its controller.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        Block, BlockUpdate, Content, ContentEvent, ShapeBox, State, UNLOADED, UNLOADED_STATE,
        UPDATE_ALL, World,
    },
    effects::SOUND_BLOCKS,
    entities::{
        ENTITY_ALIVE, ENTITY_PLAYER, ENTITY_SNEAKING, Entity, EntityChange, SET_BODY_YAW,
        SET_HEAD_YAW, SET_YAW,
    },
    interaction::{UseItem, UseMob, UseOnBlock, UseResult},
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
    let _ = LOOT.set(mobs::require_loot()?);
    Ok(())
}

static STATE_IDS: OnceLock<(u32, u32)> = OnceLock::new();
static NUCLEI: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> = LazyLock::new(Mutex::default);

pub fn register(
    content: Content,
    items: ItemDefaults,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let original = cfg!(feature = "original-assets");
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
            states: &[
                state("harvestable=false", "minecraft:bedrock"),
                state("harvestable=true", "minecraft:obsidian"),
            ],
        },
        None,
    )?;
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

fn track(world: World<'_>, pos: Pos) {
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
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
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
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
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
        positions.iter().copied().collect::<Vec<_>>()
    };
    for pos in positions {
        let _mutation = MUTATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut data = load(world, pos);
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
        let mut data = load(world, *pos);
        if data.owner != Some(owner) || data.wave == 0 || data.complete {
            continue;
        }
        for member in data.members.drain(..) {
            if let Some(id) = mobs.by_uuid(world, &member.map(|byte| byte as u8)) {
                entities.with_entity(world, id, |mob| mob.discard());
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
        let mut data = load(world, pos);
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
mod tests {
    use super::*;

    #[test]
    fn controller_block_use_passes_without_a_player() {
        assert_eq!(controller_block_result(None), UseResult::Pass);
        assert_eq!(controller_block_result(Some(false)), UseResult::Fail);
        assert_eq!(controller_block_result(Some(true)), UseResult::Success);
    }

    #[test]
    fn leash_rejects_members_of_inactive_or_replaced_encounters() {
        let member = [7; 16];
        let mut encounter = Encounter {
            wave: 1,
            members: vec![member],
            ..Encounter::default()
        };
        assert!(active_member(&encounter, member));
        assert!(!active_member(&encounter, [8; 16]));
        encounter.complete = true;
        assert!(!active_member(&encounter, member));
        encounter.complete = false;
        encounter.wave = 0;
        assert!(!active_member(&encounter, member));
    }

    #[test]
    fn summon_sounds_merge_only_same_event_within_forty_blocks_and_ten_ticks() {
        let mut recent = Vec::new();
        let origin = Pos { x: 0, y: 64, z: 0 };
        let edge = Pos { x: 40, ..origin };
        let outside = Pos { x: 41, ..origin };
        assert!(claim_sound(&mut recent, origin, "summon", 100));
        assert!(!claim_sound(&mut recent, edge, "summon", 110));
        assert!(claim_sound(&mut recent, outside, "summon", 110));
        assert!(claim_sound(&mut recent, origin, "later", 110));
        assert!(claim_sound(&mut recent, origin, "summon", 111));
        assert!(claim_sound(&mut recent, origin, "summon", 90));
    }

    #[test]
    fn encounter_areas_inflate_the_whole_block() {
        assert_eq!(
            nucleus_bounds(Pos { x: 5, y: 70, z: -5 }, 20.0),
            ([-15.0, 50.0, -25.0], [26.0, 91.0, 16.0])
        );
        assert_eq!(
            nucleus_bounds(Pos { x: 5, y: 70, z: -5 }, 64.0),
            ([-59.0, 6.0, -69.0], [70.0, 135.0, 60.0])
        );
    }

    #[test]
    fn encounter_nbt_round_trips_owner_and_active_members() {
        let owner = [-101; 16];
        let state = Encounter {
            owner: Some(owner),
            wave: 1,
            spawned: 1,
            members: vec![[-30; 16]],
            delay: 220,
            ..Encounter::default()
        };
        let bytes = fastnbt::to_bytes(&state).unwrap();
        let restored: Encounter = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.owner, Some(owner));
        assert_eq!(restored.members, state.members);
        assert_eq!(restored.delay, 220);
    }

    #[test]
    fn wave_display_uses_live_members_and_twenty_tick_refreshes() {
        let mut data = Encounter {
            wave: 2,
            spawned: 6,
            members: vec![[1; 16]; 3],
            last_signal: 240,
            music_start: 250,
            ..Encounter::default()
        };
        assert_eq!(wave_progress(&data), 3.0 / 9.0);
        assert!(!signal_due(&data, 259));
        assert!(signal_due(&data, 260));
        assert!(signal_due(&data, 100));
        data.members.clear();
        assert_eq!(wave_progress(&data), 0.0);
        data.spawned = 0;
        assert!(!signal_due(&data, 280));
        let restored: Encounter = fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        assert_eq!(restored.music_start, 250);
    }

    #[test]
    fn encounter_deadlines_survive_unloaded_ticks_and_legacy_countdowns_migrate_once() {
        let mut data = Encounter {
            wave: 1,
            delay: 120,
            cooldown: 500,
            ..Encounter::default()
        };
        assert!(data.migrate_timers(1000));
        assert!(!data.ready(1119));
        assert!(data.ready(1120));
        assert!(data.cooling_down(1499));
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let mut restored: Encounter = fastnbt::from_bytes(&bytes).unwrap();
        assert!(!restored.migrate_timers(2000));
        assert!(restored.ready(2000));
        assert!(!restored.cooling_down(2000));
        restored.effects_start = Some(2200);
        assert!(restored.encounter_active());
        restored.complete = true;
        assert!(!restored.encounter_active());
    }

    #[test]
    fn nucleus_spawn_animation_covers_the_whole_encounter() {
        let mut data = Encounter {
            effects_start: Some(200),
            ..Encounter::default()
        };
        assert!(!data.encounter_active());
        for wave in 1..=3 {
            data.wave = wave;
            assert!(data.encounter_active());
        }
        data.complete = true;
        assert!(!data.encounter_active());
        data = Encounter::default();
        assert!(!data.encounter_active());
    }

    #[test]
    fn nucleus_smoke_starts_at_deadline_and_stops_when_inactive() {
        let mut encounter = Encounter {
            effects_start: Some(1200),
            ..Encounter::default()
        };
        assert!(!encounter.smoke_active(1200));
        encounter.wave = 1;
        assert!(!encounter.smoke_active(1199));
        assert!(encounter.smoke_active(1200));
        encounter.wave = 2;
        encounter.effects_start = Some(1500);
        assert!(encounter.smoke_active(1500));
        encounter.wave = 3;
        assert!(encounter.smoke_active(1600));
        encounter.complete = true;
        assert!(!encounter.smoke_active(1600));
    }

    #[test]
    fn nucleus_smoke_uses_released_origin_and_drift() {
        let pos = Pos {
            x: 10,
            y: 64,
            z: -4,
        };
        let (at, velocity) = smoke_sample(pos, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(at, [10.41, 65.05, -3.41]);
        assert_eq!(velocity, [-0.003, 0.035, 0.003]);
        assert_eq!(
            smoke_sample(pos, [0.5; 4]),
            ([10.5, 65.05, -3.5], [0.0, 0.035, 0.0])
        );
    }
}
