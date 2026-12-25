//! Driver, hull and controls for the Alex's Caves 2.0.2 Submarine.

mod hull;

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

use hull::Hull;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        CollisionBox, EntityChange, PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD, PLAYER_INPUT_LEFT,
        PLAYER_INPUT_RIGHT, RotatedBox, SET_YAW, SOUND_NEUTRAL, SeatPolicy, seat_rider,
    },
    content::World,
    effects::{self, Effects},
    entities::{self, ENTITY_SNEAKING, Entities, EntitiesExtension, Entity},
    fluid_world::{self, FluidContact, FluidGeometry},
    interaction::{self, InteractionExtension, UseItem, UseMob, UseResult},
    loaded_volume::{self, Contacts, LoadedVolume},
    mobs::{self, Mobs},
    native_entity::{
        self, Actor, ActorKind, ActorPlayerTransaction, Actors, Controls, Event, PayloadEdit,
        Phase, Spawn, StagedActorDebit,
    },
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, PlayerActions},
    player_transactions::SlotEdit,
    projectile_world::{self, NamedActors, ProjectileFactory, Summon},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

pub(crate) const ID: &str = "alexscaves:submarine";
const SURFACE: &str = "alexscaves:submarine_surface";
const DIVE: &str = "alexscaves:submarine_dive";
const LIGHTS: &str = "alexscaves:submarine_floodlights";
const WIDTH: f32 = 3.5;
const HEIGHT: f32 = 3.3;
const HELM: usize = 0;
const VERTICAL_INPUT_TICKS: u8 = 10;
const LIGHT_TOGGLE_TICKS: u8 = 5;
const SEAT: [f64; 3] = [0.0, -0.2, 0.8];
const DISMOUNTS: [[f64; 3]; 4] = [
    [2.0, 0.0, 0.0],
    [-2.0, 0.0, 0.0],
    [0.0, 0.0, 2.0],
    [0.0, 0.0, -2.0],
];

struct Api {
    actors: Actors,
    named: NamedActors,
    entities: Entities,
    mobs: Mobs,
    controls: Controls,
    debit: StagedActorDebit,
    tools: ItemStacks,
    tags: Tags,
    effects: Effects,
    maintenance: ActorPlayerTransaction,
    actions: PlayerActions,
    fluid: FluidContact,
    geometry: FluidGeometry,
    volume: LoadedVolume,
    contacts: Contacts,
}

static API: OnceLock<Api> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
static DRIVING: Mutex<BTreeMap<[u8; 16], Drive>> = Mutex::new(BTreeMap::new());
static MAINTENANCE: Mutex<BTreeMap<[u8; 16], Maintenance>> = Mutex::new(BTreeMap::new());

struct Maintenance {
    player: [u8; 16],
    slot: u32,
    expected_stack: Vec<u8>,
    next_stack: Vec<u8>,
    care: Care,
}

#[derive(Clone, Copy)]
enum Care {
    Wax,
    StripWax,
    Scrape,
    Repair,
}

impl Care {
    fn apply(self, hull: &mut Hull, actor: Entity<'_>) -> Option<&'static str> {
        let cue = match self {
            Self::StripWax if hull.waxed => {
                hull.oxidize_time = Some(hull::oxidation_interval(actor)?);
                hull.waxed = false;
                "minecraft:item.axe.wax_off"
            }
            Self::Scrape if !hull.waxed && hull.oxidation > 0 => {
                hull.oxidize_time = Some(hull::oxidation_interval(actor)?);
                hull.oxidation -= 1;
                "minecraft:item.axe.scrape"
            }
            Self::Wax if !hull.waxed => {
                hull.waxed = true;
                "minecraft:item.honeycomb.wax_on"
            }
            Self::Repair if hull.damage > 0 => {
                hull.damage -= 1;
                hull.damage_sustained = 0.;
                "alexscaves:submarine_repair"
            }
            _ => return None,
        };
        Some(cue)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Drive {
    acceleration: f32,
    up: u8,
    down: u8,
    floodlight_cooldown: u8,
    floodlight_input: Option<i32>,
    ink_blackout: bool,
    motion: [f64; 3],
}

struct HullFactory;

impl ProjectileFactory for HullFactory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID)
            .then(|| serde_json::to_vec(&Hull::new(None)).ok())
            .flatten()
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        if kind != ID {
            return None;
        }
        let mut hull = Hull::new(None);
        hull.oxidation = bounded_release_field(summon, "Oxidization", 3)?;
        hull.damage = bounded_release_field(summon, "DamageLevel", 4)?;
        hull.lights = bounded_release_field(summon, "LightsOn", 1)? != 0;
        hull.waxed = bounded_release_field(summon, "Waxed", 1)? != 0;
        if let Some(ticks) = summon.number("OxidizeTime") {
            if !ticks.is_finite() || ticks.fract() != 0. || !(0. ..=72_000.).contains(&ticks) {
                return None;
            }
            hull.oxidize_time = Some(ticks as u32);
        }
        if let Some(debt) = summon.number("DamageSustained") {
            if !debt.is_finite() || !(-1. ..10.).contains(&debt) {
                return None;
            }
            hull.damage_sustained = debt.trunc();
        }
        serde_json::to_vec(&hull).ok()
    }
}

