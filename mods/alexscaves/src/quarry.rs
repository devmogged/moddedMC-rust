//! Magnetic Quarry geometry and native Smasher support for release 2.0.2.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ContentEvent, ENTITY_ITEM, EntityChange, LOADED, MOVED_STATE_CHANGED, SET_MOTION,
        STATE_CHANGED, UNLOADED,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_BLOCKS},
    entities::{self, EntitiesExtension, Entity},
    fluid_world,
    interaction::{UseItem, UseResult},
    loaded_volume, mobs,
    native_entity::{self, ActorKind, Event, Phase, Spawn},
    projectile_world::{self, ProjectileFactory},
    tags,
};
use serde::{Deserialize, Serialize};

pub(crate) const SMASHER: &str = "alexscaves:quarry_smasher";
const QUARRY: &str = "alexscaves:quarry";
const MARKER: &str = "alexscaves:magnetic_light";
const PROTECTED: &str = "alexscaves:unmovable";
const WIDTH: f32 = 0.9;
const HEIGHT: f32 = 1.2;
const COOLDOWN: i64 = 35;
const PULL_FOR: i64 = 20;
const STRIKE_SOUND: &str = "alexscaves:boundroid_slam";
const CRUSH_SOUND: &str = "alexscaves:quarry_crush";
const FINISHED: &str = "alexscaves:finished_quarry";

const BEHIND: [(&str, [i32; 2]); 4] = [
    ("north", [0, 1]),
    ("east", [-1, 0]),
    ("south", [0, -1]),
    ("west", [1, 0]),
];

