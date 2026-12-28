//! Paid block ignition and primed entity from Alex's Caves 2.0.2.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        BlockUpdate, ENTITY_ALIVE, ENTITY_SNEAKING, EntityBody, EntityChange, EntityView,
        SET_MOTION, SOUND_BLOCKS, SOUND_NEUTRAL, SeatPolicy, UPDATE_ALL, seat_rider,
    },
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{BlockUseResult, UseBlock, UseMob, UseResult},
    mobs::ProjectileImpact,
    native_entity::{self, Event, Phase},
    projectile_world::{self, DispenseBehaviour, NamedProjectiles, ProjectileFactory},
    stacks::{self, ItemDisplay},
    tags,
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:nuclear_bomb";
const DEFUSE_SOUND: &str = "alexscaves:nuclear_bomb_defuse";
const FLINT: &str = "minecraft:flint_and_steel";
const CHARGE: &str = "minecraft:fire_charge";
const SHEARS: &str = "minecraft:shears";
const FUSE: u16 = 300;
const RIDER: usize = 0;

static NAMED: OnceLock<NamedProjectiles> = OnceLock::new();
static BLOCK_STACK: OnceLock<Vec<u8>> = OnceLock::new();
static MODELS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
// Packet handling and ticking must not both claim the same primed block as
// the returned item or the explosion. No lock is acquired by removal events.
static LIVE_OUTCOME: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Primed {
    actor: String,
    elapsed: u16,
    // Initial parameters are consumed on first publication: neither is
    // written to the original actor's extra save data for subsequent loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    launch: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initial_elapsed: Option<u16>,
    // Only current observed ordinary dry self-movement; the legacy native
    // reset ordering differs from this server's base accumulator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dry_fall: Option<DryFall>,
    // A refused native publication must not consume the only paid actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_landing: Option<[f64; 3]>,
}