fn bounded_release_field(summon: Summon<'_>, key: &str, max: u8) -> Option<u8> {
    let value = summon.number(key).unwrap_or_default();
    (value.fract() == 0.0 && (0.0..=f64::from(max)).contains(&value)).then_some(value as u8)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let actors = native_entity::require()?;
    actors.require_seats()?;
    actors.require_seat_policies()?;
    actors.require_damage_details()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::GlobalLookup)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    let interact = interaction::require()?;
    interact.require_extension(InteractionExtension::ImmediateItemUse)?;
    interact.require_extension(InteractionExtension::ActorUse)?;
    let tools = stacks::require()?;
    tools.require_damage()?;
    crate::submarine_visual::require()?;
    let _ = API.set(Api {
        actors,
        named: projectile_world::require_named_actors()?,
        entities,
        mobs: mobs::require()?,
        controls: native_entity::require_controls()?,
        debit: native_entity::require_staged_actor_debit()?,
        tools,
        tags: tags::require()?,
        effects: effects::require()?,
        maintenance: native_entity::require_actor_player_transaction()?,
        actions: player_actions::require()?,
        fluid: fluid_world::require_contact()?,
        geometry: fluid_world::require_geometry()?,
        volume: loaded_volume::require()?,
        contacts: loaded_volume::require_contacts()?,
    });
    Ok(())
}

pub(crate) fn register_kind(kind: ActorKind) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
    api.named
        .register_physical::<HullFactory>(registry, ID, WIDTH, HEIGHT)?;
    api.actors.on_damage(registry, |event| {
        crate::quarry::hurt(&event)
            .or_else(|| crate::gum_worm::hurt(&event))
            .unwrap_or_else(|| hull::hurt(event))
    })?;
    let interact = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    interact.on_use_actor(registry, |use_actor| {
        match crate::nuclear_bomb::defuse(use_actor) {
            UseResult::Pass => maintain(use_actor),
            handled => handled,
        }
    })?;
    crate::submarine_visual::register(registry)?;
    for (id, label, key, phases) in [
        (
            SURFACE,
            "Surface submarine",
            "key.keyboard.space",
            ACTION_PRESSED | ACTION_HELD,
        ),
        (
            DIVE,
            "Dive submarine",
            "key.keyboard.left.control",
            ACTION_PRESSED | ACTION_HELD,
        ),
        (
            LIGHTS,
            "Toggle submarine floodlights",
            "key.keyboard.g",
            ACTION_PRESSED,
        ),
    ] {
        api.actions.add(registry, id, label, key, phases, action)?;
    }
    Ok(())
}

fn hull_box(position: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let half = f64::from(WIDTH) * 0.5;
    let [x, y, z] = position;
    (
        [x - half, y, z - half],
        [x + half, y + f64::from(HEIGHT), z + half],
    )
}