static KIND: OnceLock<ActorKind> = OnceLock::new();
static QUARRY_STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
type Key = (&'static str, Pos);
static AREAS: Mutex<Option<HashMap<Key, Site>>> = Mutex::new(None);
type ActorKey = (&'static str, [u8; 16]);
static DRILLS: Mutex<Option<HashMap<ActorKey, Drill>>> = Mutex::new(None);

const MAX_MARKER_TRAVEL: i32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cell {
    Marker,
    Passable,
    Blocking,
}

impl Cell {
    fn mineable(self) -> bool {
        self != Self::Passable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    min: Pos,
    max: Pos,
}

fn offset(pos: Pos, delta: [i32; 2]) -> Pos {
    Pos {
        x: pos.x + delta[0],
        z: pos.z + delta[1],
        ..pos
    }
}

fn inverse([x, z]: [i32; 2]) -> [i32; 2] {
    [-x, -z]
}

fn marker(
    mut pos: Pos,
    delta: [i32; 2],
    classify: &mut impl FnMut(Pos) -> Option<Cell>,
) -> Option<Pos> {
    // The original tests its stopping cell after twenty moves as well.
    for _ in 0..=MAX_MARKER_TRAVEL {
        match classify(pos)? {
            Cell::Marker => return Some(pos),
            Cell::Passable => pos = offset(pos, delta),
            Cell::Blocking => return None,
        }
    }
    None
}

fn rectangle(
    quarry: Pos,
    behind: [i32; 2],
    mut classify: impl FnMut(Pos) -> Option<Cell>,
) -> Option<Area> {
    let [x, z] = behind;
    let left = [-z, x];
    let right = inverse(left);
    let first_row = offset(quarry, behind);
    let a = marker(offset(first_row, left), left, &mut classify)?;
    let b = marker(offset(first_row, right), right, &mut classify)?;
    let c = marker(offset(a, behind), behind, &mut classify)?;
    let d = marker(offset(b, behind), behind, &mut classify)?;
    if (d.x - c.x) * x + (d.z - c.z) * z != 0 {
        return None;
    }
    Some(Area {
        min: Pos {
            x: a.x.min(d.x),
            y: quarry.y,
            z: a.z.min(d.z),
        },
        max: Pos {
            x: a.x.max(d.x),
            y: quarry.y,
            z: a.z.max(d.z),
        },
    })
}

impl Area {
    fn highest(self, min_y: i32, mut admissible: impl FnMut(Pos) -> bool) -> Option<Pos> {
        // Traversing by height first yields the released highest admissible
        // cell, with the same x/z tie order, and avoids scanning the rest of
        // each empty vertical column once ore at this layer is found.
        for y in (min_y + 1..=self.min.y + 3).rev() {
            for x in self.min.x + 1..self.max.x {
                for z in self.min.z + 1..self.max.z {
                    let pos = Pos { x, y, z };
                    if admissible(pos) {
                        return Some(pos);
                    }
                }
            }
        }
        None
    }

    fn vicinity(self) -> ([f64; 3], [f64; 3]) {
        (
            [
                self.min.x.into(),
                f64::from(self.min.y) - 100.,
                self.min.z.into(),
            ],
            [
                f64::from(self.max.x) + 1.,
                f64::from(self.max.y) + 100.,
                f64::from(self.max.z) + 1.,
            ],
        )
    }
}

#[derive(Clone, Copy, Default)]
struct Site {
    next: i64,
    area: Option<Area>,
    operator: Option<[u8; 16]>,
}

#[derive(Default)]
struct Drill {
    target: Option<Pos>,
    dip: f64,
    last_strike: Option<(Pos, i64)>,
    pulled: Vec<(i32, [u8; 16])>,
    rescan_at: i64,
    survey_at: i64,
    announce_finished: bool,
    exhausted: bool,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    kind: String,
    quarry: Option<[i32; 3]>,
    initial_yaw: Option<f32>,
}

impl Payload {
    fn new(yaw: Option<f32>) -> Self {
        Self {
            kind: SMASHER.into(),
            quarry: None,
            initial_yaw: yaw,
        }
    }
    fn pos(&self) -> Option<Pos> {
        let [x, y, z] = self.quarry?;
        Some(Pos { x, y, z })
    }
}

pub(crate) struct Factory;
impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == SMASHER)
            .then(|| serde_json::to_vec(&Payload::new(None)).ok())
            .flatten()
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::GameTime,
        WorldExtension::Dimension,
        WorldExtension::DescribeState,
        WorldExtension::Survival,
        WorldExtension::Destroy,
        WorldExtension::DimensionMinimumY,
        WorldExtension::Random,
    ] {
        content.require_extension(ext)?;
    }
    native_entity::require_staged_actor_debit()?;
    projectile_world::require_named_actors()?;
    loaded_volume::require()?;
    fluid_world::require()?;
    tags::require()?;
    let es = entities::require()?;
    es.require_extension(EntitiesExtension::Movement)?;
    es.require_registry_id()?;
    let mobs = mobs::require()?;
    mobs.require_extension(mobs::MobsExtension::Taming)?;
    mobs.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>, kind: ActorKind) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)?;
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_criterion_trigger(reg, FINISHED)?;
    projectile_world::require_named_actors()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_physical::<Factory>(reg, SMASHER, WIDTH, HEIGHT)
}

pub(crate) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != SMASHER {
        return UseResult::Pass;
    }
    let (Some(kind), Some(player), Ok(debit), Ok(volume)) = (
        KIND.get(),
        ctx.player,
        native_entity::require_staged_actor_debit(),
        loaded_volume::require(),
    ) else {
        return UseResult::Fail;
    };
    let Some((position, yaw)) = crate::submarine::deployment_hit(ctx.world, player) else {
        return UseResult::Pass;
    };
    let [x, y, z] = position;
    let h = f64::from(WIDTH) * 0.5;
    if !volume
        .inspect(
            ctx.world,
            [x - h, y, z - h],
            [x + h, y + f64::from(HEIGHT), z + h],
            &[],
        )
        .is_some_and(|area| !area.blocked)
    {
        return UseResult::Fail;
    }
    let Some(data) = serde_json::to_vec(&Payload::new(Some(yaw))).ok() else {
        return UseResult::Fail;
    };
    let mut uuid: [u8; 16] = rand::random();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    if debit.spawn(
        ctx.world,
        player,
        &mut ctx.stack,
        *kind,
        &Spawn {
            uuid,
            position,
            width: WIDTH,
            height: HEIGHT,
            physics: true,
            data: &data,
        },
    ) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn direction(state: u32) -> Option<[i32; 2]> {
    let content = *crate::CONTENT.get()?;
    QUARRY_STATES
        .get_or_init(|| BEHIND.map(|(name, _)| content.state(&format!("{QUARRY}[facing={name}]"))))
        .iter()
        .position(|&id| id == Some(state))
        .map(|facing| BEHIND[facing].1)
}

