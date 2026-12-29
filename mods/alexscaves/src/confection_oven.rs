//! Confection Oven 2.0.2: a powered, five-member batch with a loaded-tick cooldown.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, EntityChange},
    block_output::{self, ArchiveEdit},
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, MobsExtension},
    saved_data, tags,
};

use crate::release_saved_fields::confection_oven::{
    COLOR_KEY, COOLDOWN_KEY, LEFT_KEY, SavedFields,
};

const OVEN: &str = "alexscaves:confection_oven";
pub(crate) const ID: &str = OVEN;
pub(crate) const MAN: &str = "alexscaves:gingerbread_man";
const ACTOR: &str = "alexscaves:confection_oven_spawn";
const MEMBERS: &str = "ReleasedWaveMembers";
const COOKING: i32 = 100;
const COOLING: i32 = 300;
const WAVE: i32 = 5;
const PERIOD: i32 = COOKING / WAVE;
const FIRST_LIFETIME: i32 = 100;
const VARIANTS: i32 = 9;
const MAX_RGB: i32 = 0xff_ffff;
const ROCK_CANDIES: &str = "alexscaves:rock_candies";
type Data = BTreeMap<String, Value>;
type Expiring = BTreeSet<(&'static str, [u8; 16])>;
static EXPIRY_KEY: OnceLock<saved_data::Key> = OnceLock::new();
static EXPIRING: Mutex<Expiring> = Mutex::new(BTreeSet::new());

const DYES: [(&str, i32); 16] = [
    ("white", 0xffffff),
    ("orange", 0xff681f),
    ("magenta", 0xff00ff),
    ("light_blue", 0x9ac0cd),
    ("yellow", 0xffff00),
    ("lime", 0xbfff00),
    ("pink", 0xff69b4),
    ("gray", 0x808080),
    ("light_gray", 0xd3d3d3),
    ("cyan", 0x00ffff),
    ("purple", 0xa020f0),
    ("blue", 0x0000ff),
    ("brown", 0x8b4513),
    ("green", 0x00ff00),
    ("red", 0xff0000),
    ("black", 0),
];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_active_entity_tick_end()?;
    content.require_extension(WorldExtension::NeighborSignal)?;
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    content.require_extension(WorldExtension::Random)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Data)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_lifecycle()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    block_output::require_archive_discard()?;
    saved_data::require()?;
    saved_data::require_checked()?;
    tags::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(registry, MAN, 0, Some(crate::mob_catalog::tick), None)?;
    mobs.on_death(registry, MAN, death)?;
    let saved = saved_data::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let key = saved.register(registry, "confection_oven_expiry")?;
    EXPIRY_KEY
        .set(key)
        .map_err(|_| RegistrationError::DuplicateId)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if OvenMan::load(mob).is_some()
        && let Ok(loot) = mobs::require_loot()
    {
        // Vanilla oven-dwellers suppress their table and do not reward experience.
        loot.defer_death_drops(mob, 0, 10, Some(0));
    }
}

#[derive(Clone, Copy)]
enum Facing {
    North,
    East,
    South,
    West,
    Up,
    Down,
}