pub(crate) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != ID {
        return UseResult::Pass;
    }
    let (Some(api), Some(kind), Some(player)) = (API.get(), KIND.get(), ctx.player) else {
        return UseResult::Fail;
    };
    let Some((position, yaw)) = deployment_hit(ctx.world, player) else {
        return UseResult::Pass;
    };
    let (min, max) = hull_box(position);
    // Vanilla checks the hull against terrain before it spends the stack.
    if !api
        .volume
        .inspect(ctx.world, min, max, &[])
        .is_some_and(|a| !a.blocked)
    {
        return UseResult::Fail;
    }
    let Some(uuid) = world_uuid(ctx.world) else {
        return UseResult::Fail;
    };
    let Ok(data) = serde_json::to_vec(&Hull::new(Some(yaw))) else {
        return UseResult::Fail;
    };
    if api.debit.spawn(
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
        sound(api, ctx.world, position, "alexscaves:submarine_place");
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn world_uuid(world: World<'_>) -> Option<[u8; 16]> {
    let mut bytes = [0; 16];
    for byte in &mut bytes {
        *byte = world.random_int(256)? as u8;
    }
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    Some(bytes)
}

pub(crate) fn from_assembly(world: World<'_>, position: [f64; 3], yaw: f32) -> bool {
    let (Some(api), Some(kind), Some(uuid), Ok(data)) = (
        API.get(),
        KIND.get(),
        world_uuid(world),
        serde_json::to_vec(&Hull::new(Some(yaw))),
    ) else {
        return false;
    };
    api.actors.spawn(
        &world,
        *kind,
        &Spawn {
            uuid,
            position,
            width: WIDTH,
            height: HEIGHT,
            physics: true,
            data: &data,
        },
    )
}

pub(crate) fn from_ruin(world: World<'_>, marker: Pos, damaged: bool) -> bool {
    let (Some(api), Some(kind)) = (API.get(), KIND.get()) else {
        return false;
    };
    let [x0, x1, x2, x3] = marker.x.to_be_bytes();
    let [y0, y1, y2, y3] = marker.y.to_be_bytes();
    let [z0, z1, z2, z3] = marker.z.to_be_bytes();
    // A marker is in the original Overworld ruin. Its assigned UUID lets the
    // next tick retire a marker if its live hull has already been published.
    let uuid = [
        0xa1, 0xc5, x0, x1, x2, x3, 0x80, y0, 0x80, y1, y2, y3, z0, z1, z2, z3,
    ];
    if api.entities.with_entity_uuid(world, uuid, |_, actor| {
        api.actors
            .data(actor)
            .is_some_and(|data| Hull::read(&data).is_some())
    }) == Some(true)
    {
        return true;
    }
    let Some(position) = ruin_position(api, world, marker) else {
        return false;
    };
    let Some(roll) = world.random_int(1 << 24) else {
        return false;
    };
    let mut hull = Hull::new(Some((roll as f32) * (360.0 / (1 << 24) as f32)));
    hull.damage = if damaged { 4 } else { 0 };
    hull.oxidation = if damaged { 3 } else { 2 };
    let Ok(data) = serde_json::to_vec(&hull) else {
        return false;
    };
    api.actors.spawn(
        &world,
        *kind,
        &Spawn {
            uuid,
            position,
            width: WIDTH,
            height: HEIGHT,
            physics: true,
            data: &data,
        },
    )
}

fn ruin_position(api: &Api, world: World<'_>, marker: Pos) -> Option<[f64; 3]> {
    let mut p = [
        f64::from(marker.x) + 0.5,
        f64::from(marker.y) + 0.5,
        f64::from(marker.z) + 0.5,
    ];
    loop {
        let (min, max) = hull_box(p);
        // The authored marker is cave air. Move upward one exact cell at a
        // time if the native hull's body can't occupy that height. Unloaded
        // chunks are not empty space, and the active marker retries later.
        if !api.volume.inspect(world, min, max, &[])?.blocked {
            let shape = RotatedBox {
                bounds: CollisionBox { min, max },
                yaw_degrees: 0.0,
            };
            if api.contacts.entities(world, shape, -1)?.is_empty() {
                return Some(p);
            }
        }
        p[1] += 1.0;
    }
}

fn sound(api: &Api, world: World<'_>, at: [f64; 3], id: &str) {
    let _ = api
        .effects
        .play_sound(world, at, id, SOUND_NEUTRAL, 1.0, 1.0);
}

fn debit_one(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stack: BTreeMap<String, fastnbt::Value> = fastnbt::from_bytes(bytes).ok()?;
    match stack.get_mut("count")? {
        fastnbt::Value::Int(1) => Some(Vec::new()),
        fastnbt::Value::Int(count) if *count > 1 => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

fn maintain(ctx: &mut UseMob<'_>) -> UseResult {
    if ctx.sneaking {
        return UseResult::Pass;
    }
    let (Some(api), Some(player), Some(actor)) = (API.get(), ctx.player, ctx.mob) else {
        return UseResult::Pass;
    };
    let Some(hull) = api.actors.data(actor).as_deref().and_then(Hull::read) else {
        return UseResult::Pass;
    };
    let slot = if ctx.main_hand {
        let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
            return UseResult::Fail;
        };
        slot
    } else {
        40
    };
    let Some(item) = player.player_inventory_item(slot) else {
        return UseResult::Pass;
    };
    let scraping = api.tags.contains("item", "minecraft:axes", &item);
    let care = if scraping && hull.waxed {
        Care::StripWax
    } else if scraping && hull.oxidation > 0 {
        Care::Scrape
    } else if item == "minecraft:honeycomb" && !hull.waxed {
        Care::Wax
    } else if item == "minecraft:copper_ingot" && hull.damage > 0 {
        Care::Repair
    } else {
        return UseResult::Pass;
    };
    let (Some(player), Some(actor), Some(expected_stack)) = (
        api.mobs.uuid(player),
        api.mobs.uuid(actor),
        ctx.stack.read(),
    ) else {
        return UseResult::Fail;
    };
    let next_stack = if ctx.creative {
        Some(expected_stack.clone())
    } else if scraping {
        api.tools.damage(&expected_stack, 1)
    } else {
        debit_one(&expected_stack)
    };
    let Some(next_stack) = next_stack else {
        return UseResult::Fail;
    };
    let mut pending = MAINTENANCE.lock().unwrap();
    if pending.contains_key(&actor) {
        return UseResult::Fail;
    }
    // Native item use already holds the staged hand. Settle outside it on Tick.
    pending.insert(
        actor,
        Maintenance {
            player,
            slot,
            expected_stack,
            next_stack,
            care,
        },
    );
    UseResult::Consume
}

fn settle_maintenance(api: &Api, world: World<'_>, actor: Actor<'_>) {
    let Some(edit) = MAINTENANCE.lock().unwrap().remove(&actor.uuid) else {
        return;
    };
    let Some(id) = api.mobs.by_uuid(world, &edit.player) else {
        return;
    };
    let Some(view) = actor.entity.view() else {
        return;
    };
    // A native actor tick may age the hull after the packet staged its hand.
    // Apply the admitted operation to the current actor image in the serialized
    // Tick callback, then compare those exact bytes together with the paid slot.
    let Some(expected_hull) = actor.data() else {
        return;
    };
    let Some(mut hull) = Hull::read(&expected_hull) else {
        return;
    };
    let (Some(cue), Ok(next_hull)) = (
        edit.care.apply(&mut hull, actor.entity),
        serde_json::to_vec(&hull),
    ) else {
        return;
    };
    let _ = api.entities.with_entity(world, id, |player| {
        if (edit.slot == 40 || player.player_selected_slot() == Some(edit.slot))
            && player.view().is_some_and(|player| {
                (0..3)
                    .map(|i| (player.position[i] - view.position[i]).powi(2))
                    .sum::<f64>()
                    <= 64.0
            })
            && api.maintenance.compare(
                world,
                actor.entity,
                actor.uuid,
                player,
                &[SlotEdit {
                    slot: edit.slot,
                    expected: &edit.expected_stack,
                    replacement: &edit.next_stack,
                }],
                PayloadEdit {
                    expected: &expected_hull,
                    replacement: &next_hull,
                },
            )
        {
            sound(api, world, view.position, cue);
        }
    });
}

/// The shared released five-block deployment outline, including any fluid.
pub(crate) fn deployment_hit(world: World<'_>, player: Entity<'_>) -> Option<([f64; 3], f32)> {
    let api = API.get()?;
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let step = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let end = std::array::from_fn(|i| eye[i] + step[i] * 5.0);
    let min = std::array::from_fn(|i| eye[i].min(end[i]) - 1.0);
    let max = std::array::from_fn(|i| eye[i].max(end[i]) + 1.0);
    if api
        .entities
        .entities_in(world, min, max, player.id())
        .into_iter()
        .any(|id| {
            api.entities.with_entity(world, id, |entity| {
                entity.is_pickable() == Some(true)
                    && entity.body().is_some_and(|body| {
                        (0..3).all(|i| eye[i] >= body.min[i] - 0.1 && eye[i] <= body.max[i] + 0.1)
                    })
            }) == Some(true)
        })
    {
        return None;
    }
    // The release clips block outlines and *any* fluid, not just sources.
    let vanilla = api.fluid.source_outline(world, eye, end)?;
    let mut best = vanilla.hit.then_some(vanilla.location.0);
    let low = Pos::from_coords(std::array::from_fn(|i| eye[i].min(end[i])));
    let high = Pos::from_coords(std::array::from_fn(|i| eye[i].max(end[i])));
    let distance = |hit: [f64; 3]| (0..3).map(|i| (hit[i] - eye[i]).powi(2)).sum::<f64>();
    let cutoff = distance(best.unwrap_or(end));
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                if let Some(hit) = api.geometry.clip(world, Pos { x, y, z }, eye, end)
                    && distance(hit) <= best.map_or(cutoff, distance)
                {
                    best = Some(hit);
                }
            }
        }
    }
    Some((best?, view.yaw))
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(api) = API.get() else { return false };
    let actor = event.actor;
    if matches!(event.phase, Phase::Unloaded | Phase::Removed) {
        crate::submarine_visual::unload(event.world, actor.uuid);
        let _ = MAINTENANCE.lock().unwrap().remove(&actor.uuid);
        return DRIVING.lock().unwrap().remove(&actor.uuid).is_some();
    }
    // Settle first, then load one current image. Reusing the state that
    // preceded the paid hand operation could overwrite its wax/repair.
    if event.phase == Phase::Tick {
        settle_maintenance(api, event.world, actor);
    }
    let Some(mut hull) = actor.data().as_deref().and_then(Hull::read) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            if !api.named.assign(actor.entity, ID) || !configure_helm(actor) {
                return false;
            }
            if let Some(yaw) = hull.initial_yaw.take() {
                let _ = actor.entity.change(&EntityChange {
                    mask: SET_YAW,
                    yaw,
                    ..Default::default()
                });
            }
            hull.on_load(actor.entity);
            serde_json::to_vec(&hull).is_ok_and(|data| actor.set_data(&data))
        }
        Phase::Used if hull.damage < 4 => event
            .player
            .as_ref()
            .and_then(|player| {
                player.with_entity_context(|_, rider| {
                    rider.flags() & ENTITY_SNEAKING == 0
                        && rider.vehicle().is_none()
                        && actor.entity.seat_occupant(HELM).is_none()
                        && actor.mount_seat(rider, HELM, false)
                })
            })
            .unwrap_or(false),
        Phase::Used => true,
        Phase::Tick => {
            let (light, blocked_by_ink) =
                DRIVING
                    .lock()
                    .unwrap()
                    .get_mut(&actor.uuid)
                    .map_or((false, false), |drive| {
                        let light = drive
                            .floodlight_input
                            .take()
                            .is_some_and(|rider| actor.entity.seat_occupant(HELM) == Some(rider));
                        (light, std::mem::take(&mut drive.ink_blackout))
                    });
            if light {
                hull.lights = !hull.lights;
            }
            if blocked_by_ink {
                hull.lights = false;
            }
            if (hull.age(actor.entity) || light || blocked_by_ink)
                && !serde_json::to_vec(&hull).is_ok_and(|data| actor.set_data(&data))
            {
                return false;
            }
            if light && let Some(view) = actor.entity.view() {
                let cue = if hull.lights {
                    "alexscaves:submarine_light_on"
                } else {
                    "alexscaves:submarine_light_off"
                };
                sound(api, event.world, view.position, cue);
            }
            tick(api, event.world, actor, &hull);
            if let Some(view) = actor.entity.view() {
                crate::submarine_visual::draw(
                    event.world,
                    actor.uuid,
                    view,
                    hull.oxidation,
                    hull.lights && actor.entity.seat_occupant(HELM).is_some(),
                );
            }
            true
        }
        _ => false,
    }
}