pub(crate) fn track_sites(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let (Some(dimension), Some(now)) = (world.dimension_id(), world.game_time()) else {
        return;
    };
    for event in events.iter().filter(|event| {
        matches!(
            event.reason,
            LOADED | UNLOADED | STATE_CHANGED | MOVED_STATE_CHANGED
        )
    }) {
        let facing = direction(event.state);
        if facing.is_none() && direction(event.previous).is_none() {
            continue;
        }
        let key = (dimension, event.position);
        let mut table = AREAS.lock().unwrap_or_else(PoisonError::into_inner);
        let map = table.get_or_insert_with(HashMap::new);
        if facing.is_some() && event.reason != UNLOADED {
            map.insert(
                key,
                Site {
                    next: now,
                    area: None,
                    operator: None,
                },
            );
        } else {
            map.remove(&key);
        }
    }
}

fn cell(world: World<'_>, pos: Pos, item_tags: tags::Tags) -> Option<Cell> {
    classify(world, pos, world.block_state(pos)?, item_tags)
}

fn classify(world: World<'_>, pos: Pos, state: u32, item_tags: tags::Tags) -> Option<Cell> {
    let state = crate::CONTENT.get()?.describe_state(state)?;
    let id = state.split('[').next()?;
    if id == MARKER {
        return Some(Cell::Marker);
    }
    // Pure liquids are exempt, not every waterlogged or non-solid block.
    // A missing chunk terminates the survey rather than masquerading as air.
    Some(
        if item_tags.contains("block", PROTECTED, id)
            || matches!(
                id,
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
            || world.destroy_speed(pos)? < 0.
            || fluid_world::require()
                .ok()?
                .inspect(world, pos)?
                .liquid_block
        {
            Cell::Passable
        } else {
            Cell::Blocking
        },
    )
}

fn area_for(world: World<'_>, dimension: &'static str, pos: Pos, now: i64) -> Option<Area> {
    let key = (dimension, pos);
    let cached = AREAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&key)
        .copied()?;
    if now < cached.next {
        return cached.area;
    }
    let facing = direction(world.block_state(pos)?)?;
    let tags = tags::require().ok()?;
    let mut classes = HashMap::new();
    let area = rectangle(pos, facing, |position| {
        cached_cell(world, position, tags, &mut classes)
    })
    .filter(|area| {
        // A loaded perimeter is not evidence that every interior column is
        // available. In particular an unloaded interior must never earn the
        // finished-quarry advancement.
        (area.min.x >> 4..=area.max.x >> 4).all(|x| {
            (area.min.z >> 4..=area.max.z >> 4).all(|z| {
                world
                    .block_state(Pos {
                        x: x << 4,
                        y: pos.y,
                        z: z << 4,
                    })
                    .is_some()
            })
        })
    });
    let next = now + 20 + i64::from(world.random_int(20).unwrap_or(0));
    if let Some(site) = AREAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()?
        .get_mut(&key)
    {
        site.next = next;
        site.area = area;
    }
    area
}

