//! Confection Oven 2.0.2: a powered, five-member batch with a loaded-tick cooldown.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, EntityChange},
    block_output,
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    equipment,
    mobs::{self, MobsExtension},
    saved_data::{self, Key},
    tags,
};

use crate::release_saved_fields::confection_oven::{
    COLOR_KEY, COOLDOWN_KEY, LEFT_KEY, SavedFields,
};

const OVEN: &str = "alexscaves:confection_oven";
pub(crate) const ID: &str = OVEN;
pub(crate) const MAN: &str = "alexscaves:gingerbread_man";
const ACTOR: &str = "alexscaves:confection_oven_spawn";
const RETIREMENT: &str = "confection_oven_retired_hands";
static RETIRED: OnceLock<Key> = OnceLock::new();
// Bounded transient queue; an unloaded or refused actor retains its own hands
// and requeues from the saved negative lifetime on a later live tick.
type PendingRetirements = BTreeSet<(&'static str, [u8; 16])>;
static EXPIRING: Mutex<PendingRetirements> = Mutex::new(BTreeSet::new());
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
    entities.require_extension(EntitiesExtension::RidingQueries)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_lifecycle()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    equipment::require()?.require_living_hands()?;
    block_output::require_archive_discard()?;
    saved_data::require()?;
    tags::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(registry, MAN, 0, Some(crate::mob_catalog::tick), None)?;
    mobs.on_death(registry, MAN, death)?;
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(registry, RETIREMENT)?;
    RETIRED.set(key).map_err(|_| RegistrationError::DuplicateId)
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

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct OvenMan {
    at: [i32; 3],
    team: i32,
    variant: i32,
    remaining: i32,
}

impl OvenMan {
    fn load(mob: Entity<'_>) -> Option<Self> {
        let stored: Self = fastnbt::from_bytes(&mob.data(ACTOR)?).ok()?;
        ((-1..=COOLING).contains(&stored.remaining)
            && (0..VARIANTS).contains(&stored.variant)
            && (0..=MAX_RGB).contains(&stored.team))
        .then_some(stored)
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|data| mob.set_data(ACTOR, &data))
    }
}

pub(crate) fn tick_man(world: World<'_>, mob: Entity<'_>) {
    let Some(mut data) = OvenMan::load(mob) else {
        return;
    };
    if data.remaining > 0 {
        data.remaining -= 1;
        data.save(mob);
        return;
    }
    let Ok(gear) = equipment::require() else {
        return;
    };
    // Preserve the original native empty-handed retirement. Test occupation
    // by the live item ID, not a possibly unencodable saved stack.
    if gear.living_held_item(mob, true).is_none()
        && gear.living_held_item(mob, false).is_none()
    {
        mob.discard();
        return;
    }
    // The release uses post-decrement < 0. The zero-to-negative boundary
    // is represented by the existing saved lifetime, not a second timer.
    if data.remaining == 0 {
        data.remaining = -1;
        if !data.save(mob) {
            return;
        }
    }
    let (Some(dimension), Some(uuid)) = (
        world.dimension_id(),
        mobs::require().ok().and_then(|api| api.uuid(mob)),
    ) else {
        return;
    };
    let mut pending = EXPIRING.lock().unwrap_or_else(PoisonError::into_inner);
    if pending.len() < 512 {
        pending.insert((dimension, uuid));
    }
}

pub(crate) fn oven_born(mob: Entity<'_>) -> bool {
    OvenMan::load(mob).is_some()
}

pub(crate) fn retirement_due(mob: Entity<'_>) -> bool {
    OvenMan::load(mob).is_some_and(|data| data.remaining <= 0)
}

// Each actual occupied hand must also expose its complete native saved
// stack. An unencodable, changed or unknown hand is not an empty hand.
fn held_hands(mob: Entity<'_>) -> Option<[Option<Vec<u8>>; 2]> {
    let gear = equipment::require().ok()?;
    let mut hands = [None, None];
    for (index, main) in [true, false].into_iter().enumerate() {
        match (
            gear.living_held_item(mob, main),
            gear.living_held_stack(mob, main),
        ) {
            (None, None) => {}
            (Some(id), Some(stack)) => {
                let saved: Data = fastnbt::from_bytes(&stack).ok()?;
                if !matches!(saved.get("id"), Some(Value::String(value)) if value == &id) {
                    return None;
                }
                hands[index] = Some(stack);
            }
            _ => return None,
        }
    }
    Some(hands)
}

// Pure saved-root planner. The host fences the actual live actor, compares
// its saved root and publishes all returned stacks in one durable decision.
// No extra equipment, mounted/passenger or malformed root is discarded here.
fn retirement_drops(
    record: &[u8],
    expected: &OvenMan,
    hands: &[Option<Vec<u8>>; 2],
) -> Option<Vec<Vec<u8>>> {
    let record: Data = fastnbt::from_bytes(record).ok()?;
    if expected.remaining != -1
        || record
            .get("Passengers")
            .is_some_and(|value| !matches!(value, Value::List(list) if list.is_empty()))
    {
        return None;
    }
    let Value::Compound(data) = record.get("data")? else {
        return None;
    };
    let Value::Compound(saved) = data.get(ACTOR)? else {
        return None;
    };
    let actual: OvenMan = fastnbt::from_bytes(&fastnbt::to_bytes(saved).ok()?).ok()?;
    if &actual != expected {
        return None;
    }
    let Value::Compound(equipment) = record.get("equipment")? else {
        return None;
    };
    if equipment
        .keys()
        .any(|slot| !matches!(slot.as_str(), "mainhand" | "offhand"))
    {
        return None;
    }
    let mut drops = Vec::new();
    for (slot, hand) in ["mainhand", "offhand"].into_iter().zip(hands) {
        match (equipment.get(slot), hand) {
            (None, None) => {}
            (Some(Value::Compound(stack)), Some(expected_stack)) => {
                let read: std::collections::HashMap<String, Value> =
                    fastnbt::from_bytes(expected_stack).ok()?;
                if &read != stack
                    || !matches!(stack.get("id"), Some(Value::String(id)) if id != "minecraft:air")
                    || !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
                {
                    return None;
                }
                drops.push(expected_stack.clone());
            }
            _ => return None,
        }
    }
    (!drops.is_empty()).then_some(drops)
}