fn configure_helm(actor: Actor<'_>) -> bool {
    actor.configure_seats(&[SEAT], &DISMOUNTS)
        && actor.set_seat_policies(&[SeatPolicy {
            allowed: seat_rider::PLAYER,
            rotate: seat_rider::PLAYER,
            floor_search: false,
            yaw_limit: 105.0,
        }])
}

fn action(world: World<'_>, player: Entity<'_>, id: &str, phase: u8) {
    let Some(api) = API.get() else { return };
    let Some(vehicle) = player.vehicle() else {
        return;
    };
    let _ = api.entities.with_entity(world, vehicle, |actor| {
        if api.actors.passenger_seat(actor, player.id()) != Some(HELM) {
            return;
        }
        let Some(uuid) = api.mobs.uuid(actor) else {
            return;
        };
        let mut driving = DRIVING.lock().unwrap();
        let drive = driving.entry(uuid).or_default();
        match (id, phase) {
            (SURFACE, ACTION_PRESSED | ACTION_HELD) => drive.up = VERTICAL_INPUT_TICKS,
            (DIVE, ACTION_PRESSED | ACTION_HELD) => drive.down = VERTICAL_INPUT_TICKS,
            (LIGHTS, ACTION_PRESSED) if drive.floodlight_cooldown == 0 => {
                drive.floodlight_cooldown = LIGHT_TOGGLE_TICKS;
                drive.floodlight_input = Some(player.id());
            }
            _ => {}
        }
    });
}

