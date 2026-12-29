//! Create 6.0.10's SeatBlock and SeatEntity.
use std::sync::{LazyLock, OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CARRIER_SEAT, CARRIER_TAMEABLE_SEAT, CollisionBox, CollisionContext, ENTITY_PASSENGER},
    block_physics::{self, BlockPhysics, StateLanding},
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    entities::{ENTITY_LIVING, ENTITY_PLAYER, EntitiesExtension, Entity},
    interaction::{BlockUseResult, UseBlock},
    mobs::{self, MonsterCategory},
};

use crate::{CONTENT, ENTITIES, StateIds, TAGS};

const KEY: &str = "create:seat";
const TRAIN_KEY: &str = "create:train_seat";
const STATIONARY_KEY: &str = "moddedmc:stationary_seat";
const TRANSLATING_KEY: &str = "create:translating_seat";

const MAX_RIDER_BIAS: f64 = 0.125;

const DEFAULT_SEAT_HOSTILE_MOBS: bool = true;

struct LandingHost {
    physics: BlockPhysics,
    landing: StateLanding,
    monsters: MonsterCategory,
}

static LANDING: OnceLock<LandingHost> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::entities::require()?.require_extension(EntitiesExtension::SimulatedPlayer)?;
    let physics = block_physics::require()?;
    physics.require_land()?;
    physics.require_landing_bounce()?;
    let _ = LANDING.set(LandingHost {
        physics,
        landing: block_physics::require_state_landing()?,
        monsters: mobs::require_monster_category()?,
    });
    Ok(())
}

fn configured_hostile_seating(source: &str) -> Result<bool, toml::de::Error> {
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Server {
        logistics: Logistics,
    }

    #[derive(Default, serde::Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Logistics {
        seat_hostile_mobs: Option<bool>,
    }

    let settings = toml::from_str::<Server>(source)?;
    Ok(settings
        .logistics
        .seat_hostile_mobs
        .unwrap_or(DEFAULT_SEAT_HOSTILE_MOBS))
}

fn can_pick_up(mob: Entity<'_>) -> bool {
    static HOSTILE: LazyLock<bool> = LazyLock::new(|| {
        configured_hostile_seating(crate::server_settings::source()).unwrap_or_else(|error| {
            moddedmc_api::warn(&format!("Create: cannot parse seat settings: {error}"));
            DEFAULT_SEAT_HOSTILE_MOBS
        })
    });
    if crate::logistics_package_entity::is_seat_passenger(mob) {
        return !TAGS.get().is_some_and(|tags| {
            tags.contains("entity_type", "create:ignore_seat", "create:package")
        });
    }
    if !mob
        .view()
        .is_some_and(|view| view.kind & (ENTITY_PLAYER | ENTITY_LIVING) == ENTITY_LIVING)
    {
        return false;
    }
    let kind = mob.registry_id();
    if matches!(kind, "shulker" | "minecraft:shulker") {
        return false;
    }
    !TAGS
        .get()
        .is_some_and(|tags| tags.contains("entity_type", "create:ignore_seat", kind))
        && (*HOSTILE
            || LANDING
                .get()
                .is_some_and(|host| !host.monsters.contains(mob)))
}

#[derive(serde::Deserialize, serde::Serialize)]
struct TrainSeatTag {
    active: bool,
}

pub(crate) fn is_train_carrier(entity: Entity<'_>) -> bool {
    entity.data(TRAIN_KEY).is_some_and(|bytes| {
        fastnbt::from_bytes::<TrainSeatTag>(&bytes).is_ok_and(|tag| tag.active)
    })
}

#[derive(serde::Deserialize, serde::Serialize)]
struct FixedSeat {
    support_tag: String,
    #[serde(default)]
    rider_bias: f64,
    #[serde(default)]
    allow_actor_pickup: bool,
}

