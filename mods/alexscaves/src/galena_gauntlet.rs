//! A 2.0.2 Gauntlet controls the actual weapon brought in the opposite hand.
mod mining_progress;

use mining_progress::MiningProgress;
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, ENTITY_IS_PLAYER, EntitiesExtension, Entity},
    equipment,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs,
    native_entity::{self, ActorKind, Event, Phase, Spawn},
    player_transactions::{self, SlotEdit},
    projectile_world,
    stacks::{self, ItemDisplay, StacksExtension},
    tags,
};

use crate::abyssal_waves::{read_uuid, uuid_words};
use crate::dreadbow::nearest_projectile_target;
use crate::weapon_enchantments::Levels;

pub(crate) const ID: &str = "alexscaves:galena_gauntlet";
pub(crate) const WEAPON: &str = "alexscaves:magnetic_weapon";
const MAGNETIC: &str = "alexscaves:ferromagnetic_items";
const CRYSTALS: &str = "alexscaves:galena_gauntlet_crystallization_items";
const CRYSTALLIZATION: &str = "alexscaves:crystallization";
const HASTE: &str = "alexscaves:ferrous_haste";
const RANGE: &str = "alexscaves:field_extension";
const LONG_RANGE_KILL: &str = "alexscaves:kill_mob_with_galena_gauntlet";
const STOP_SOUND: &str = "alexscaves:galena_gauntlet_stop";
const USE: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
const REACH: f32 = 30.;
const DOCK: f64 = 1.4;
const RETURN_GRACE: u32 = 20;

type Compound = HashMap<String, Value>;
type OwnerKey = (&'static str, [u8; 16]);
type Pending = HashMap<OwnerKey, Launch>;
type Active = HashMap<OwnerKey, [u8; 16]>;
type Motion = HashMap<[u8; 16], Flight>;
static KIND: OnceLock<ActorKind> = OnceLock::new();
static STARTING: LazyLock<Mutex<Pending>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ACTIVE: LazyLock<Mutex<Active>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static FLIGHTS: LazyLock<Mutex<Motion>> = LazyLock::new(|| Mutex::new(HashMap::new()));

struct Launch {
    use_main: bool,
    gauntlet_slot: u32,
    weapon_slot: u32,
    gauntlet: Vec<u8>,
    weapon: Vec<u8>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Weapon {
    kind: String,
    owner: IntArray,
    stack: ByteArray,
}

#[derive(Default)]
struct Flight {
    velocity: [f64; 3],
    strike: f32,
    cooldown: u8,
    age: u32,
    mining: MiningProgress,
    display: Option<i32>,
}

enum Step {
    Keep,
    Shape,
    Remove,
}

impl Weapon {
    fn stack(&self) -> Vec<u8> {
        self.stack.iter().copied().map(i8::cast_unsigned).collect()
    }

    fn set_stack(&mut self, stack: Vec<u8>) {
        self.stack = ByteArray::new(stack.into_iter().map(u8::cast_signed).collect());
    }

    fn save(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ClipColliders)?;
    content.require_extension(WorldExtension::Random)?;
    let entity = entities::require()?;
    for extension in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::Movement,
        EntitiesExtension::Pickable,
        EntitiesExtension::CollisionBox,
    ] {
        entity.require_extension(extension)?;
    }
    native_entity::require()?.require_player_journaled_spawn()?;
    projectile_world::require_named_actors()?;
    player_transactions::require_actor_item_return()?;
    equipment::require()?.require_living_hands()?;
    equipment::require()?.require_player_stack_cooldown()?;
    effects::require()?.require_entity_sound()?;
    effects::require()?.require_block_hit_sound()?;
    moddedmc_api::block_break_progress::require()?;
    moddedmc_api::player_block_mining::require_actor_tool()?;
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    stacks.require_extension(StacksExtension::Component)?;
    tags::require()?;
    mobs::require()?.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    Ok(())
}

pub(crate) fn register_kind(
    registry: &mut Registry<'_>,
    kind: ActorKind,
) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)?;
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_criterion_trigger(registry, LONG_RANGE_KILL)
}

fn compound(bytes: &[u8]) -> Option<Compound> {
    fastnbt::from_bytes(bytes).ok()
}