impl Primed {
    fn new() -> Self {
        Self {
            actor: ID.into(),
            elapsed: 0,
            launch: None,
            initial_elapsed: None,
            dry_fall: None,
            pending_landing: None,
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    fn read(actor: Entity<'_>) -> Option<Self> {
        let bytes = native_entity::require().ok()?.data(actor)?;
        let mut primed: Self = fastnbt::from_bytes(&bytes).ok()?;
        if primed.dry_fall.as_ref().is_some_and(|fall| !fall.valid()) {
            primed.dry_fall = None;
        }
        (primed.actor == ID
            && primed.elapsed <= FUSE
            && primed.pending_landing.is_none_or(finite_position))
        .then_some(primed)
    }
}

fn finite_position(position: [f64; 3]) -> bool {
    position.into_iter().all(f64::is_finite)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct DryFall {
    last: [f64; 3],
    last_motion: [f64; 3],
    distance: f32,
}

impl DryFall {
    fn at(position: [f64; 3], motion: [f64; 3]) -> Self {
        Self {
            last: position,
            last_motion: motion,
            distance: 0.,
        }
    }

    fn valid(&self) -> bool {
        finite_position(self.last)
            && finite_position(self.last_motion)
            && self.distance.is_finite()
            && self.distance >= 0.
    }
}

/// Minecraft 1.20.1 invokes the landing reset with the prior airborne fall;
/// it increments only on a *non-grounded* downward move. The release's
/// override tests >20 and does not call the base reset, so a nonterminal
/// ordinary contact retains its airborne distance. In 26.4.1 the
/// native mover includes the final clipped displacement, so do not read or
/// retroactively patch that accumulator. Unknown/external movement and
/// nonordinary paths invalidate this selected dry witness.
fn observe_dry_fall(
    tracked: &mut Option<DryFall>,
    before: [f64; 3],
    before_motion: [f64; 3],
    after: [f64; 3],
    grounded: bool,
    dry_path: bool,
    ordinary_support: bool,
) -> bool {
    if !dry_path
        || !finite_position(before)
        || !finite_position(after)
        || !finite_position(before_motion)
    {
        *tracked = None;
        return false;
    }
    let prior = tracked
        .take()
        .filter(|fall| fall.valid() && fall.last == before && fall.last_motion == before_motion);
    if grounded {
        if !ordinary_support {
            return false;
        }
        let distance = prior.map_or(0., |fall| fall.distance);
        if distance > 20. {
            return true;
        }
        // The release's override does not zero a nonterminal prior descent.
        // Record the actual post-damping motion before observing the next tick.
        *tracked = Some(DryFall {
            last: after,
            last_motion: before_motion,
            distance,
        });
        return false;
    }
    if let Some(mut fall) = prior {
        let y = after[1] - before[1];
        if y < 0. {
            fall.distance -= y as f32;
        }
        fall.last = after;
        *tracked = fall.valid().then_some(fall);
    }
    false
}

/// The conservative ordinary dry path is an entirely loaded swept body of
/// vanilla air, no unknown cell or registered fluid/obstruction. This is a
/// rare physical actor with a small native body, not a general terrain scan.
fn ordinary_air_path(world: World<'_>, before: EntityBody, after: EntityBody) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let air = [
        content.state("minecraft:air"),
        content.state("minecraft:cave_air"),
        content.state("minecraft:void_air"),
    ];
    if ![before.min, before.max, after.min, after.max]
        .into_iter()
        .all(finite_position)
        || !(0..3).all(|i| before.min[i] < before.max[i] && after.min[i] < after.max[i])
    {
        return false;
    }
    let min: [f64; 3] = std::array::from_fn(|i| before.min[i].min(after.min[i]));
    let max: [f64; 3] = std::array::from_fn(|i| before.max[i].max(after.max[i]));
    if !(0..3).all(|i| {
        min[i].is_finite()
            && max[i].is_finite()
            && min[i] < max[i]
            && min[i] > f64::from(i32::MIN)
            && max[i] < f64::from(i32::MAX)
    }) {
        return false;
    }
    let lo: [i32; 3] = min.map(|v| v.floor() as i32);
    let hi: [i32; 3] = max.map(|v| v.ceil() as i32 - 1);
    let dims: [i64; 3] = std::array::from_fn(|i| i64::from(hi[i]) - i64::from(lo[i]) + 1);
    if !dims.into_iter().all(|n| (1..=64).contains(&n)) || dims.into_iter().product::<i64>() > 64 {
        return false;
    }
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let pos = Pos { x, y, z };
                if !world
                    .block_state(pos)
                    .is_some_and(|state| air.contains(&Some(state)))
                    || world.with_fluid_id(pos, |id| id == "minecraft:empty") != Some(true)
                {
                    return false;
                }
            }
        }
    }
    true
}

// Restrict the selected release witness to known inert native masonry.
// A full voxel shape alone also admits specialized landing/bounce behavior.
fn inert_masonry(id: &str) -> bool {
    matches!(
        id,
        "minecraft:smooth_stone" | "minecraft:stone" | "minecraft:bedrock"
    )
}

fn full_cell_footprint(body: EntityBody, at: Pos, feet_y: f64) -> bool {
    finite_position(body.min)
        && finite_position(body.max)
        && (0..3).all(|i| body.min[i] < body.max[i])
        && body.min[1] == feet_y
        && feet_y == f64::from(at.y) + 1.
        && body.min[0] >= f64::from(at.x)
        && body.max[0] <= f64::from(at.x) + 1.
        && body.min[2] >= f64::from(at.z)
        && body.max[2] <= f64::from(at.z) + 1.
}

fn ordinary_full_support(world: World<'_>, view: EntityView, body: EntityBody) -> bool {
    if !finite_position(view.position) {
        return false;
    }
    let [x, y, z] = view.position;
    let at = Pos::from_coords([x, y - 0.5, z]);
    // No inferred partial/edge support, wet landing, or other full cube
    // with unknown/specialized support behavior. The selected real fixture
    // uses the ordinary smooth-stone fallback.
    full_cell_footprint(body, at, y)
        && world.block_state(at).and_then(crate::worldgen::block_id)
            .is_some_and(|name| inert_masonry(&name))
        && world.with_fluid_id(at, |id| id == "minecraft:empty") == Some(true)
        && world.collision_shape(at).is_some_and(|shape| {
            matches!(shape.as_slice(), [cube] if cube.min == [0.; 3] && cube.max == [1.; 3])
        })
}