fn cached_cell(
    world: World<'_>,
    pos: Pos,
    tags: tags::Tags,
    classes: &mut HashMap<u32, Cell>,
) -> Option<Cell> {
    let state = world.block_state(pos)?;
    if let Some(cell) = classes.get(&state) {
        return Some(*cell);
    }
    let cell = classify(world, pos, state, tags)?;
    classes.insert(state, cell);
    Some(cell)
}

fn claim(key: Key, uuid: [u8; 16]) -> bool {
    let mut table = AREAS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(site) = table.as_mut().and_then(|sites| sites.get_mut(&key)) else {
        return false;
    };
    if site.operator.is_some_and(|id| id != uuid) {
        return false;
    }
    site.operator = Some(uuid);
    true
}

fn release_site(key: Key, uuid: [u8; 16]) {
    let mut table = AREAS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(site) = table.as_mut().and_then(|sites| sites.get_mut(&key))
        && site.operator == Some(uuid)
    {
        site.operator = None;
    }
}

fn nearby(
    world: World<'_>,
    mob: Entity<'_>,
    dimension: &'static str,
    uuid: [u8; 16],
    now: i64,
) -> Option<(Pos, Area)> {
    let own = mob.view()?.position;
    let nearby = AREAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .iter()
        .filter_map(|(&(dim, at), site)| {
            (dim == dimension
                && site.operator.is_none_or(|id| id == uuid)
                && (f64::from(at.x) - own[0]).abs() <= 22.
                && (f64::from(at.z) - own[2]).abs() <= 22.)
                .then_some(at)
        })
        .collect::<Vec<_>>();
    let entities = entities::require().ok()?;
    nearby
        .into_iter()
        .filter_map(|pos| {
            let area = area_for(world, dimension, pos, now)?;
            let (lo, hi) = area.vicinity();
            if (0..3).any(|i| own[i] < lo[i] || own[i] > hi[i]) {
                return None;
            }
            let at = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ];
            let mine = distance(at, own);
            let closer = entities
                .entities_in(world, lo, hi, mob.id())
                .into_iter()
                .any(|id| {
                    entities.with_entity(world, id, |candidate| {
                        candidate.registry_id() == SMASHER
                            && candidate.view().is_some_and(|view| {
                                let other = distance(at, view.position);
                                other < mine || other == mine && id < mob.id()
                            })
                    }) == Some(true)
                });
            (!closer).then_some((mine, pos, area))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, pos, area)| (pos, area))
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn step(world: World<'_>, mob: Entity<'_>, now: i64, at: Pos, area: Area, drill: &mut Drill) {
    let (Some(view), Some(min_y), Ok(tags)) = (mob.view(), world.min_y(), tags::require()) else {
        return;
    };
    if let Some((prior, time)) = drill.last_strike
        && now - time <= PULL_FOR
    {
        pull_items(
            world,
            view.position,
            prior,
            at,
            now - time,
            &mut drill.pulled,
        );
    }
    if drill
        .target
        .is_some_and(|pos| !cell(world, pos, tags).is_some_and(Cell::mineable))
    {
        drill.target = None;
    }
    if drill.target.is_none() && now >= drill.rescan_at {
        let mut classes = HashMap::new();
        drill.target = area.highest(min_y, |pos| {
            cached_cell(world, pos, tags, &mut classes).is_some_and(Cell::mineable)
        });
        drill.rescan_at = now + if drill.target.is_some() { 1 } else { 30 };
        // A valid excavation is exhausted, not merely disabled by missing
        // lights or refused by the world protection policy.
        let completed = drill.target.is_none();
        drill.announce_finished |= completed && !drill.exhausted;
        drill.exhausted = completed;
    }
    let Some(target) = drill.target else {
        idle(mob);
        return;
    };
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(mob, true);
    }
    let base = [
        f64::from(target.x) + 0.5,
        f64::from(at.y) + 4.,
        f64::from(target.z) + 0.5,
    ];
    if distance(base, view.position) >= 0.5 {
        drill.dip = 0.;
        mob.move_by(std::array::from_fn(|i| {
            ((base[i] - view.position[i]) * 0.17).clamp(-0.36, 0.36)
        }));
        return;
    }
    if drill
        .last_strike
        .is_some_and(|(_, time)| now - time < COOLDOWN)
    {
        return;
    }
    // Lower the head toward the selected block's centre; the release's 1.1
    // contact threshold, not mere selection, pays the protected break.
    let surface = f64::from(target.y) + 0.5;
    drill.dip += ((view.position[1] - surface - drill.dip) * 0.28).max(0.2);
    if (view.position[1] - drill.dip - surface).abs() >= 1.1 {
        return;
    }
    // The released Smasher is a placed machine, not a griefing mob. Use
    // Level.destroyBlock's native drops and protected-cell handling.
    if cell(world, target, tags).is_some_and(Cell::mineable) && world.destroy(target, true) {
        drill.last_strike = Some((target, now));
        if let Ok(audio) = effects::require() {
            audio.play_sound(
                world,
                [
                    f64::from(target.x) + 0.5,
                    surface,
                    f64::from(target.z) + 0.5,
                ],
                STRIKE_SOUND,
                SOUND_BLOCKS,
                1.5,
                1.,
            );
        }
    } else {
        drill.rescan_at = now + 20;
    }
    drill.dip = 0.;
    drill.target = None;
}