fn ident(bytes: &[u8]) -> Option<String> {
    match compound(bytes)?.remove("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn enchant(bytes: &[u8], name: &str) -> i32 {
    let Some(Value::Compound(levels)) = stacks::require()
        .ok()
        .and_then(|api| api.component(bytes, "minecraft:enchantments"))
        .and_then(|bytes| compound(&bytes))
        .and_then(|mut root| root.remove("value"))
    else {
        return 0;
    };
    match levels.get(name) {
        Some(Value::Int(level)) => (*level).clamp(0, 8),
        _ => 0,
    }
}

fn allowed(gauntlet: &[u8], stack: &[u8]) -> bool {
    let (Some(item), Ok(tags)) = (ident(stack), tags::require()) else {
        return false;
    };
    let tag = if enchant(gauntlet, CRYSTALLIZATION) > 0 {
        CRYSTALS
    } else {
        MAGNETIC
    };
    tags.contains("item", tag, &item)
}

fn use_hand(owner: Entity<'_>) -> Option<bool> {
    let api = equipment::require().ok()?;
    let hand = api.living_use_state(owner)?.main_hand?;
    (owner.flags() & ENTITY_ALIVE != 0 && api.living_held_item(owner, hand).as_deref() == Some(ID))
        .then_some(hand)
}

fn prepare(ctx: &ItemUse<'_, ItemUseStagePhase>, player: Entity<'_>, item: Vec<u8>) -> Option<()> {
    let owner = mobs::require().ok()?.uuid(player)?;
    let key = (ctx.world.dimension_id()?, owner);
    if ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&key)
    {
        return None;
    }
    let weapon = ctx.other_hand.read()?;
    if !allowed(&item, &weapon) {
        return None;
    }
    let selected = player.player_selected_slot()?;
    let (gauntlet_slot, weapon_slot) = if ctx.main_hand {
        (selected, 40)
    } else {
        (40, selected)
    };
    STARTING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key)
        .or_insert(Launch {
            use_main: ctx.main_hand,
            gauntlet_slot,
            weapon_slot,
            gauntlet: item,
            weapon,
        });
    HAS_STARTING.store(true, std::sync::atomic::Ordering::Release);
    Some(())
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseControl {
    let (Some(player), Some(item)) = (ctx.player, ctx.stack.read()) else {
        return ItemUseControl::Stop;
    };
    match ctx.phase {
        ItemUseStagePhase::Start => {
            if !ctx
                .other_hand
                .read()
                .is_some_and(|stack| allowed(&item, &stack))
            {
                return ItemUseControl::Handled;
            }
            if !ctx.creative {
                let Some(worn) = stacks::require().ok().and_then(|api| api.damage(&item, 1)) else {
                    return ItemUseControl::Handled;
                };
                if !ctx.stack.write(&worn) || worn.is_empty() {
                    return ItemUseControl::Handled;
                }
            }
            ItemUseControl::Start(USE)
        }
        ItemUseStagePhase::Tick => {
            prepare(ctx, player, item);
            ItemUseControl::Handled
        }
        ItemUseStagePhase::Release => {
            if let (Ok(api), Some(slot)) = (
                equipment::require(),
                if ctx.main_hand {
                    player.player_selected_slot()
                } else {
                    Some(40)
                },
            ) {
                api.player_stack_cooldown(player, slot, Some(5));
            }
            if let Ok(api) = effects::require() {
                api.play_entity_sound(ctx.world, player.id(), STOP_SOUND, SOUND_PLAYERS, 1., 1.);
            }
            ItemUseControl::Handled
        }
        ItemUseStagePhase::Finish => ItemUseControl::Handled,
    }
}

