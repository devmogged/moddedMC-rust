//! Confection Oven 2.0.2: a powered, five-member batch with a loaded-tick cooldown.
use std::collections::BTreeMap;

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, EntityChange},
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    equipment,
    inventory_menu::{self, MobCustodyData, MobHandsRelease},
    mobs::{self, MobsExtension},
    tags,
};

use crate::release_saved_fields::confection_oven::{
    COLOR_KEY, COOLDOWN_KEY, LEFT_KEY, SavedFields,
};

const OVEN: &str = "alexscaves:confection_oven";
pub(crate) const ID: &str = OVEN;
pub(crate) const MAN: &str = "alexscaves:gingerbread_man";
pub(crate) const ACTOR: &str = "alexscaves:confection_oven_spawn";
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
    entities.require_extension(EntitiesExtension::Damage)?;
    inventory_menu::require_managed_mob_custody()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_lifecycle()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    tags::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(registry, MAN, 0, Some(crate::mob_catalog::tick), None)?;
    mobs.on_death(registry, MAN, death)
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
    fn load(mob: Entity<'_>) -> Option<Self> {
        Self::decode(&mob.data(ACTOR)?)
    }

    fn decode(raw: &[u8]) -> Option<Self> {
        let stored: Self = fastnbt::from_bytes(raw).ok()?;
        ((-1..=COOLING).contains(&stored.remaining)
            && (0..VARIANTS).contains(&stored.variant)
            && (0..=MAX_RGB).contains(&stored.team))
        .then_some(stored)
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|data| mob.set_data(ACTOR, &data))
    }
}

pub(crate) enum DeliveryRole {
    Resident,
    Oven(Vec<u8>),
    Expired,
}

pub(crate) fn delivery_role(mob: Entity<'_>) -> Option<DeliveryRole> {
    let Some(raw) = mob.data(ACTOR) else {
        return Some(DeliveryRole::Resident);
    };
    let data = OvenMan::decode(&raw)?;
    Some(if data.remaining < 0 {
        DeliveryRole::Expired
    } else {
        DeliveryRole::Oven(raw)
    })
}

// Existing combat targeting continues to distinguish registered oven members.
pub(crate) fn oven_born(mob: Entity<'_>) -> bool {
    OvenMan::load(mob).is_some()
}

pub(crate) fn tick_man(world: World<'_>, mob: Entity<'_>) {
    let Some(mut data) = OvenMan::load(mob) else {
        return;
    };
    // The released post-decrement expires only after the previous zero tick.
    // At -1, stop our delivery work and settle on the next serial owner boundary.
    if data.remaining < 0 {
        crate::barrels::ginger::queue_expiry(world, mob);
    } else {
        data.remaining -= 1;
        if data.save(mob) && data.remaining < 0 {
            crate::barrels::ginger::queue_expiry(world, mob);
        }
    }
}

pub(crate) fn expire(world: World<'_>, mob: Entity<'_>) -> Option<()> {
    let raw = mob.data(ACTOR)?;
    if OvenMan::decode(&raw)?.remaining >= 0 || mob.flags() & abi::ENTITY_ALIVE == 0 {
        return None;
    }
    let uuid = mobs::require().ok()?.uuid(mob)?;
    let position = mob.view()?.position;
    let gear = equipment::require().ok()?;
    let main = gear.living_held_stack(mob, true).unwrap_or_default();
    let off = gear.living_held_stack(mob, false).unwrap_or_default();
    // Each exact selected hand is compared against both live native gear and
    // its saved root. A missing SDK image is not evidence of an empty native hand.
    if !inventory_menu::require_managed_mob_custody()
        .ok()?
        .release_hands(
            world,
            mob,
            MobHandsRelease {
                uuid,
                position,
                main: Some(&main),
                off: Some(&off),
                data: Some(MobCustodyData {
                    key: ACTOR,
                    expected: &raw,
                    replacement: &raw,
                }),
            },
        )
    {
        return None;
    }
    // Native generic kill remains an ordinary damage decision. No transaction
    // lock survives the payout; a veto or interruption retries only held gear.
    if mob.data(ACTOR).as_deref() == Some(raw.as_slice())
        && mobs::require().ok()?.uuid(mob)? == uuid
        && mob.view()?.position == position
        && mob.flags() & abi::ENTITY_ALIVE != 0
    {
        mob.hurt("minecraft:generic_kill", f32::MAX);
    }
    Some(())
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
mod tests {
    use super::*;

    #[test]
    fn oven_lifetime_retains_only_the_released_expired_boundary() -> Result<(), &'static str> {
        for remaining in [-2, -1, 0, COOLING, COOLING + 1] {
            let state = OvenMan {
                at: [1, 2, 3],
                team: 0,
                variant: 0,
                remaining,
            };
            let raw = fastnbt::to_bytes(&state).map_err(|_| "encode oven member")?;
            assert_eq!(
                OvenMan::decode(&raw).is_some(),
                (-1..=COOLING).contains(&remaining)
            );
        }
        Ok(())
    }
}