fn pull_items(
    world: World<'_>,
    body: [f64; 3],
    prior: Pos,
    quarry: Pos,
    elapsed: i64,
    pulled: &mut Vec<(i32, [u8; 16])>,
) {
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    let head = [
        body[0],
        (body[1] - 1.).min(f64::from(prior.y) + 1. + elapsed as f64 * 0.55),
        body[2],
    ];
    let outlet = [
        f64::from(quarry.x) + 0.5,
        f64::from(quarry.y) + 1.,
        f64::from(quarry.z) + 0.5,
    ];
    let low = [head[0] - 2., head[1] - 4., head[2] - 2.];
    let high = [head[0] + 2., head[1] + 4., head[2] + 2.];
    let mut found = false;
    for id in entities.entities_in(world, low, high, -1) {
        if let Some(uuid) = entities
            .with_entity(world, id, |item| {
                item.view().filter(|view| view.kind & ENTITY_ITEM != 0)?;
                mobs.uuid(item)
            })
            .flatten()
        {
            if !pulled.contains(&(id, uuid)) {
                pulled.push((id, uuid));
            }
            found = true;
        }
    }
    let facing = world.block_state(quarry).and_then(direction).map(inverse);
    for &(id, uuid) in pulled.iter() {
        entities.with_entity(world, id, |item| {
            if mobs.uuid(item) != Some(uuid) {
                return;
            }
            if elapsed >= PULL_FOR {
                if let Some([x, z]) = facing {
                    item.set_position(outlet);
                    item.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: [f64::from(x) * 0.1, 0.4, f64::from(z) * 0.1],
                        ..EntityChange::default()
                    });
                }
            } else {
                item.set_position([head[0], head[1] + 0.5, head[2]]);
                item.change(&EntityChange {
                    mask: SET_MOTION,
                    ..EntityChange::default()
                });
            }
        });
    }
    if found && let Ok(audio) = effects::require() {
        let pitch = 0.9 + world.random_float().unwrap_or(0.5) * 0.2;
        audio.play_sound(world, outlet, CRUSH_SOUND, SOUND_BLOCKS, 1., pitch);
    }
    if elapsed >= PULL_FOR {
        pulled.clear();
    }
}

fn announce(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(view), Ok(entities), Ok(mobs)) = (mob.view(), entities::require(), mobs::require())
    else {
        return false;
    };
    let mut witnessed = false;
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            // The original compares the native float distance strictly below
            // twenty; observers are not filtered by line of sight or mode.
            if player
                .view()
                .is_some_and(|other| (distance(view.position, other.position) as f32) < 20.)
            {
                witnessed = true;
                mobs.fire_criterion_trigger(player, FINISHED, "{}");
            }
        });
    }
    witnessed
}