fn deploy(world: World<'_>, key: OwnerKey, player: Entity<'_>, launch: Launch) -> Option<()> {
    let (Some(&kind), Ok(actors), Some(view)) =
        (KIND.get(), native_entity::require(), player.view())
    else {
        return None;
    };
    if use_hand(player) != Some(launch.use_main) || !allowed(&launch.gauntlet, &launch.weapon) {
        return None;
    }
    let selected = player.player_selected_slot()?;
    if (launch.use_main && selected != launch.gauntlet_slot)
        || (!launch.use_main && selected != launch.weapon_slot)
    {
        return None;
    }
    let [x, y, z] = view.position;
    let mut uuid = rand::random::<[u8; 16]>();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    let mut weapon = Weapon {
        kind: WEAPON.into(),
        owner: uuid_words(key.1),
        stack: ByteArray::new(Vec::new()),
    };
    weapon.set_stack(launch.weapon.clone());
    let data = weapon.save()?;
    let request = Spawn {
        uuid,
        position: [x, y + 1., z],
        width: 0.5,
        height: 0.5,
        physics: false,
        data: &data,
    };
    {
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        match active.entry(key) {
            std::collections::hash_map::Entry::Vacant(pass) => {
                pass.insert(uuid);
            }
            std::collections::hash_map::Entry::Occupied(_) => return None,
        }
    }
    let edits = [
        SlotEdit {
            slot: launch.gauntlet_slot,
            expected: &launch.gauntlet,
            replacement: &launch.gauntlet,
        },
        SlotEdit {
            slot: launch.weapon_slot,
            expected: &launch.weapon,
            replacement: &[],
        },
    ];
    if !actors.spawn_player_journaled(&world, kind, &request, player, &edits) {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        return None;
    }
    Some(())
}

static HAS_STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn tick(world: World<'_>) {
    if !HAS_STARTING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Ok(api), Ok(mobs)) =
        (world.dimension_id(), entities::require(), mobs::require())
    else {
        return;
    };
    let ready = {
        let mut pending = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<_> = pending
            .keys()
            .copied()
            .filter(|key| key.0 == dimension)
            .collect();
        let ready = keys
            .into_iter()
            .filter_map(|key| pending.remove(&key).map(|launch| (key, launch)))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            HAS_STARTING.store(false, std::sync::atomic::Ordering::Release);
        }
        ready
    };
    for (key, launch) in ready {
        if let Some(id) = mobs.by_uuid(world, &key.1) {
            api.with_entity(world, id, |player| deploy(world, key, player, launch));
        }
    }
}

fn heading(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [-sy * cp, -sp, cy * cp]
}

fn degrees(velocity: [f64; 3]) -> [f32; 2] {
    let [x, y, z] = velocity;
    [(x.atan2(z) as f32), (-y.atan2(x.hypot(z)) as f32)]
}