impl Facing {
    fn get(state: &str) -> Option<Self> {
        let props = state
            .strip_prefix(OVEN)?
            .strip_prefix('[')?
            .strip_suffix(']')?;
        match props.split(',').find_map(|p| p.strip_prefix("facing="))? {
            "north" => Some(Self::North),
            "east" => Some(Self::East),
            "south" => Some(Self::South),
            "west" => Some(Self::West),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    fn dye_at(self, source: Pos) -> Pos {
        match self {
            Self::Up => source.offset(0, 0, 1),
            Self::Down => source.offset(0, 0, -1),
            _ => source.offset(0, -1, 0),
        }
    }

    fn outlet(self) -> ([f64; 3], f32) {
        let z = f64::from(0.7_f32);
        match self {
            Self::North => ([0., -0.25, -z], 180.),
            Self::East => ([z, -0.25, 0.], 270.),
            Self::South => ([0., -0.25, z], 0.),
            Self::West => ([-z, -0.25, 0.], 90.),
            Self::Up => ([0., z, -0.25], 0.),
            Self::Down => ([0., -z, 0.25], 0.),
        }
    }
}

fn rgb(world: World<'_>, at: Pos, facing: Facing) -> Option<i32> {
    let dye = world
        .block_state(facing.dye_at(at))
        .and_then(crate::worldgen::block_id)
        .filter(|id| tags::require().is_ok_and(|t| t.contains("block", ROCK_CANDIES, id)))
        .and_then(|id| {
            let name = id.strip_prefix("alexscaves:rock_candy_")?;
            DYES.iter().find(|row| row.0 == name).map(|row| row.1)
        });
    dye.or_else(|| world.random_int(MAX_RGB))
}

struct Clock {
    cooldown: i32,
    left: i32,
    color: i32,
    members: Vec<[u8; 16]>,
}

impl Clock {
    fn read(data: &Data) -> Option<Self> {
        if [COOLDOWN_KEY, LEFT_KEY, COLOR_KEY].into_iter().any(|key| {
            data.get(key)
                .is_some_and(|value| !matches!(value, Value::Int(_)))
        }) {
            return None;
        }
        let SavedFields {
            cooldown,
            left,
            color,
        } = SavedFields::read(data);
        if !(-COOKING..=COOLING).contains(&cooldown)
            || !(0..=WAVE).contains(&left)
            || !(0..=MAX_RGB).contains(&color)
        {
            return None;
        }
        let members = match data.get(MEMBERS) {
            None => Vec::new(),
            Some(Value::List(members)) if members.len() <= WAVE as usize => members
                .iter()
                .map(|row| {
                    let Value::ByteArray(uuid) = row else {
                        return None;
                    };
                    Some(
                        <[i8; 16]>::try_from(uuid.as_ref())
                            .ok()?
                            .map(i8::cast_unsigned),
                    )
                })
                .collect::<Option<_>>()?,
            _ => return None,
        };
        Some(Self {
            cooldown,
            left,
            color,
            members,
        })
    }

    fn write(&self, data: &mut Data) -> Option<Vec<u8>> {
        SavedFields {
            cooldown: self.cooldown,
            left: self.left,
            color: self.color,
        }
        .write_to(data);
        if self.members.is_empty() {
            data.remove(MEMBERS);
        } else {
            data.insert(
                MEMBERS.into(),
                Value::List(
                    self.members
                        .iter()
                        .map(|uuid| {
                            Value::ByteArray(ByteArray::new(uuid.map(u8::cast_signed).to_vec()))
                        })
                        .collect(),
                ),
            );
        }
        fastnbt::to_bytes(data).ok()
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct OvenMan {
    at: [i32; 3],
    team: i32,
    variant: i32,
    remaining: i32,
}

impl OvenMan {
    fn read(raw: &[u8]) -> Option<Self> {
        let stored: Self = fastnbt::from_bytes(raw).ok()?;
        ((0..=COOLING).contains(&stored.remaining)
            && (0..VARIANTS).contains(&stored.variant)
            && (0..=MAX_RGB).contains(&stored.team))
        .then_some(stored)
    }

    fn load(mob: Entity<'_>) -> Option<Self> {
        Self::read(&mob.data(ACTOR)?)
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|data| mob.set_data(ACTOR, &data))
    }
}

pub(crate) fn tick_man(world: World<'_>, mob: Entity<'_>) {
    let Some(mut data) = OvenMan::load(mob) else {
        return;
    };
    if data.remaining == 0 {
        // A paid hand must not disappear with the ordinary oven actor. Native
        // mob ticks own a shared fence; the serial world callback retires it.
        let (Some(dimension), Some(uuid)) = (
            world.dimension_id(),
            mobs::require().ok().and_then(|api| api.uuid(mob)),
        ) else {
            return;
        };
        let mut ready = EXPIRING.lock().unwrap_or_else(PoisonError::into_inner);
        if ready.len() < 512 {
            ready.insert((dimension, uuid));
        }
    } else {
        data.remaining -= 1;
        data.save(mob);
    }
}

pub(crate) fn oven_born(mob: Entity<'_>) -> bool {
    OvenMan::load(mob).is_some()
}

pub(crate) fn delivery_mode(mob: Entity<'_>) -> Option<bool> {
    let Some(raw) = mob.data(ACTOR) else {
        return Some(false);
    };
    let state = OvenMan::read(&raw)?;
    // The selected ordinary oven case is healthy and has no authored limb
    // loss. Wounded/lost-limb behavior is separate from this native route.
    let (health, max) = mobs::require().ok()?.health(mob)?;
    (state.remaining > 0 && health == max && max > 0.).then_some(true)
}

fn next_expiry_claim(before: &[u8], uuid: [u8; 16]) -> Option<Vec<u8>> {
    let before: [u8; 24] = before.try_into().ok()?;
    let number = u64::from_be_bytes(before[..8].try_into().ok()?);
    if (number == 0 && before[8..] != [0; 16]) || (number > 0 && before[8..] == uuid) {
        return None;
    }
    let mut after = number.checked_add(1)?.to_be_bytes().to_vec();
    after.extend_from_slice(&uuid);
    Some(after)
}

fn expiry_claim(world: World<'_>, key: saved_data::Key) -> Option<Vec<u8>> {
    let saved = saved_data::require().ok()?;
    let zero = [0u8; 24];
    let before = if let Some(before) = saved.read(&world, key) {
        before
    } else {
        // Initialize metadata only. A paid actor and all outputs are still
        // untouched; an existing record must never be overwritten here.
        if !saved_data::require_checked().ok()?.write(
            world,
            ArchiveEdit {
                key,
                expected: None,
                replacement: &zero,
            },
        ) {
            return None;
        }
        zero.to_vec()
    };
    if before.len() != zero.len() {
        return None;
    }
    if before == zero && !saved_data::flush_funded(world, key, &before) {
        return None;
    }
    Some(before)
}

/// Pure planner over the actual complete checkpointed live actor, not a
/// guessed item or a second copy of its equipment in mod state.
fn expiry_stacks(record: &[u8], expected_uuid: [u8; 16]) -> Option<Vec<Vec<u8>>> {
    let root: Data = fastnbt::from_bytes(record).ok()?;
    let Value::IntArray(words) = root.get("UUID")? else {
        return None;
    };
    if words.len() != 4 {
        return None;
    }
    let mut uuid = [0; 16];
    for (word, bytes) in words.iter().zip(uuid.as_chunks_mut::<4>().0) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    if uuid != expected_uuid
        || !matches!(root.get("Health"), Some(Value::Float(health)) if *health > 0.)
        || !matches!(root.get("DeathTime"), Some(Value::Short(0)))
        || root
            .get("Passengers")
            .is_some_and(|value| !matches!(value, Value::List(passengers) if passengers.is_empty()))
    {
        return None;
    }
    let Value::Compound(data) = root.get("data")? else {
        return None;
    };
    let Value::Compound(logical) = data.get("moddedmc")? else {
        return None;
    };
    if !matches!(logical.get("mob"), Some(Value::String(kind)) if kind == MAN) {
        return None;
    }
    let Value::Compound(saved) = data.get(ACTOR)? else {
        return None;
    };
    if OvenMan::read(&fastnbt::to_bytes(saved).ok()?)?.remaining != 0 {
        return None;
    }
    let Some(equipment) = root.get("equipment") else {
        return Some(Vec::new());
    };
    let Value::Compound(equipment) = equipment else {
        return None;
    };
    // The release explicitly returns its two hands. Do not silently destroy
    // any other unexpected equipment in this selected ordinary retirement.
    if equipment
        .keys()
        .any(|slot| !matches!(slot.as_str(), "mainhand" | "offhand"))
    {
        return None;
    }
    let mut stacks = Vec::new();
    for slot in ["mainhand", "offhand"] {
        let Some(stack) = equipment.get(slot) else {
            continue;
        };
        let Value::Compound(stack) = stack else {
            return None;
        };
        if !matches!(stack.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:air")
            || !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
        {
            return None;
        }
        stacks.push(fastnbt::to_bytes(stack).ok()?);
    }
    Some(stacks)
}

pub(crate) fn expire_ready(world: World<'_>) {
    let (Some(dimension), Some(&key), Ok(mobs), Ok(entities), Ok(discard)) = (
        world.dimension_id(),
        EXPIRY_KEY.get(),
        mobs::require(),
        entities::require(),
        block_output::require_archive_discard(),
    ) else {
        return;
    };
    let ready = {
        let mut queue = EXPIRING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ready = Vec::new();
        queue.retain(|(owner, uuid)| {
            if *owner == dimension {
                ready.push(*uuid);
                false
            } else {
                true
            }
        });
        ready
    };
    for uuid in ready {
        let Some(id) = mobs.by_uuid(world, &uuid) else {
            continue;
        };
        let _ = entities.with_entity(world, id, |mob| {
            if mobs.kind(mob) != Some(MAN)
                || !OvenMan::load(mob).is_some_and(|state| state.remaining == 0)
                || mob.flags() & abi::ENTITY_ALIVE == 0
            {
                return;
            }
            let Some(before) = expiry_claim(world, key) else {
                return;
            };
            let Some(after) = next_expiry_claim(&before, uuid) else {
                return;
            };
            // This already journals actual source removal, claim advance and
            // every exact real hand output in one existing durable decision.
            // Rejection leaves the same expired actor for its next live tick.
            discard.discard(world, mob, key, Some(&before), |record| {
                Some((after, expiry_stacks(record, uuid)?))
            });
        });
    }
}

fn publish(world: World<'_>, at: Pos, facing: Facing, color: i32) -> Option<[u8; 16]> {
    let mobs = mobs::require().ok()?;
    let entities = entities::require().ok()?;
    let loot = mobs::require_loot().ok()?;
    let variant = world.random_int(VARIANTS)?;
    let (offset, yaw) = facing.outlet();
    let mut pos = crate::cave_eggs::center(at);
    for (center, offset) in pos.iter_mut().zip(offset) {
        *center += offset;
    }
    let id = mobs.spawn(world, MAN, pos)?;
    entities.with_entity(world, id, |mob| {
        let state = OvenMan {
            at: [at.x, at.y, at.z],
            team: color,
            variant,
            remaining: FIRST_LIFETIME,
        };
        let mut motion = offset.map(|axis| axis * 0.25);
        motion[1] += 0.3;
        if mobs.kind(mob) == Some(MAN)
            && state.save(mob)
            && mobs.make_persistent(mob)
            && loot.suppress(mob)
            && mob.change(&EntityChange {
                mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW | abi::SET_HEAD_YAW,
                motion,
                yaw,
                body_yaw: yaw,
                head_yaw: yaw,
                ..Default::default()
            })
        {
            mobs.uuid(mob)
        } else {
            mob.discard();
            None
        }
    })?
}

fn release_batch(world: World<'_>, at: Pos, members: Vec<[u8; 16]>) {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return;
    };
    for uuid in members {
        if let Some(id) = mobs.by_uuid(world, &uuid) {
            entities.with_entity(world, id, |mob| {
                if mobs.kind(mob) == Some(MAN)
                    && let Some(mut data) = OvenMan::load(mob)
                    && data.at == [at.x, at.y, at.z]
                {
                    data.remaining = COOLING;
                    data.save(mob);
                }
            });
        }
    }
}

pub(crate) fn is_oven(state: u32) -> bool {
    crate::CONTENT
        .get()
        .and_then(|c| c.describe_state(state))
        .is_some_and(|state| Facing::get(&state).is_some())
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32, incarnation: u64) {
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let Some(desc) = content.describe_state(state) else {
        return;
    };
    let Some(facing) = Facing::get(&desc) else {
        return;
    };
    let powered = world.has_neighbor_signal(pos);
    if !powered && desc.contains("powered=false") && desc.contains("cookstate=0") {
        return;
    }
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snap| snap.state == state && snap.incarnation == incarnation)
    else {
        return;
    };
    advance(world, pos, snapshot, *content, facing, powered);
}

fn advance(
    world: World<'_>,
    pos: Pos,
    snapshot: EntitySnapshot,
    content: Content,
    facing: Facing,
    powered: bool,
) {
    let Ok(mut data) = fastnbt::from_bytes::<Data>(&snapshot.nbt) else {
        return;
    };
    let Some(mut clock) = Clock::read(&data) else {
        return;
    };
    if clock.cooldown == 0 && powered {
        let Some(color) = rgb(world, pos, facing) else {
            return;
        };
        clock.cooldown = -COOKING;
        clock.left = WAVE;
        clock.color = color;
        clock.members.clear();
    }
    let mut spawn = false;
    let mut finish = false;
    if clock.cooldown < 0 {
        clock.cooldown += 1;
        if clock.cooldown % PERIOD == 0 && clock.left > 0 {
            clock.left -= 1;
            spawn = true;
        }
        if clock.cooldown == 0 {
            clock.cooldown = COOLING;
            finish = true;
        }
    }
    if clock.cooldown > 0 {
        clock.cooldown -= 1;
    }
    let phase = match clock.cooldown.cmp(&0) {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Greater => 2,
        std::cmp::Ordering::Equal => 0,
    };
    let Some(next) = content.state(&format!(
        "{OVEN}[cookstate={phase},facing={},powered={powered}]",
        facing.selector()
    )) else {
        return;
    };
    let Some(after) = clock.write(&mut data) else {
        return;
    };
    // One owner callback advances the paid/placed oven's count before publishing.
    // Refusal does not emit. A same-block state transition preserves the oven's native entity.
    if !world.compare_entity(pos, &snapshot, &after) {
        return;
    }
    if next != snapshot.state {
        world.compare_state(pos, snapshot.state, next);
    }
    if spawn && let Some(uuid) = publish(world, pos, facing, clock.color) {
        clock.members.push(uuid);
    }
    if finish {
        release_batch(world, pos, std::mem::take(&mut clock.members));
    }
    if (spawn || finish)
        && let Some(image) = world
            .entity_snapshot(pos)
            .filter(|live| live.incarnation == snapshot.incarnation)
        && let Some(metadata) = clock.write(&mut data)
    {
        world.compare_entity(pos, &image, &metadata);
    }
}

#[cfg(test)]
mod expiry_tests {
    use super::*;
    use fastnbt::IntArray;
    use std::collections::HashMap;

    const UUID: [u8; 16] = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4];

    fn stack(id: &str, count: i32, marker: i32) -> Value {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("marker".into(), Value::Int(marker))])),
                )])),
            ),
        ]))
    }

    fn record(remaining: i32, equipment: Option<HashMap<String, Value>>) -> Option<Data> {
        let saved = fastnbt::from_bytes(
            &fastnbt::to_bytes(&OvenMan {
                at: [1, 2, 3],
                team: 0xff0000,
                variant: 0,
                remaining,
            })
            .ok()?,
        )
        .ok()?;
        let mut root = Data::from([
            (
                "UUID".into(),
                Value::IntArray(IntArray::new(vec![1, 2, 3, 4])),
            ),
            ("Health".into(), Value::Float(10.)),
            ("DeathTime".into(), Value::Short(0)),
            (
                "data".into(),
                Value::Compound(HashMap::from([
                    (
                        "moddedmc".into(),
                        Value::Compound(HashMap::from([("mob".into(), Value::String(MAN.into()))])),
                    ),
                    (ACTOR.into(), Value::Compound(saved)),
                ])),
            ),
        ]);
        if let Some(equipment) = equipment {
            root.insert("equipment".into(), Value::Compound(equipment));
        }
        Some(root)
    }

    fn decode_outputs(raw: &[Vec<u8>]) -> Option<Vec<HashMap<String, Value>>> {
        raw.iter()
            .map(|stack| fastnbt::from_bytes(stack).ok())
            .collect()
    }

    #[test]
    fn exact_expired_oven_actor_plan_returns_saved_hands_only() {
        assert_eq!(check_expiry_plan(), Some(()));
    }

    fn check_expiry_plan() -> Option<()> {
        let main = stack("minecraft:iron_sword", 1, 11);
        let off = stack("minecraft:gold_ingot", 2, 12);
        let gear = HashMap::from([
            ("mainhand".into(), main.clone()),
            ("offhand".into(), off.clone()),
        ]);
        let root = record(0, Some(gear.clone()))?;
        let bytes = fastnbt::to_bytes(&root).ok()?;
        let actual = decode_outputs(&expiry_stacks(&bytes, UUID)?)?;
        assert_eq!(
            actual.into_iter().map(Value::Compound).collect::<Vec<_>>(),
            vec![main, off.clone()]
        );
        let only_off = record(0, Some(HashMap::from([("offhand".into(), off.clone())])))?;
        let actual = decode_outputs(&expiry_stacks(&fastnbt::to_bytes(&only_off).ok()?, UUID)?)?;
        assert_eq!(
            actual.into_iter().map(Value::Compound).collect::<Vec<_>>(),
            vec![off]
        );
        assert_eq!(
            expiry_stacks(&fastnbt::to_bytes(&record(0, None)?).ok()?, UUID),
            Some(vec![])
        );
        assert!(expiry_stacks(&bytes, [0; 16]).is_none());
        assert!(
            expiry_stacks(
                &fastnbt::to_bytes(&record(1, Some(gear.clone()))?).ok()?,
                UUID
            )
            .is_none()
        );
        let mut armor = gear.clone();
        armor.insert("head".into(), stack("minecraft:iron_helmet", 1, 13));
        assert!(expiry_stacks(&fastnbt::to_bytes(&record(0, Some(armor))?).ok()?, UUID).is_none());
        let malformed = HashMap::from([("offhand".into(), stack("minecraft:gold_ingot", 0, 14))]);
        assert!(
            expiry_stacks(&fastnbt::to_bytes(&record(0, Some(malformed))?).ok()?, UUID).is_none()
        );
        let mut mounted = root.clone();
        mounted.insert(
            "Passengers".into(),
            Value::List(vec![Value::Compound(HashMap::new())]),
        );
        assert!(expiry_stacks(&fastnbt::to_bytes(&mounted).ok()?, UUID).is_none());
        let mut dead = root;
        dead.insert("Health".into(), Value::Float(0.));
        assert!(expiry_stacks(&fastnbt::to_bytes(&dead).ok()?, UUID).is_none());
        let first = next_expiry_claim(&[0; 24], UUID)?;
        assert_eq!(first[..8], 1u64.to_be_bytes());
        assert_eq!(first[8..], UUID);
        assert!(next_expiry_claim(&first, UUID).is_none());
        let mut maximum = [0; 24];
        maximum[..8].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(next_expiry_claim(&maximum, UUID).is_none());
        assert!(next_expiry_claim(&[1, 2], UUID).is_none());
        Some(())
    }
}