// Serial world callback outside the actor mutation fence. The small claim
// record contains only the last admitted actual actor UUID; both stacks and
// root retirement belong to the existing durable native publication.
pub(crate) fn publish_expired(world: World<'_>) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let pending = {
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
    let (Ok(api), Ok(mobs), Ok(saved), Ok(discard), Some(&key)) = (
        entities::require(),
        mobs::require(),
        saved_data::require(),
        block_output::require_archive_discard(),
        RETIRED.get(),
    ) else {
        return;
    };
    for uuid in pending {
        if let Some(id) = mobs.by_uuid(world, &uuid) {
            api.with_entity(world, id, |mob| {
                let Some(oven) = OvenMan::load(mob) else {
                    return;
                };
                if mobs.kind(mob) != Some(MAN)
                    || mobs.uuid(mob) != Some(uuid)
                    || mob.flags() & abi::ENTITY_ALIVE == 0
                    || oven.remaining != -1
                {
                    return;
                }
                let Some(hands) = held_hands(mob) else {
                    return;
                };
                let before = saved.read(&world, key);
                if before.as_ref().is_some_and(|bytes| {
                    bytes.len() != uuid.len() || bytes.as_slice() == uuid.as_slice()
                }) {
                    return;
                }
                // Refusal retains the actual hands and negative lifetime;
                // the same live actor can retry without a second funded copy.
                let _ = discard.discard(world, mob, key, before.as_deref(), |record| {
                    Some((uuid.to_vec(), retirement_drops(record, &oven, &hands)?))
                });
            });
        }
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
mod retirement_tests {
    use super::*;
    use std::collections::HashMap;

    fn stack(id: &str, mark: i32) -> HashMap<String, Value> {
        HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("ReturnMark".into(), Value::Int(mark))])),
                )])),
            ),
        ])
    }

    fn record(state: &OvenMan, equipment: HashMap<String, Value>) -> Data {
        let actor = fastnbt::from_bytes(&fastnbt::to_bytes(state).unwrap()).unwrap();
        Data::from([
            (
                "data".into(),
                Value::Compound(HashMap::from([(ACTOR.into(), Value::Compound(actor))])),
            ),
            ("equipment".into(), Value::Compound(equipment)),
        ])
    }

    #[test]
    fn exact_two_hand_record_keeps_both_distinct_native_stack_images() {
        let state = OvenMan {
            at: [1, 150, 2],
            team: 0xff_0000,
            variant: 0,
            remaining: -1,
        };
        let main = stack("minecraft:wooden_sword", 41);
        let off = stack("minecraft:diamond", 42);
        let hands = [
            Some(fastnbt::to_bytes(&main).unwrap()),
            Some(fastnbt::to_bytes(&off).unwrap()),
        ];
        let equipment = HashMap::from([
            ("mainhand".into(), Value::Compound(main)),
            ("offhand".into(), Value::Compound(off)),
        ]);
        let image = record(&state, equipment.clone());
        assert_eq!(
            retirement_drops(&fastnbt::to_bytes(&image).unwrap(), &state, &hands),
            Some(hands.iter().flatten().cloned().collect())
        );

        let mut wrong = hands.clone();
        wrong.swap(0, 1);
        assert!(
            retirement_drops(&fastnbt::to_bytes(&image).unwrap(), &state, &wrong).is_none()
        );
        let old = OvenMan {
            at: state.at,
            team: state.team,
            variant: state.variant,
            remaining: 0,
        };
        assert!(
            retirement_drops(&fastnbt::to_bytes(&image).unwrap(), &old, &hands).is_none()
        );
        let mut extra = equipment;
        extra.insert(
            "head".into(),
            Value::Compound(stack("minecraft:leather_helmet", 43)),
        );
        let extra = record(&state, extra);
        assert!(
            retirement_drops(&fastnbt::to_bytes(&extra).unwrap(), &state, &hands).is_none()
        );
        let mut passenger = image;
        passenger.insert(
            "Passengers".into(),
            Value::List(vec![Value::Compound(HashMap::new())]),
        );
        assert!(
            retirement_drops(&fastnbt::to_bytes(&passenger).unwrap(), &state, &hands).is_none()
        );
    }

    #[test]
    fn ordinary_single_offhand_requires_the_same_exact_saved_stack() {
        let state = OvenMan {
            at: [1, 150, 2],
            team: 0,
            variant: 1,
            remaining: -1,
        };
        let off = stack("minecraft:iron_ingot", 44);
        let raw = fastnbt::to_bytes(&off).unwrap();
        let image = record(
            &state,
            HashMap::from([("offhand".into(), Value::Compound(off))]),
        );
        let before = [None, Some(raw.clone())];
        assert_eq!(
            retirement_drops(&fastnbt::to_bytes(&image).unwrap(), &state, &before),
            Some(vec![raw])
        );
        assert!(
            retirement_drops(&fastnbt::to_bytes(&image).unwrap(), &state, &[None, None]).is_none()
        );
    }
}