fn offset(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn len([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}

fn move_step(
    world: World<'_>,
    actor: Entity<'_>,
    from: [f64; 3],
    to: [f64; 3],
    speed: f32,
    flight: &mut Flight,
) {
    let line = offset(to, from);
    let scale = f64::from(speed) / len(line).max(1.);
    let accelerated: [f64; 3] = std::array::from_fn(|i| flight.velocity[i] + line[i] * scale);
    let next = std::array::from_fn(|i| from[i] + accelerated[i]);
    if world.block_state(Pos::from_coords(next)).is_some() {
        actor.set_position(next);
        flight.velocity =
            std::array::from_fn(|i| (flight.velocity[i] + line[i] * scale) * f64::from(0.9_f32));
    } else {
        flight.velocity = [0.; 3];
    }
}

fn visible(world: World<'_>, actor: Entity<'_>, flight: &mut Flight, at: [f64; 3], stack: &[u8]) {
    let Ok(api) = stacks::require_displays() else {
        return;
    };
    let [yaw, pitch] = degrees(flight.velocity);
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    let view = ItemDisplay {
        position: actor.view().map_or(at, |view| view.position),
        rotation: [sp * cy, cp * sy, -sp * sy, cp * cy],
        scale: 1.,
        context: 0,
        interpolation: 1,
    };
    if flight
        .display
        .is_some_and(|id| api.update(world, id, &view))
    {
        return;
    }
    flight.display = api.spawn_item(world, stack, &view);
}

fn attack_modifiers(stack: &[u8]) -> f32 {
    let Some(Value::List(entries)) = stacks::require()
        .ok()
        .and_then(|api| api.component(stack, "minecraft:attribute_modifiers"))
        .and_then(|bytes| compound(&bytes))
        .and_then(|mut root| root.remove("value"))
    else {
        return 0.;
    };
    entries.into_iter().filter_map(|value| {
        let Value::Compound(mut row) = value else { return None; };
        if row.remove("type") != Some(Value::String("minecraft:attack_damage".into()))
            || matches!(row.remove("slot"), Some(Value::String(slot)) if !matches!(slot.as_str(),"mainhand"|"hand"|"any"))
        { return None; }
        match row.remove("amount") {
            Some(Value::Double(amount)) => Some(amount as f32),
            Some(Value::Float(amount)) => Some(amount),
            _ => None,
        }
    }).sum()
}

// MagneticWeaponEntity uses the actual player-to-living-target float distance,
// not projectile travel distance or a rounded display value.
fn challenge_distance(owner: [f64; 3], target: [f64; 3]) -> bool {
    // Minecraft 1.20.1 Entity.distanceTo narrows each coordinate delta,
    // then squares/adds in f32. Mth.sqrt converts that sum to f64 for sqrt.
    let [x, y, z] = offset(owner, target).map(|delta| delta as f32);
    let distance = f64::from((x * x + y * y) + z * z).sqrt() as f32;
    distance.is_finite() && distance >= 19.5
}

fn strike(
    world: World<'_>,
    controller: Entity<'_>,
    victim: Entity<'_>,
    flight: &mut Flight,
    cargo: &mut Weapon,
    haste: bool,
) -> Step {
    let Ok(mobs) = mobs::require() else {
        return Step::Keep;
    };
    let stack = cargo.stack();
    if flight.strike < 1.0 {
        flight.strike += 0.35;
        return Step::Keep;
    }
    flight.cooldown = if haste {
        3
    } else {
        5 + world.random_int(5).unwrap_or(0) as u8
    };
    let Some(base) = controller.attribute_value("minecraft:attack_damage") else {
        return Step::Keep;
    };
    let mut damage = base as f32 + attack_modifiers(&stack);
    let mut fire_ticks = 0;
    let living_before = mobs.health(victim).is_some_and(|(health, _)| health > 0.);
    if living_before && let Some(decoded) = compound(&stack) {
        let levels = Levels::from_stack(&decoded);
        let sharpness = levels.level("minecraft:sharpness", u8::MAX);
        if sharpness > 0 {
            damage += 0.5 * (f32::from(sharpness) + 1.);
        }
        fire_ticks = u32::from(levels.level("minecraft:fire_aspect", u8::MAX)) * 80;
    }
    if !damage.is_finite() || damage <= 0. {
        return Step::Keep;
    }
    // The native tick setter does not consult equipped fire-immunity hooks or
    // protection-based duration. Use the proven unarmored living-target path
    // only; absent queries or an intrinsically immune target do not ignite.
    if fire_ticks > 0
        && victim.fire_immune() == Some(false)
        && equipment::require()
            .ok()
            .and_then(|api| api.living_armor(victim))
            .is_some_and(|armor| armor.iter().all(|id| id == "minecraft:air"))
    {
        let _ = mobs.set_on_fire(victim, fire_ticks);
    }
    if mobs.hurt_from(
        victim,
        controller,
        controller,
        "minecraft:player_attack",
        damage,
    ) != Some(true)
    {
        return Step::Keep;
    }
    // The ordinary accepted lethal hit has already settled. Observe the same
    // borrowed living target and actual player; no credit for a miss, a dead
    // preimage, an absent view, or another source's unrelated death.
    if living_before
        && controller.flags() & ENTITY_IS_PLAYER != 0
        && mobs.health(victim).is_some_and(|(health, _)| health == 0.)
        && controller
            .view()
            .zip(victim.view())
            .is_some_and(|(owner, target)| challenge_distance(owner.position, target.position))
    {
        let _ = mobs.fire_criterion_trigger(controller, LONG_RANGE_KILL, "{}");
    }
    if mobs.game_mode(controller) == Some(1) {
        return Step::Keep;
    }
    let Some(worn) = stacks::require().ok().and_then(|api| api.damage(&stack, 1)) else {
        return Step::Keep;
    };
    cargo.set_stack(worn);
    if cargo.stack.is_empty() {
        Step::Remove
    } else {
        Step::Shape
    }
}

fn control(
    world: World<'_>,
    owner: Entity<'_>,
    actor: Entity<'_>,
    flight: &mut Flight,
    cargo: &mut Weapon,
    gauntlet: &[u8],
    from: [f64; 3],
) -> Step {
    let (Some(view), Some(eye_height), Ok(api)) =
        (owner.view(), owner.eye_height(), entities::require())
    else {
        return Step::Keep;
    };
    let [x, y, z] = view.position;
    let eye = [x, y + eye_height, z];
    let aim = heading(view.yaw, view.pitch);
    let reach = REACH + 5. * enchant(gauntlet, RANGE).min(4) as f32;
    let end = std::array::from_fn(|i| eye[i] + aim[i] * f64::from(reach));
    let Some(hit) = world.clip_colliders(eye, end) else {
        flight.mining.clear(world);
        return Step::Keep;
    };
    let until = if hit.hit { hit.location.0 } else { end };
    let haste = enchant(gauntlet, HASTE) > 0;
    if flight.cooldown == 0
        && let Some((_, target)) =
            nearest_projectile_target(world, owner.id(), eye, until, 0.3, |target| {
                target.id() != actor.id() && target.is_pickable() == Some(true)
            })
        && let Some(step) = api
            .with_entity(world, target, |victim| {
                let view = victim.view()?;
                let body = victim.body()?;
                let width = body.max[0] - body.min[0];
                let [x, y, z] = view.position;
                move_step(
                    world,
                    actor,
                    from,
                    [x, y + (body.max[1] - body.min[1]) * 0.5, z],
                    0.2,
                    flight,
                );
                Some(if len(offset(from, view.position)) < width + 1.5 {
                    strike(world, owner, victim, flight, cargo, haste)
                } else {
                    Step::Keep
                })
            })
            .flatten()
    {
        flight.mining.clear(world);
        return step;
    }
    let idle = if hit.hit {
        until
    } else {
        std::array::from_fn(|i| eye[i] + aim[i] * f64::from(reach - 20.))
    };
    move_step(world, actor, from, idle, 0.1, flight);
    let center =
        [hit.block.x, hit.block.y, hit.block.z].map(|coordinate| f64::from(coordinate) + 0.5);
    if !hit.hit || len(offset(from, center)) >= 1.5 {
        flight.mining.clear(world);
        return Step::Keep;
    }
    let stack = cargo.stack();
    if let Some(worn) = flight
        .mining
        .mine(world, owner, actor, hit.block, &stack, haste)
    {
        cargo.set_stack(worn);
        return if cargo.stack.is_empty() {
            Step::Remove
        } else {
            Step::Shape
        };
    }
    if flight.mining.active() {
        let phase = f64::from(flight.age as f32 * 0.6);
        flight.strike = (phase.sin() * f64::from(1.2_f32) - f64::from(0.2_f32)).abs() as f32;
    }
    Step::Keep
}

fn return_item(
    event: &Event<'_>,
    recipient: Option<Entity<'_>>,
    cargo: &mut Weapon,
    expected: &[u8],
) -> Step {
    let Ok(api) = player_transactions::require_actor_item_return() else {
        return Step::Keep;
    };
    let stack = cargo.stack();
    if recipient.is_none() {
        return if api.retire_to_ground(
            event.world,
            event.actor.entity,
            &event.actor.uuid,
            expected,
            &[&stack],
        ) {
            Step::Remove
        } else {
            Step::Keep
        };
    }
    cargo.set_stack(Vec::new());
    if cargo.save().is_some_and(|replacement| {
        api.settle(
            event.world,
            event.actor.entity,
            &event.actor.uuid,
            recipient,
            &stack,
            moddedmc_api::native_entity::PayloadEdit {
                expected,
                replacement: &replacement,
            },
        )
    }) {
        return Step::Remove;
    }
    cargo.set_stack(stack);
    Step::Keep
}

fn settle(
    event: &Event<'_>,
    owner: Entity<'_>,
    from: [f64; 3],
    flight: &mut Flight,
    cargo: &mut Weapon,
    expected: &[u8],
) -> Step {
    if owner.flags() & ENTITY_ALIVE == 0 {
        return Step::Keep;
    }
    let Some(view) = owner.view() else {
        return Step::Keep;
    };
    let [x, y, z] = view.position;
    if len(offset(from, view.position)) < DOCK
        && matches!(
            return_item(event, Some(owner), cargo, expected),
            Step::Remove
        )
    {
        return Step::Remove;
    }
    move_step(
        event.world,
        event.actor.entity,
        from,
        [x, y + 1., z],
        0.1,
        flight,
    );
    Step::Keep
}

fn forget(world: World<'_>, key: OwnerKey, uuid: [u8; 16], mut flight: Flight) {
    flight.mining.clear(world);
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if active.get(&key) == Some(&uuid) {
        active.remove(&key);
    }
    drop(active);
    if let Some(display) = flight.display
        && let Ok(api) = stacks::require_displays()
    {
        api.remove(world, display);
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(saved) = event.actor.data() else {
        return false;
    };
    let Ok(mut cargo) = fastnbt::from_bytes::<Weapon>(&saved) else {
        return false;
    };
    if cargo.kind != WEAPON {
        return false;
    }
    let (Some(dimension), Some(owner)) = (event.world.dimension_id(), read_uuid(&cargo.owner))
    else {
        return false;
    };
    let world = event.world;
    let actor = event.actor.entity;
    let uuid = event.actor.uuid;
    let key = (dimension, owner);
    match event.phase {
        Phase::Loaded => {
            if let Ok(named) = projectile_world::require_named_actors() {
                named.assign(actor, WEAPON);
            }
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert(uuid);
        }
        Phase::Tick => {
            let mut flight = FLIGHTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid)
                .unwrap_or_default();
            flight.age = flight.age.wrapping_add(1);
            let step = if cargo.stack.is_empty() {
                Step::Remove
            } else if let (Ok(api), Ok(mobs), Some(from)) = (
                entities::require(),
                mobs::require(),
                actor.view().map(|v| v.position),
            ) {
                let step = mobs
                    .by_uuid(world, &owner)
                    .and_then(|id| {
                        api.with_entity(world, id, |player| {
                            flight.cooldown = flight.cooldown.saturating_sub(1);
                            if flight.cooldown == 0 {
                                flight.strike = (flight.strike - 0.1).max(0.);
                            }
                            let glove = use_hand(player).and_then(|main| {
                                equipment::require().ok()?.living_held_stack(player, main)
                            });
                            match glove {
                                Some(gauntlet) => control(
                                    world,
                                    player,
                                    actor,
                                    &mut flight,
                                    &mut cargo,
                                    &gauntlet,
                                    from,
                                ),
                                None => {
                                    flight.mining.clear(world);
                                    settle(event, player, from, &mut flight, &mut cargo, &saved)
                                }
                            }
                        })
                    })
                    .unwrap_or_else(|| {
                        flight.mining.clear(world);
                        // The released actor gives its controller a short startup grace.
                        // A loaded paid stack remains intact until its loose return commits.
                        if flight.age > RETURN_GRACE {
                            return_item(event, None, &mut cargo, &saved)
                        } else {
                            Step::Keep
                        }
                    });
                if !matches!(step, Step::Remove) {
                    visible(world, actor, &mut flight, from, &cargo.stack());
                }
                step
            } else {
                Step::Keep
            };
            if matches!(step, Step::Remove) {
                forget(world, key, uuid, flight);
                actor.discard();
            } else {
                if matches!(step, Step::Shape)
                    && let Some(after) = cargo.save()
                {
                    event.actor.set_data(&after);
                }
                FLIGHTS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(uuid, flight);
            }
        }
        Phase::Removed | Phase::Unloaded => {
            let flight = FLIGHTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid)
                .unwrap_or_default();
            forget(world, key, uuid, flight);
        }
        Phase::Used => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::challenge_distance;

    #[test]
    fn released_criterion_uses_the_inclusive_player_to_target_float_distance() {
        let owner = [0.; 3];
        assert!(!challenge_distance(owner, [19.49, 0., 0.]));
        assert!(challenge_distance(owner, [19.5, 0., 0.]));
        assert!(challenge_distance(owner, [0., 19.5, 0.]));
        // These two ordinary finite near-boundary vectors distinguish the
        // released per-delta f32 arithmetic from a final cast of f64 hypot.
        assert!(challenge_distance(
            owner,
            [-4.3099189268, -18.0568267898, -5.9687142261],
        ));
        assert!(!challenge_distance(
            owner,
            [5.9401779014, 18.0816220379, 4.2449038938],
        ));
        assert!(!challenge_distance(owner, [f64::NAN, 0., 0.]));
    }
}