fn tick(api: &Api, world: World<'_>, actor: Actor<'_>, hull: &Hull) {
    let Some(view) = actor.entity.view() else {
        return;
    };
    let (min, max) = hull_box(view.position);
    let Some(volume) = api.volume.inspect(world, min, max, &[]) else {
        return;
    };
    let water = volume.water_surface.map_or(0.0, |surface| surface - min[1]);
    let input = actor.entity.seat_occupant(HELM).and_then(|id| {
        api.entities
            .with_entity(world, id, |rider| api.controls.input(actor.entity, rider))
            .flatten()
    });
    let mut driving = DRIVING.lock().unwrap();
    let state = driving.entry(actor.uuid).or_default();
    let (yaw, delta) = state.advance(view.yaw, input, hull.damage, water);
    drop(driving);
    if yaw != view.yaw {
        let _ = actor.entity.change(&EntityChange {
            mask: SET_YAW,
            yaw,
            ..Default::default()
        });
    }
    actor.entity.move_by(delta);
    // Native terrain clips movement. Do not bank momentum along a blocked axis.
    if let Some(after) = actor.entity.view() {
        let mut driving = DRIVING.lock().unwrap();
        if let Some(state) = driving.get_mut(&actor.uuid) {
            for (axis, expected) in delta.into_iter().enumerate() {
                let actual = after.position[axis] - view.position[axis];
                if (actual - expected).abs() > 1e-6 {
                    state.motion[axis] = 0.0;
                }
            }
        }
    }
}