fn fixed_rider_bias(rider: Entity<'_>) -> f64 {
    if crate::logistics_package_entity::is_seat_passenger(rider) {
        return 0.09375;
    }
    match rider.registry_id() {
        "minecraft:cat" | "minecraft:parrot" => f64::from(1.0f32 / 12.0),
        "minecraft:wolf" => 0.0625,
        // The declared class is Skeleton, not AbstractSkeleton. The release
        // does include CaveSpider through its Spider superclass.
        "minecraft:skeleton" | "minecraft:spider" | "minecraft:cave_spider" => MAX_RIDER_BIAS,
        "minecraft:frog" => 0.09375,
        _ => 0.0,
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct TranslatingSeat {
    rider_bias: f64,
}

fn translating_bias(bytes: &[u8]) -> Option<f64> {
    let rule = fastnbt::from_bytes::<TranslatingSeat>(bytes).ok()?;
    (-MAX_RIDER_BIAS..=0.0)
        .contains(&rule.rider_bias)
        .then_some(rule.rider_bias)
}

fn carrier_bias(entity: Entity<'_>) -> f64 {
    entity
        .data(STATIONARY_KEY)
        .and_then(|bytes| fastnbt::from_bytes::<FixedSeat>(&bytes).ok())
        .filter(|rule| (0.0..=MAX_RIDER_BIAS).contains(&rule.rider_bias))
        .map(|rule| rule.rider_bias)
        .or_else(|| {
            entity
                .data(TRANSLATING_KEY)
                .and_then(|bytes| translating_bias(&bytes))
        })
        .unwrap_or(0.0)
}

/// Swap the two mutually exclusive support records in this same live callback.
/// Restore the exact old first record if clearing the prior mode is refused.
fn set_lifetime(entity: Entity<'_>, key: &str, value: &[u8], clear: &str) -> bool {
    let old = entity.data(key);
    if !entity.set_data(key, value) {
        return false;
    }
    if entity.data(clear).is_some() && !entity.set_data(clear, &[]) {
        entity.set_data(key, old.as_deref().unwrap_or_default());
        return false;
    }
    true
}

fn fixed_position(mut base: [f64; 3], bias: f64) -> [f64; 3] {
    base[1] += bias;
    base
}

fn set_fixed(entity: Entity<'_>, base: [f64; 3], bias: f64) -> bool {
    let translating = entity
        .data(TRANSLATING_KEY)
        .and_then(|bytes| translating_bias(&bytes))
        .is_some();
    let rule = FixedSeat {
        support_tag: "create:seats".into(),
        rider_bias: bias,
        allow_actor_pickup: true,
    };
    if !fastnbt::to_bytes(&rule)
        .is_ok_and(|tag| set_lifetime(entity, STATIONARY_KEY, &tag, TRANSLATING_KEY))
    {
        return false;
    }
    // A translating carrier finishes with the same restored fixed support and
    // passenger. Snap its tracked position and rider together instead of leaving
    // a relative movement baseline from the former moving carrier. Other seats
    // and an empty/unavailable snap retain the ordinary positioning path.
    let position = fixed_position(base, bias);
    if !translating || !entity.teleport_with_passengers(position, 0, |_| {}) {
        entity.set_position(position);
    }
    true
}

fn set_moving(entity: Entity<'_>, base: [f64; 3]) -> bool {
    if !set_lifetime(entity, STATIONARY_KEY, &[], TRANSLATING_KEY) {
        return false;
    }
    entity.set_position(base);
    true
}

fn current_rider_bias(world: World<'_>, seat: Entity<'_>) -> f64 {
    let Some(id) = mobs::require()
        .ok()
        .and_then(|mobs| mobs.passengers(seat).first().copied())
    else {
        return 0.0;
    };
    ENTITIES
        .get()
        .and_then(|entities| entities.with_entity(world, id, fixed_rider_bias))
        .unwrap_or(0.0)
}

pub(crate) fn mark_train_carrier(world: World<'_>, entity: Entity<'_>, active: bool) -> bool {
    if entity.type_id() != "item_display" || entity.data(KEY).is_none() {
        return false;
    }
    let Ok(tag) = fastnbt::to_bytes(&TrainSeatTag { active }) else {
        return false;
    };
    let Some(view) = entity.view() else {
        return false;
    };
    let base = fixed_position(view.position, -carrier_bias(entity));
    let before = entity.data(TRAIN_KEY);
    if !entity.set_data(TRAIN_KEY, &tag) {
        return false;
    }
    let set = if active {
        set_moving(entity, base)
    } else {
        set_fixed(entity, base, current_rider_bias(world, entity))
    };
    if !set {
        entity.set_data(TRAIN_KEY, before.as_deref().unwrap_or_default());
    }
    set
}
const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const IDS: [&str; 16] = [
    "create:white_seat",
    "create:orange_seat",
    "create:magenta_seat",
    "create:light_blue_seat",
    "create:yellow_seat",
    "create:lime_seat",
    "create:pink_seat",
    "create:gray_seat",
    "create:light_gray_seat",
    "create:cyan_seat",
    "create:purple_seat",
    "create:blue_seat",
    "create:brown_seat",
    "create:green_seat",
    "create:red_seat",
    "create:black_seat",
];
const RIDING_HEIGHT: f64 = 1.0 / 16.0;
const TAG: &[u8] = &[10, 0, 0, 0];
const OTHER_HEIGHT: i16 = 6;
const PLAYER_COLLISION: [CollisionBox; 1] = [seat_box(3)];

const fn seat_box(height: i16) -> CollisionBox {
    CollisionBox {
        min: [0.0; 3],
        max: [1.0, height as f64 / 16.0, 1.0],
    }
}

unsafe extern "C" fn move_collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends the entity context for the duration of the query.
    if !unsafe { context.as_ref() }.is_some_and(|query| query.is_player)
        || out.is_null()
        || capacity == 0
    {
        return usize::MAX;
    }
    // SAFETY: the host supplied at least one writable slot.
    unsafe { out.write(PLAYER_COLLISION[0]) };
    1
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = LANDING.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (index, color) in COLORS.into_iter().enumerate() {
        let name = color
            .split('_')
            .map(|part| {
                let mut text = part.to_owned();
                text[..1].make_ascii_uppercase();
                text
            })
            .collect::<Vec<_>>()
            .join(" ");
        let physical = format!("minecraft:{color}_wool");
        let model = format!("create:block/{color}_seat");
        let item_model = format!("create:item/{color}_seat");
        let states = ["waterlogged=false", "waterlogged=true"].map(|properties| State {
            properties,
            physical: &physical,
            model: &model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[ShapeBox {
                min: [0, 0, 0],
                max: [16, OTHER_HEIGHT, 16],
            }],
        });
        content.add_block(
            registry,
            &Block {
                id: IDS[index],
                display_name: &format!("{name} Seat"),
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        let id = IDS[index];
        for state in &states {
            let selector = format!("{id}[{}]", state.properties);
            // Selection is higher than either of the movement shapes in AllShapes.
            content.set_state_shapes(
                registry,
                &selector,
                &[seat_box(OTHER_HEIGHT)],
                &[seat_box(8)],
                Some(move_collision),
            )?;
            if content.client_player_collision_available() {
                content.set_client_player_collision(registry, &selector, &PLAYER_COLLISION)?;
            }
            // SeatBlock halves distance before the vanilla safe-fall threshold.
            let (distance, damage) = crate::release_block_landings::FALL;
            host.landing.set(registry, &selector, distance, damage)?;
        }
        let (living, nonliving) = crate::release_block_landings::REBOUND;
        host.physics
            .set_landing_bounce(registry, id, living, nonliving)?;
    }
    let blocks: Vec<_> = IDS
        .into_iter()
        .chain([crate::weighted_ejector::ID])
        .collect();
    host.physics
        .on_land(registry, &blocks, crate::on_content_landed)
}

pub fn placed_state(args: Placement<'_>, id: &str) -> Option<u32> {
    let wet = args.world.fluid_id(args.position)?.as_str() == "minecraft:water";
    CONTENT.get()?.state(&format!("{id}[waterlogged={wet}]"))
}

pub fn add_states(content: Content, ids: &mut StateIds) {
    for id in IDS {
        for properties in ["waterlogged=false", "waterlogged=true"] {
            ids.add(content, id, properties, None);
        }
    }
}

pub fn is_seat(id: &str) -> bool {
    IDS.contains(&id)
}

pub fn position(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + RIDING_HEIGHT,
        f64::from(pos.z) + 0.5,
    ]
}

pub fn carrier_at(world: World<'_>, position: [f64; 3], range: f64) -> Option<i32> {
    let entities = ENTITIES.get()?;
    entities
        .entities_matching(
            world,
            fixed_position(position.map(|n| n - range), -MAX_RIDER_BIAS),
            fixed_position(position.map(|n| n + range), MAX_RIDER_BIAS),
            -1,
            ENTITY_PASSENGER,
        )
        .into_iter()
        .find(|&id| {
            entities.with_entity(world, id, |entity| {
                entity.type_id() == "item_display"
                    && entity.data(KEY).is_some()
                    && entity.view().is_some_and(|view| {
                        let base = fixed_position(view.position, -carrier_bias(entity));
                        (0..3).all(|i| (base[i] - position[i]).abs() <= range)
                    })
            }) == Some(true)
        })
}

pub fn move_carrier(world: World<'_>, before: [f64; 3], after: [f64; 3]) {
    if before != after
        && let Some(id) = carrier_at(world, before, 0.1)
        && let Some(entities) = ENTITIES.get()
    {
        entities.with_entity(world, id, |entity| {
            let mut bias = carrier_bias(entity);
            if entity
                .data(TRANSLATING_KEY)
                .and_then(|bytes| translating_bias(&bytes))
                .is_some()
            {
                let current = -current_rider_bias(world, entity);
                if current != bias
                    && fastnbt::to_bytes(&TranslatingSeat {
                        rider_bias: current,
                    })
                    .is_ok_and(|tag| entity.set_data(TRANSLATING_KEY, &tag))
                {
                    bias = current;
                }
            }
            entity.set_position(fixed_position(after, bias));
        });
    }
}

/// Translate a captured ordinary seat with the released mounted contribution:
/// AbstractContraptionEntity subtracts SeatEntity's species offset in its local
/// seat vector, which is world Y for a piston without rotation. Keep this
/// separate from the stationary support rule and the ordinary rotating/train
/// routes; the existing carrier keeps its passenger and native attachment.
pub(crate) fn detach_translating_seat(world: World<'_>, base: [f64; 3]) {
    if let Some(id) = carrier_at(world, base, 0.1)
        && let Some(entities) = ENTITIES.get()
    {
        entities.with_entity(world, id, |entity| {
            if is_train_carrier(entity) {
                return;
            }
            let rider_bias = -current_rider_bias(world, entity);
            if fastnbt::to_bytes(&TranslatingSeat { rider_bias })
                .is_ok_and(|tag| set_lifetime(entity, TRANSLATING_KEY, &tag, STATIONARY_KEY))
            {
                entity.set_position(fixed_position(base, rider_bias));
            }
        });
    }
}

/// Ordinary linear/rotating contraptions move physical seat carriers rather
/// than retaining a train UUID. Only marked, non-train Create carriers cross
/// between the two lifetimes, and only after the associated block move commits.
pub(crate) fn set_contraption_seat(
    world: World<'_>,
    before: [f64; 3],
    placed_at: Option<[f64; 3]>,
) {
    if let Some(id) = carrier_at(world, before, 0.1)
        && let Some(entities) = ENTITIES.get()
    {
        entities.with_entity(world, id, |entity| {
            if !is_train_carrier(entity) {
                if let Some(base) = placed_at {
                    set_fixed(entity, base, current_rider_bias(world, entity));
                } else {
                    set_moving(entity, before);
                }
            }
        });
    }
}

fn passenger(world: World<'_>, position: [f64; 3], carrier: i32) -> Option<(i32, bool)> {
    let entities = ENTITIES.get()?;
    entities
        .entities_matching(
            world,
            position.map(|n| n - 2.0),
            position.map(|n| n + 2.0),
            carrier,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .find_map(|id| {
            entities
                .with_entity(world, id, |rider| {
                    (rider.vehicle() == Some(carrier)).then(|| {
                        (
                            id,
                            rider
                                .view()
                                .is_some_and(|view| view.kind & ENTITY_PLAYER != 0),
                        )
                    })
                })
                .flatten()
        })
}

/// Check the actual non-player rider, not a nearby prospective conductor.
/// Missing or partly restored entity relationships are not an empty berth.
pub(crate) fn observe_train_conductor(world: World<'_>, carrier: i32) -> Option<bool> {
    let entities = ENTITIES.get()?;
    let mobs = moddedmc_api::mobs::require().ok()?;
    let riders = entities.with_entity(world, carrier, |seat| {
        is_train_carrier(seat).then(|| mobs.passengers(seat))
    })??;
    let mut staffed = false;
    for id in riders {
        let conductor = entities.with_entity(world, id, |rider| {
            if rider.vehicle() != Some(carrier) {
                return None;
            }
            rider.view().map(|info| info.kind & ENTITY_PLAYER == 0)
        })??;
        staffed |= conductor;
    }
    Some(staffed)
}

/// Preserve the physical carrier of either a player or a mob during assembly.
pub(crate) fn mounted_carrier(world: World<'_>, pos: Pos) -> Option<[u8; 16]> {
    let entities = ENTITIES.get()?;
    let mobs = moddedmc_api::mobs::require().ok()?;
    let position = position(pos);
    let carrier = carrier_at(world, position, 0.1)?;
    passenger(world, position, carrier)?;
    entities.with_entity(world, carrier, |entity| {
        (!is_train_carrier(entity))
            .then(|| mobs.uuid(entity))
            .flatten()
    })?
}

/// AbstractContraptionEntity.handlePlayerInteraction after the display ray hit
/// the captured seat. Never replace another player or borrow a nearby carrier.
pub(crate) fn board_train(
    world: World<'_>,
    position: [f64; 3],
    player: i32,
    saved: Option<i32>,
    leashed_only: bool,
) -> Option<[u8; 16]> {
    let entities = ENTITIES.get()?;
    let mobs = moddedmc_api::mobs::require().ok()?;
    entities.with_entity(world, player, |player| {
        if !matches!(mobs.game_mode(player), Some(0..=2))
            || player.vehicle().is_some()
            || player
                .player_selected_slot()
                .and_then(|slot| player.player_inventory_item(slot))
                .as_deref()
                == Some(crate::WRENCH)
        {
            return None;
        }
        let rider = leashed_passenger(world, player);
        if leashed_only && rider.is_none() {
            return None;
        }
        if let Some(id) = saved {
            let uuid = entities.with_entity(world, id, |entity| {
                is_train_carrier(entity)
                    .then(|| mobs.uuid(entity))
                    .flatten()
            })??;
            if let Some((rider, is_player)) = passenger(world, position, id) {
                if is_player {
                    return None;
                }
                entities.with_entity(world, rider, |rider| rider.stop_riding());
            }
            let mounted = rider.map_or_else(
                || player.start_riding(id, true),
                |rider| {
                    entities.with_entity(world, rider, |mob| mob.start_riding(id, true))
                        == Some(true)
                },
            );
            return mounted.then_some(uuid);
        }
        let id = rider.map_or_else(
            || sit_down(world, position, player, false),
            |rider| {
                entities
                    .with_entity(world, rider, |mob| sit_down(world, position, mob, false))
                    .flatten()
            },
        )?;
        let uuid = entities
            .with_entity(world, id, |entity| {
                let uuid = mobs.uuid(entity)?;
                mark_train_carrier(world, entity, true).then_some(uuid)
            })
            .flatten();
        if uuid.is_none() {
            if let Some(rider) = rider {
                entities.with_entity(world, rider, |mob| mob.stop_riding());
            } else {
                player.stop_riding();
            }
            entities.with_entity(world, id, |entity| entity.discard());
        }
        uuid
    })?
}

pub(crate) fn occupied(world: World<'_>, pos: Pos) -> bool {
    let position = position(pos);
    carrier_at(world, position, 0.1)
        .is_some_and(|carrier| passenger(world, position, carrier).is_some())
}

/// The released stock keeper test checks the root vehicle, not merely a
/// nearby seat block. Follow mounted entities without accepting other carriers.
pub(crate) fn has_seat_root(world: World<'_>, rider: Entity<'_>) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    let mut vehicle = rider.vehicle();
    for _ in 0..32 {
        let Some(id) = vehicle else {
            return false;
        };
        let Some((parent, seat)) = entities.with_entity(world, id, |entity| {
            (
                entity.vehicle(),
                entity.type_id() == "item_display" && entity.data(KEY).is_some(),
            )
        }) else {
            return false;
        };
        if parent.is_none() {
            return seat;
        }
        vehicle = parent;
    }
    false
}

pub(crate) fn passenger_name(world: World<'_>, pos: Pos) -> Option<String> {
    let position = position(pos);
    let carrier = carrier_at(world, position, 0.1)?;
    let (id, _) = passenger(world, position, carrier)?;
    let names = moddedmc_api::mobs::require_lifecycle().ok()?;
    ENTITIES
        .get()?
        .with_entity(world, id, |rider| names.name(rider))
        .flatten()
}

fn sit_down(
    world: World<'_>,
    position: [f64; 3],
    rider: Entity<'_>,
    stationary: bool,
) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let position_bias = stationary.then(|| fixed_rider_bias(rider));
    let anchor = fixed_position(position, position_bias.unwrap_or(0.0));
    let carrier = entities
        .spawn_carrier(world, CARRIER_TAMEABLE_SEAT, anchor, KEY, TAG)
        .or_else(|| entities.spawn_carrier(world, CARRIER_SEAT, anchor, KEY, TAG))?;
    if ride(world, position, rider, carrier, true, position_bias) {
        return Some(carrier);
    }
    entities.with_entity(world, carrier, |seat| seat.discard());
    None
}

fn ride(
    world: World<'_>,
    base: [f64; 3],
    rider: Entity<'_>,
    carrier: i32,
    force: bool,
    fixed_bias: Option<f64>,
) -> bool {
    if !rider.start_riding(carrier, force) {
        return false;
    }
    if let Some(bias) = fixed_bias
        && ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, carrier, |seat| set_fixed(seat, base, bias))
        }) != Some(true)
    {
        rider.stop_riding();
        return false;
    }
    true
}