struct Factory;
impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Primed::new().encode()
    }
}

struct Block;
impl ScheduledBlock for Block {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(queue_power);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(queue_power);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        // The native neighbor/placement callback already sampled actual power;
        // a short pulse doesn't have to stay high until this deferred mutation.
        prime(world, pos, state, None);
    }
}

fn queue_power(world: World<'_>, pos: Pos, _state: u32) {
    // Defer mutation out of the neighbor callback so it never re-enters itself.
    if world.has_neighbor_signal(pos)
        && let Ok(ticks) = block_ticks::require()
    {
        ticks.schedule(world, pos, 1);
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Signal)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::CollisionShape)?;
    content.require_extension(WorldExtension::FluidId)?;
    content.require_extension(WorldExtension::DescribeState)?;
    block_ticks::require()?.require_neighbor()?;
    projectile_world::require_named_actors()?;
    projectile_world::require()?;
    projectile_world::require_cells()?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::RidingQueries)?;
    let actors = native_entity::require()?;
    actors.require_seat_policies()?;
    actors.require_passenger_fall_policy()?;
    stacks::require()?;
    stacks::require_displays()?;
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    NAMED
        .set(projectile_world::require_named().map_err(unavailable)?)
        .map_err(|_| RegistrationError::DuplicateId)?;
    let bytes = fastnbt::to_bytes(&fastnbt::nbt!({"id": ID, "count": 1i32}))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    BLOCK_STACK
        .set(bytes)
        .map_err(|_| RegistrationError::DuplicateId)?;
    projectile_world::require_named_actors()
        .map_err(unavailable)?
        .register_physical::<Factory>(reg, ID, width, height)?;
    block_ticks::require()
        .map_err(unavailable)?
        .register::<Block>(reg, ID)?;
    projectile_world::require()
        .map_err(unavailable)?
        .register_dispense::<Dispenser>(reg, ID)
}

fn transition(world: World<'_>, pos: Pos, expected: u32, state: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position: pos,
            state,
            flags: UPDATE_ALL,
        },
        expected,
        None,
    )
}

pub(crate) fn prime(world: World<'_>, pos: Pos, state: u32, source: Option<i32>) -> bool {
    let Some(at) = primed_cell(world, pos, state, &Primed::new()) else {
        return false;
    };
    ignition_cues(world, at, source);
    true
}

/// The released block only changes on an actual permitted, burning projectile
/// contact. Fire on a bow's saved stack is not evidence of a live hot arrow.
pub(crate) fn projectile_hit(event: &ProjectileImpact<'_>) {
    let Some(pos) = event
        .block
        .filter(|_| !event.world_border && event.target.is_none())
    else {
        return;
    };
    let (Some(content), Some(state)) = (crate::CONTENT.get(), event.world.block_state(pos)) else {
        return;
    };
    if content.state(ID) != Some(state)
        || !projectile_world::require_cells()
            .ok()
            .and_then(|api| api.contact(event.world, event.projectile, pos))
            .is_some_and(|hit| hit.burning && hit.may_interact)
    {
        return;
    }
    let source = event.projectile.projectile_owner().filter(|&owner| {
        entities::require().ok().and_then(|api| {
            api.with_entity(event.world, owner, |entity| {
                entity.view().is_some_and(|view| {
                    view.kind
                        & (moddedmc_api::abi::ENTITY_LIVING | moddedmc_api::abi::ENTITY_PLAYER)
                        != 0
                })
            })
        }) == Some(true)
    });
    prime(event.world, pos, state, source);
}