impl Drive {
    fn advance(&mut self, yaw: f32, input: Option<i32>, damage: u8, depth: f64) -> (f32, [f64; 3]) {
        let keys = input.unwrap_or_default();
        let get = |key| u8::from(keys & key != 0) as f32;
        let rotated = yaw + (get(PLAYER_INPUT_RIGHT) - get(PLAYER_INPUT_LEFT)) * 2.5;
        let thrust = if damage < 4 {
            self.acceleration.clamp(-0.25, 0.65) * 0.2
        } else {
            0.0
        };
        let yaw_rad = f64::from(yaw).to_radians();
        self.motion[0] -= f64::from(thrust) * yaw_rad.sin();
        self.motion[2] += f64::from(thrust) * yaw_rad.cos();
        if input.is_some() {
            if get(PLAYER_INPUT_FORWARD) > 0.0 {
                self.acceleration = (self.acceleration + 0.02).min(1.0);
            } else if get(PLAYER_INPUT_BACKWARD) > 0.0 {
                self.acceleration = (self.acceleration - 0.02).max(-0.5);
            }
        } else {
            self.acceleration -= self.acceleration.signum() * self.acceleration.abs().min(0.01);
            self.up = 0;
            self.down = 0;
        }
        if depth > 0.0 {
            if self.down > 0 || damage >= 4 {
                self.motion[1] -= 0.08;
            }
            if self.up > 0 && depth >= 1.5 && damage < 4 {
                self.motion[1] += 0.08;
            }
        } else {
            self.motion[1] -= 0.5;
        }
        self.up = self.up.saturating_sub(1);
        self.down = self.down.saturating_sub(1);
        self.floodlight_cooldown = self.floodlight_cooldown.saturating_sub(1);
        let delta = if depth > 0.0 {
            self.motion
        } else {
            self.motion.map(|axis| axis * 0.9)
        };
        let drag = if depth > 0.0 {
            [0.8; 3]
        } else {
            [0.1, 0.3, 0.1]
        };
        for (axis, drag) in drag.into_iter().enumerate() {
            self.motion[axis] *= drag;
        }
        (rotated, delta)
    }
}