fn idle(mob: Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(mob, false);
    }
}

#[derive(Default)]
struct Wear {
    amount: i32,
    settling: bool,
}
static WEAR: Mutex<Option<HashMap<ActorKey, Wear>>> = Mutex::new(None);

fn advance_wear(key: ActorKey, age: i32) {
    if age % 500 != 0 {
        return;
    }
    let mut wear = WEAR.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(wear) = wear.as_mut().and_then(|records| records.get_mut(&key))
        && !wear.settling
        && wear.amount > 0
    {
        wear.amount -= 1;
    }
}

fn forget_wear(key: ActorKey) {
    if let Some(records) = WEAR.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        records.remove(&key);
    }
}

pub(crate) fn hurt(event: &native_entity::DamageEvent<'_>) -> Option<bool> {
    let actors = native_entity::require().ok()?;
    let before = actors.data(event.actor)?;
    let payload: Payload = serde_json::from_slice(&before).ok()?;
    if payload.kind != SMASHER {
        return None;
    }
    let Some((dimension, uuid, view)) = event
        .world
        .dimension_id()
        .zip(mobs::require().ok().and_then(|mobs| mobs.uuid(event.actor)))
        .zip(event.actor.view())
        .map(|((dimension, uuid), view)| (dimension, uuid, view))
    else {
        return Some(false);
    };
    if event.actor.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
        || !event.amount.is_finite()
        || event.amount < 0.
    {
        return Some(false);
    }
    let key = (dimension, uuid);
    {
        let mut map = WEAR.lock().unwrap_or_else(PoisonError::into_inner);
        let wear = map.get_or_insert_with(HashMap::new).entry(key).or_default();
        if wear.settling {
            return Some(false);
        }
        let next = (wear.amount as f32 + event.amount) as i32;
        if next < 10 {
            wear.amount = next;
            return Some(true);
        }
        wear.settling = true;
    }
    let loot = [
        "alexscaves:azure_neodymium_ingot",
        "alexscaves:scarlet_neodymium_ingot",
    ]
    .map(|id| {
        // Native settlement accepts the complete ItemStack codec, not a
        // convenient shorthand that could silently discard saved components.
        fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1_i32, "components": {}})).ok()
    });
    let paid = match loot {
        [Some(azure), Some(scarlet)] => {
            moddedmc_api::player_transactions::require_actor_item_return().is_ok_and(|settle| {
                settle.retire_to_ground(
                    event.world,
                    event.actor,
                    &uuid,
                    &before,
                    &[&azure, &scarlet],
                )
            })
        }
        _ => false,
    };
    if paid {
        forget_wear(key);
        if let Ok(audio) = effects::require() {
            audio.play_sound(
                event.world,
                view.position,
                "minecraft:entity.item.break",
                effects::SOUND_NEUTRAL,
                1.,
                1.,
            );
        }
    } else if let Some(wear) = WEAR
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|records| records.get_mut(&key))
    {
        wear.settling = false;
    }
    Some(paid)
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(mut payload) = event
        .actor
        .data()
        .and_then(|bytes| serde_json::from_slice::<Payload>(&bytes).ok())
        .filter(|payload| payload.kind == SMASHER)
    else {
        return false;
    };
    let (Some(dimension), Some(now)) = (event.world.dimension_id(), event.world.game_time()) else {
        return true;
    };
    let key = (dimension, event.actor.uuid);
    let entity = event.actor.entity;
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        forget_wear(key);
        if let Some(pos) = payload.pos() {
            release_site((dimension, pos), event.actor.uuid);
        }
        if let Some(map) = DRILLS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            map.remove(&key);
        }
        return true;
    }
    if event.phase == Phase::Loaded {
        if !projectile_world::require_named_actors()
            .is_ok_and(|types| types.assign(entity, SMASHER))
        {
            return false;
        }
        if let Some(yaw) = payload.initial_yaw.take() {
            entity.change(&EntityChange {
                mask: moddedmc_api::abi::SET_YAW,
                yaw,
                ..EntityChange::default()
            });
            if let Ok(bytes) = serde_json::to_vec(&payload) {
                event.actor.set_data(&bytes);
            }
        }
        return true;
    }
    if event.phase != Phase::Tick {
        return false;
    }
    if let Some(age) = entity.age() {
        advance_wear(key, age);
    }
    let mut drill = DRILLS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .remove(&key)
        .unwrap_or_default();
    let held = payload
        .pos()
        .and_then(|pos| area_for(event.world, dimension, pos, now).map(|area| (pos, area)));
    let assignment = held.or_else(|| {
        if now < drill.survey_at {
            return None;
        }
        drill.survey_at = now + 10;
        nearby(event.world, entity, dimension, event.actor.uuid, now)
    });
    if drill.announce_finished
        && entity.age().is_some_and(|age| age % 20 == 0)
        && announce(event.world, entity)
    {
        drill.announce_finished = false;
    }
    if let Some((pos, area)) =
        assignment.filter(|(pos, _)| claim((dimension, *pos), event.actor.uuid))
    {
        if payload.pos() != Some(pos) {
            if let Some(old) = payload.pos() {
                release_site((dimension, old), event.actor.uuid);
            }
            drill = Drill::default();
            payload.quarry = Some([pos.x, pos.y, pos.z]);
            if let Ok(bytes) = serde_json::to_vec(&payload) {
                event.actor.set_data(&bytes);
            }
        }
        step(event.world, entity, now, pos, area, &mut drill);
    } else {
        if let Some(pos) = payload.pos() {
            release_site((dimension, pos), event.actor.uuid);
        }
        drill.target = None;
        idle(entity);
    }
    DRILLS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(key, drill);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUARRY: Pos = Pos { x: -2, y: 60, z: 3 };

    #[test]
    fn four_markers_need_a_square_ended_loaded_rectangle() {
        let markers = [(-7, 4), (3, 4), (-7, 13), (3, 13)];
        let observe = |pos: Pos| {
            Some(if markers.contains(&(pos.x, pos.z)) {
                Cell::Marker
            } else {
                Cell::Passable
            })
        };
        let area = rectangle(QUARRY, [0, 1], observe).unwrap();
        assert_eq!(
            (area.min.x, area.min.z, area.max.x, area.max.z),
            (-7, 4, 3, 13)
        );
        assert!(
            rectangle(QUARRY, [0, 1], |pos| if pos.x == -7 && pos.z == 7 {
                None
            } else {
                observe(pos)
            })
            .is_none()
        );
        assert!(
            rectangle(QUARRY, [0, 1], |pos| if pos.x == -7 && pos.z == 7 {
                Some(Cell::Blocking)
            } else {
                observe(pos)
            })
            .is_none()
        );
        assert!(
            rectangle(QUARRY, [0, 1], |pos| match (pos.x, pos.z) {
                (3, 13) => Some(Cell::Passable),
                (3, 14) => Some(Cell::Marker),
                _ => observe(pos),
            })
            .is_none()
        );
    }

    #[test]
    fn highest_layer_excludes_edges_and_keeps_original_tie_order() {
        let area = Area {
            min: Pos {
                x: -2,
                y: 15,
                z: -3,
            },
            max: Pos { x: 5, y: 15, z: 5 },
        };
        let mineable = [
            Pos { x: -2, y: 18, z: 1 },
            Pos { x: 2, y: 17, z: 2 },
            Pos { x: 1, y: 17, z: 3 },
            Pos { x: -1, y: 9, z: 0 },
        ];
        assert_eq!(
            area.highest(7, |pos| mineable.contains(&pos)),
            Some(mineable[2])
        );
        assert!(area.highest(7, |pos| pos.y == 7).is_none());
    }
}