#[derive(serde::Deserialize)]
struct ItemId {
    id: String,
}

/// SeatBlock.getLeashed shares the same eligibility as a fallen mob.
/// Read the host's actual leash holder; proximity or merely holding a lead
/// does not authorize moving a mob.
pub(crate) fn leashed_passenger(world: World<'_>, player: Entity<'_>) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let mobs = moddedmc_api::mobs::require().ok()?;
    let body = player.body()?;
    entities
        .entities_matching(
            world,
            body.min.map(|n| n - 10.0),
            body.max.map(|n| n + 10.0),
            player.id(),
            0,
        )
        .into_iter()
        .find(|&id| {
            entities.with_entity(world, id, |mob| {
                can_pick_up(mob)
                    && mobs.health(mob).is_some_and(|(health, _)| health > 0.0)
                    && mobs.leash_holder(mob) == Some(player.id())
            }) == Some(true)
        })
}

pub fn use_item_on(context: &UseBlock<'_>, selector: &str) -> BlockUseResult {
    let Some(player) = context.player else {
        return BlockUseResult::Pass;
    };
    if context.sneaking || player.is_simulated_player() {
        return BlockUseResult::TryEmptyHand;
    }
    let item = context
        .stack
        .read()
        .as_deref()
        .and_then(|data| fastnbt::from_bytes::<ItemId>(data).ok());
    if context.with_item
        && item
            .as_ref()
            .is_some_and(|item| item.id == "create:display_link")
    {
        return BlockUseResult::Pass;
    }
    if let Some(item) = item
        && let Some(color) = item
            .id
            .strip_prefix("minecraft:")
            .and_then(|id| id.strip_suffix("_dye"))
        && let Some(index) = COLORS.iter().position(|&name| name == color)
        && let Some((block, props)) = selector.split_once('[')
        && IDS[index] != block
        && let Some(state) = CONTENT
            .get()
            .and_then(|content| content.state(&format!("{}[{props}", IDS[index])))
    {
        return if context.world.write(&[BlockUpdate {
            position: context.position,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    let world = context.world;
    let pos = position(context.position);
    if let Some(carrier) = carrier_at(world, pos, 0.1) {
        if let Some((rider, is_player)) = passenger(world, pos, carrier) {
            if is_player {
                return BlockUseResult::TryEmptyHand;
            }
            if let Some(entities) = ENTITIES.get() {
                entities.with_entity(world, rider, |rider| rider.stop_riding());
            }
        }
        return if ride(world, pos, player, carrier, false, Some(0.0)) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    let seated = leashed_passenger(world, player).map_or_else(
        || sit_down(world, pos, player, true).is_some(),
        |rider| {
            ENTITIES.get().is_some_and(|entities| {
                entities.with_entity(world, rider, |mob| {
                    sit_down(world, pos, mob, true).is_some()
                }) == Some(true)
            })
        },
    );
    if seated {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(crate) fn on_landed(
    world: World<'_>,
    pos: Pos,
    _state: u32,
    entity: Entity<'_>,
    _distance: f64,
) {
    if entity.vehicle().is_some()
        || !can_pick_up(entity)
        || !entity
            .view()
            .is_some_and(|view| view.position[1].floor() as i32 == pos.y)
    {
        return;
    }
    let position = position(pos);
    if let Some(carrier) = carrier_at(world, position, 0.1) {
        if passenger(world, position, carrier).is_none() {
            ride(
                world,
                position,
                entity,
                carrier,
                false,
                Some(fixed_rider_bias(entity)),
            );
        }
    } else {
        sit_down(world, position, entity, true);
    }
}

pub fn event(world: World<'_>, ids: &StateIds, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED {
        return;
    }
    let is_seat_state = |state| {
        ids.by_id
            .get(&state)
            .is_some_and(|entry| is_seat(entry.block))
    };
    if is_seat_state(event.previous)
        && !is_seat_state(event.state)
        && let Some(carrier) = carrier_at(world, position(event.position), 0.1)
        && let Some(entities) = ENTITIES.get()
    {
        entities.with_entity(world, carrier, |seat| {
            if !is_train_carrier(seat) {
                seat.discard();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{TranslatingSeat, configured_hostile_seating, translating_bias};

    #[test]
    fn translating_seat_retains_only_a_valid_signed_species_contribution() {
        for bias in [0.0, -0.0625, -0.09375, -0.125, -f64::from(1.0f32 / 12.0)] {
            let raw = fastnbt::to_bytes(&TranslatingSeat { rider_bias: bias }).unwrap();
            assert_eq!(translating_bias(&raw), Some(bias));
        }
        for bias in [0.0625, -0.12501, f64::NAN, f64::INFINITY] {
            let raw = fastnbt::to_bytes(&TranslatingSeat { rider_bias: bias }).unwrap();
            assert_eq!(translating_bias(&raw), None);
        }
        assert_eq!(translating_bias(&[]), None);
    }

    #[test]
    fn hostile_seat_setting_uses_the_release_section_and_default() {
        assert!(configured_hostile_seating("").unwrap());
        assert!(configured_hostile_seating("[trains]\nseatHostileMobs = false").unwrap());
        assert!(!configured_hostile_seating("[logistics]\nseatHostileMobs = false").unwrap());
        assert!(configured_hostile_seating("[logistics]\nseatHostileMobs = true").unwrap());
        assert!(configured_hostile_seating("[logistics]\nseatHostileMobs = 'false'").is_err());
    }
}