pub(crate) fn is_helm_rider(world: World<'_>, rider: Entity<'_>) -> bool {
    ridden_hull(world, rider).is_some()
}

pub(crate) fn rider_lights(world: World<'_>, rider: Entity<'_>) -> bool {
    ridden_hull(world, rider).is_some_and(|hull| hull.lights)
}

/// A real projectile hit belongs to this hull. Its tick settles the
/// blackout against the current payload, so it cannot replace a paid repair.
pub(crate) fn ink_blackout(hull: Entity<'_>) -> Option<i32> {
    let api = API.get()?;
    // Native named actors still use the Interaction carrier's registry ID.
    // Read the same exact type/version-checked hull payload as its own helm.
    Hull::read(&api.actors.data(hull)?)?;
    let uuid = api.mobs.uuid(hull)?;
    DRIVING
        .lock()
        .unwrap()
        .entry(uuid)
        .or_default()
        .ink_blackout = true;
    hull.seat_occupant(HELM)
}

fn ridden_hull(world: World<'_>, rider: Entity<'_>) -> Option<Hull> {
    let api = API.get()?;
    let id = rider.vehicle()?;
    api.entities.with_entity(world, id, |actor| {
        if api.actors.passenger_seat(actor, rider.id()) != Some(HELM) {
            return None;
        }
        Hull::read(&api.actors.data(actor)?)
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_helm_has_delayed_thrust_reverse_limit_and_signed_turns() {
        let mut drive = Drive::default();
        let (yaw, first) =
            drive.advance(0.0, Some(PLAYER_INPUT_FORWARD | PLAYER_INPUT_LEFT), 0, 3.0);
        assert_eq!(yaw, -2.5);
        assert_eq!(first, [0.0; 3]);
        let (_, second) = drive.advance(yaw, Some(PLAYER_INPUT_FORWARD), 0, 3.0);
        assert!(second[0] > 0.0 && second[2] > 0.0);
        for _ in 0..100 {
            drive.advance(0.0, Some(PLAYER_INPUT_BACKWARD), 0, 3.0);
        }
        assert_eq!(drive.acceleration, -0.5);
        assert!(drive.motion[2] < 0.0);
        assert_eq!(drive.advance(0.0, Some(PLAYER_INPUT_RIGHT), 0, 3.0).0, 2.5);
    }

    #[test]
    fn release_vertical_lease_expires_and_ascent_stops_near_the_surface() {
        let mut drive = Drive {
            down: VERTICAL_INPUT_TICKS,
            ..Default::default()
        };
        for _ in 0..usize::from(VERTICAL_INPUT_TICKS) {
            assert!(drive.advance(0.0, Some(0), 0, 3.0).1[1] < 0.0);
        }
        assert_eq!(drive.down, 0);
        let mut drive = Drive {
            up: VERTICAL_INPUT_TICKS,
            ..Default::default()
        };
        assert_eq!(drive.advance(0.0, Some(0), 0, 1.49).1[1], 0.0);
        assert_eq!(drive.advance(0.0, Some(0), 0, 1.5).1[1], 0.08);
        drive.advance(0.0, None, 0, 1.5);
        assert_eq!(drive.up, 0);
    }

    #[test]
    fn hatch_maintenance_debits_one_without_losing_components() {
        let original = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:copper_ingot",
            "count": 2,
            "components": { "minecraft:custom_data": { "payment": "marked" } }
        }))
        .unwrap();
        let remaining = debit_one(&original).unwrap();
        let one: fastnbt::Value = fastnbt::from_bytes(&remaining).unwrap();
        assert_eq!(
            one,
            fastnbt::nbt!({
                "id": "minecraft:copper_ingot",
                "count": 1,
                "components": { "minecraft:custom_data": { "payment": "marked" } }
            })
        );
        assert!(debit_one(&remaining).unwrap().is_empty());
    }
}