fn ignition_cues(world: World<'_>, at: [f64; 3], source: Option<i32>) {
    if let Ok(audio) = effects::require() {
        audio.play_sound(
            world,
            at,
            "minecraft:entity.tnt.primed",
            SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    world.emit_game_event("minecraft:prime_fuse", at, source);
}

/// Tremorzilla's original beam creates the factory actor at the terminal
/// time, without the normal fuse cue. It explodes on its next loaded tick.
pub(crate) fn prime_from_beam(world: World<'_>, pos: Pos, state: u32) -> bool {
    let mut primed = Primed::new();
    primed.initial_elapsed = Some(FUSE);
    primed_cell(world, pos, state, &primed).is_some()
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn spawn_primed(world: World<'_>, at: [f64; 3], primed: &Primed) -> bool {
    let (Some(named), Some(uuid), Some(data)) = (
        NAMED.get(),
        crate::abyssal_waves::new_uuid(world),
        primed.encode(),
    ) else {
        return false;
    };
    named.spawn(world, ID, uuid, at, &data)
}

fn primed_cell(world: World<'_>, pos: Pos, state: u32, primed: &Primed) -> Option<[f64; 3]> {
    let content = crate::CONTENT.get()?;
    let air = content.state("minecraft:air")?;
    if content.state(ID) != Some(state) || !transition(world, pos, state, air) {
        return None;
    }
    let at = center(pos);
    if !spawn_primed(world, at, primed) {
        transition(world, pos, air, state);
        return None;
    }
    Some(at)
}

struct Dispenser;
impl DispenseBehaviour for Dispenser {
    fn dispense(world: World<'_>, pos: Pos, facing: u8, _: &[u8]) -> u8 {
        let offsets = [
            [0., -1., 0.],
            [0., 1., 0.],
            [0., 0., -1.],
            [0., 0., 1.],
            [-1., 0., 0.],
            [1., 0., 0.],
        ];
        let (Some(offset), Some(random)) =
            (offsets.get(usize::from(facing)), world.random_double())
        else {
            return 0;
        };
        let mut at = center(pos);
        for (coordinate, step) in at.iter_mut().zip(offset) {
            *coordinate += step;
        }
        // ACItemRegistry uses the position constructor here only. Block, redstone,
        // projectile and beam creation use the ordinary zero-motion factory.
        let mut primed = Primed::new();
        let angle = random * f64::from(std::f32::consts::TAU);
        let (sin, cos) = angle.sin_cos();
        primed.launch = Some([-sin * 0.02, f64::from(0.2_f32), -cos * 0.02]);
        if !spawn_primed(world, at, &primed) {
            return 0;
        }
        ignition_cues(world, at, None);
        1
    }
}

fn fields(raw: &[u8]) -> Option<HashMap<String, fastnbt::Value>> {
    fastnbt::from_bytes(raw).ok()
}

fn item_id(fields: &HashMap<String, fastnbt::Value>) -> &str {
    match fields.get("id") {
        Some(fastnbt::Value::String(item)) => item,
        _ => "",
    }
}

pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !ctx.with_item || crate::CONTENT.get()?.state(ID) != Some(ctx.state) {
        return None;
    }
    let (player, original) = (ctx.player?, ctx.stack.read()?);
    let item = fields(&original)?;
    let id = item_id(&item);
    if !matches!(id, FLINT | CHARGE) {
        return None;
    }
    if !ctx.block_use_allowed(false) {
        return Some(BlockUseResult::Fail);
    }
    if !ctx.creative {
        if id == FLINT {
            let Some(worn) = stacks::require()
                .ok()
                .and_then(|api| api.damage(&original, 1))
            else {
                return Some(BlockUseResult::Fail);
            };
            if !ctx.stack.write(&worn) {
                return Some(BlockUseResult::Fail);
            }
        } else {
            ctx.stack.shrink(1);
        }
    }
    if !prime(ctx.world, ctx.position, ctx.state, Some(player.id())) {
        if !ctx.creative {
            ctx.stack.write(&original);
        }
        return Some(BlockUseResult::Fail);
    }
    Some(BlockUseResult::Success)
}

pub(crate) fn is_primed(actor: Entity<'_>) -> bool {
    actor.flags() & ENTITY_ALIVE != 0 && Primed::read(actor).is_some()
}

pub(crate) fn defuse(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(actor), Some(player), Some(stack), Some(output)) =
        (ctx.mob, ctx.player, ctx.stack.read(), BLOCK_STACK.get())
    else {
        return UseResult::Pass;
    };
    let Some(item) = fields(&stack) else {
        return UseResult::Pass;
    };
    let id = item_id(&item);
    if !(id == SHEARS || tags::require().is_ok_and(|api| api.contains("item", "forge:shears", id)))
    {
        return UseResult::Pass;
    }
    let _outcome = LIVE_OUTCOME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !is_primed(actor) {
        return UseResult::Pass;
    }
    if Primed::read(actor).is_some_and(|data| data.pending_landing.is_some()) {
        return UseResult::Fail;
    }
    let (Some(at), Ok(ground)) = (actor.view(), stacks::require()) else {
        return UseResult::Fail;
    };
    if !ctx.creative {
        let Some(worn) = stacks::require().ok().and_then(|api| api.damage(&stack, 1)) else {
            return UseResult::Fail;
        };
        if !ctx.stack.write(&worn) {
            return UseResult::Fail;
        }
    }
    if ground
        .spawn(ctx.world, at.position, [0.; 3], output)
        .is_none()
    {
        if !ctx.creative {
            ctx.stack.write(&stack);
        }
        return UseResult::Fail;
    }
    if let Ok(fx) = effects::require() {
        fx.play_sound(ctx.world, at.position, DEFUSE_SOUND, SOUND_NEUTRAL, 1., 1.);
    }
    actor.discard();
    if id == SHEARS
        && let Ok(api) = moddedmc_api::mobs::require()
    {
        api.award_advancement(
            player,
            "alexscaves:alexscaves/defuse_nuclear_bomb",
            "interact",
        );
    }
    UseResult::Success
}

fn model(event: &Event<'_>, at: [f64; 3]) {
    let (Ok(displays), Some(stack)) = (stacks::require_displays(), BLOCK_STACK.get()) else {
        return;
    };
    let mut models = MODELS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let display = ItemDisplay {
        position: [at[0], at[1] + 0.49, at[2]],
        rotation: [0., 0., 0., 1.],
        scale: 0.98,
        context: 0,
        interpolation: 1,
    };
    if models
        .get(&event.actor.uuid)
        .is_some_and(|&id| displays.update(event.world, id, &display))
    {
        return;
    }
    if let Some(id) = displays.spawn_item(event.world, stack, &display) {
        models.insert(event.actor.uuid, id);
    }
}

fn seat_height(elapsed: u16) -> f64 {
    let time = f32::from(elapsed) / f32::from(FUSE);
    let wave = (f64::from(time * time) * std::f64::consts::PI).sin() as f32;
    let bounce = 1.0 + wave * 0.5 - time * 0.3;
    f64::from(bounce) - f64::from(0.2_f32)
}

fn place_seat(actor: native_entity::Actor<'_>, elapsed: u16) -> bool {
    actor.configure_seats(&[[0., seat_height(elapsed), 0.]], &[])
}

fn mount(event: &Event<'_>, elapsed: u16) -> bool {
    let _outcome = LIVE_OUTCOME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let actor = event.actor.entity;
    event
        .player
        .as_ref()
        .and_then(|player| {
            player.with_entity_context(|_, rider| {
                actor.flags() & ENTITY_ALIVE != 0
                    && Primed::read(actor).is_some_and(|data| data.pending_landing.is_none())
                    && rider.flags() & ENTITY_SNEAKING == 0
                    && rider.vehicle().is_none()
                    && actor.seat_occupant(RIDER).is_none()
                    && place_seat(event.actor, elapsed)
                    && event.actor.mount_seat(rider, RIDER, false)
            })
        })
        .unwrap_or(false)
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let actor = event.actor.entity;
    let Some(mut primed) = Primed::read(actor) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            // Both original extra-NBT methods are empty. Native position and
            // velocity survive, but the original tracked Time starts at zero.
            if !place_seat(event.actor, 0)
                || !event.actor.set_passenger_fall_damage(false)
                || !event.actor.set_seat_policies(&[SeatPolicy {
                    allowed: seat_rider::PLAYER | seat_rider::LIVING,
                    rotate: 0,
                    floor_search: false,
                    yaw_limit: 180.,
                }])
            {
                return false;
            }
            if let Some(motion) = primed.launch {
                actor.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..EntityChange::default()
                });
            }
            let mut live = Primed::new();
            live.elapsed = primed.initial_elapsed.unwrap_or(0).min(FUSE);
            live.pending_landing = primed.pending_landing;
            // A freshly published ordinary actor has no prior fall. A cold
            // airborne continuation is not reconstructed by this selected
            // route; a later true ordinary landing re-arms observation.
            if primed.elapsed == 0
                && live.elapsed == 0
                && primed.dry_fall.is_none()
                && live.pending_landing.is_none()
            {
                live.dry_fall = actor
                    .view()
                    .map(|view| DryFall::at(view.position, view.motion))
                    .filter(DryFall::valid);
            }
            if let Some(data) = live.encode() {
                event.actor.set_data(&data);
            }
        }
        Phase::Unloaded | Phase::Removed => {
            let id = MODELS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&event.actor.uuid);
            if let (Some(id), Ok(displays)) = (id, stacks::require_displays()) {
                displays.remove(event.world, id);
            }
        }
        Phase::Used => return mount(event, primed.elapsed),
        Phase::Tick => {
            let _outcome = LIVE_OUTCOME
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if actor.flags() & ENTITY_ALIVE == 0 {
                return true;
            }
            if let Some(at) = primed.pending_landing {
                if crate::nucleeper::blast::launch_bomb(event.world, at) {
                    actor.discard();
                }
                return true;
            }
            let before_body = actor.body();
            let Some(before) = actor.view() else {
                return true;
            };
            let mut motion = before.motion;
            motion[1] -= 0.04;
            actor.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
            actor.move_by(motion);
            let Some(after) = actor.view() else {
                return true;
            };
            let after_body = actor.body();
            let dry_path = before_body
                .zip(after_body)
                .is_some_and(|(a, b)| ordinary_air_path(event.world, a, b));
            let full_support = after.on_ground
                && after_body.is_some_and(|body| ordinary_full_support(event.world, after, body));
            if observe_dry_fall(
                &mut primed.dry_fall,
                before.position,
                before.motion,
                after.position,
                after.on_ground,
                dry_path,
                full_support,
            ) {
                // The release detonates inside the real landing reset, before
                // ordinary damping/fuse handling. Use the same one-shot
                // native publication as the existing fuse, under its lock.
                primed.pending_landing = Some(after.position);
                if let Some(data) = primed.encode()
                    && event.actor.set_data(&data)
                    && crate::nucleeper::blast::launch_bomb(event.world, after.position)
                {
                    actor.discard();
                }
                return true;
            }
            // The native mover may clip an axis or restitute against a block.
            // The release damps that resulting velocity, not the requested step.
            motion = after.motion.map(|v| v * 0.98);
            if after.on_ground {
                for (axis, factor) in motion.iter_mut().zip([0.7, -0.7, 0.7]) {
                    *axis *= factor;
                }
            }
            actor.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
            if let Some(fall) = &mut primed.dry_fall {
                if let Some(actual) = actor
                    .view()
                    .filter(|view| view.position == fall.last && finite_position(view.motion))
                {
                    fall.last_motion = actual.motion;
                } else {
                    primed.dry_fall = None;
                }
            }
            if primed.elapsed == FUSE {
                if crate::nucleeper::blast::launch_bomb(event.world, after.position) {
                    actor.discard();
                }
                return true;
            }
            if (i64::from(primed.elapsed) + i64::from(actor.id())).rem_euclid(10) == 0 {
                crate::nuclear_siren::remote_source(event.world, actor);
            }
            model(event, after.position);
            primed.elapsed += 1;
            if let Some(rider) = actor.seat_occupant(RIDER)
                && place_seat(event.actor, primed.elapsed)
                && let Ok(api) = entities::require()
            {
                api.with_entity(event.world, rider, |rider| rider.reset_fall_distance());
            }
            if let Some(data) = primed.encode() {
                event.actor.set_data(&data);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_support_is_not_just_any_full_native_cube() {
        for id in [
            "minecraft:smooth_stone",
            "minecraft:stone",
            "minecraft:bedrock",
        ] {
            assert!(inert_masonry(id));
        }
        for id in [
            "minecraft:slime_block",
            "minecraft:honey_block",
            "minecraft:magma_block",
            "minecraft:hay_block",
            "minecraft:unknown",
            "alexscaves:galena",
        ] {
            assert!(!inert_masonry(id));
        }
    }

    #[test]
    fn ordinary_support_covers_the_actual_whole_footprint() {
        let at = Pos { x: 0, y: 149, z: 0 };
        let body = EntityBody {
            min: [0.01, 150., 0.01],
            max: [0.99, 150.98, 0.99],
            input: [0.; 3],
        };
        assert!(full_cell_footprint(body, at, 150.));
        let mut edge = body;
        edge.min[0] = -0.001;
        assert!(!full_cell_footprint(edge, at, 150.));
        edge = body;
        edge.max[2] = 1.001;
        assert!(!full_cell_footprint(edge, at, 150.));
        edge = body;
        edge.min[0] = f64::NAN;
        assert!(!full_cell_footprint(edge, at, 150.));
        assert!(!full_cell_footprint(body, at, 149.9));
    }

    #[test]
    fn ordinary_dry_landing_excludes_contact_delta_and_unobserved_motion() {
        let p = |y| [0.5, y, 0.5];
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(25.),
            false,
            true,
            false
        ));
        assert_eq!(fall.unwrap().distance, 20.);
        // The release's final clipped contact displacement is not added.
        assert!(!observe_dry_fall(
            &mut fall,
            p(25.),
            [0.; 3],
            p(20.),
            true,
            true,
            true
        ));
        assert_eq!(fall.unwrap().distance, 20.);
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(24.75),
            false,
            true,
            false
        ));
        assert!(observe_dry_fall(
            &mut fall,
            p(24.75),
            [0.; 3],
            p(20.),
            true,
            true,
            true
        ));
        assert!(fall.is_none());
        // The terminal outcome is handed off to the existing publication path.
        // Two ordinary nonterminal descents do not lose their genuine distance.
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(33.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(33.),
            [0.; 3],
            p(32.),
            true,
            true,
            true
        ));
        assert_eq!(fall.unwrap().distance, 12.);
        assert!(!observe_dry_fall(
            &mut fall,
            p(32.),
            [0.; 3],
            p(43.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(43.),
            [0.; 3],
            p(34.),
            false,
            true,
            false
        ));
        assert!(observe_dry_fall(
            &mut fall,
            p(34.),
            [0.; 3],
            p(33.),
            true,
            true,
            true
        ));
        assert!(fall.is_none());
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(20.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(19.),
            [0.; 3],
            p(18.),
            true,
            true,
            true
        ));
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(20.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(20.),
            [0.2, 0., 0.],
            p(19.),
            true,
            true,
            true
        ));
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(20.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(20.),
            [0.; 3],
            p(19.),
            true,
            false,
            true
        ));
        let mut fall = Some(DryFall::at(p(45.), [0.; 3]));
        assert!(!observe_dry_fall(
            &mut fall,
            p(45.),
            [0.; 3],
            p(20.),
            false,
            true,
            false
        ));
        assert!(!observe_dry_fall(
            &mut fall,
            p(20.),
            [0.; 3],
            p(19.),
            true,
            true,
            false
        ));
        assert!(fall.is_none());
        assert!(!observe_dry_fall(
            &mut fall,
            p(19.),
            [0.; 3],
            p(18.),
            true,
            true,
            true
        ));
        assert_eq!(fall.unwrap().distance, 0.);
    }
}
