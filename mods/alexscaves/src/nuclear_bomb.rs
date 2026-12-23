//! Paid block ignition and primed entity from Alex's Caves 2.0.2.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        BlockUpdate, ENTITY_ALIVE, EntityChange, SET_MOTION, SOUND_BLOCKS, SOUND_NEUTRAL,
        UPDATE_ALL,
    },
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{BlockUseResult, UseBlock, UseMob, UseResult},
    native_entity::{self, Event, Phase},
    projectile_world::{self, NamedProjectiles, ProjectileFactory},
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
}

impl Primed {
    fn new() -> Self {
        Self {
            actor: ID.into(),
            elapsed: 0,
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    fn read(actor: Entity<'_>) -> Option<Self> {
        let bytes = native_entity::require().ok()?.data(actor)?;
        let primed: Self = fastnbt::from_bytes(&bytes).ok()?;
        (primed.actor == ID && primed.elapsed <= FUSE).then_some(primed)
    }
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
    block_ticks::require()?.require_neighbor()?;
    projectile_world::require_named_actors()?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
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
        .register::<Block>(reg, ID)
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
    let Some(at) = primed_cell(world, pos, state) else {
        return false;
    };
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
    true
}

/// The released beam creates the original primed actor directly, without
/// the separate ordinary Flint/Redstone ignition cue or game event.
pub(crate) fn prime_from_beam(world: World<'_>, pos: Pos, state: u32) -> bool {
    primed_cell(world, pos, state).is_some()
}

fn primed_cell(world: World<'_>, pos: Pos, state: u32) -> Option<[f64; 3]> {
    let (Some(content), Some(named), Some(uuid), Some(data)) = (
        crate::CONTENT.get(),
        NAMED.get(),
        crate::abyssal_waves::new_uuid(world),
        Primed::new().encode(),
    ) else {
        return None;
    };
    let air = content.state("minecraft:air")?;
    if content.state(ID) != Some(state) || !transition(world, pos, state, air) {
        return None;
    }
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    if !named.spawn(world, ID, uuid, at, &data) {
        transition(world, pos, air, state);
        return None;
    }
    Some(at)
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

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let actor = event.actor.entity;
    let Some(mut primed) = Primed::read(actor) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            // Both original extra-NBT methods are empty. Native position and
            // velocity survive, but the original tracked Time starts at zero.
            if let Some(data) = Primed::new().encode() {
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
        Phase::Used => return false,
        Phase::Tick => {
            let _outcome = LIVE_OUTCOME
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if actor.flags() & ENTITY_ALIVE == 0 {
                return true;
            }
            let Some(before) = actor.view() else {
                return true;
            };
            let mut motion = before.motion;
            motion[1] -= 0.04;
            actor.move_by(motion);
            let Some(after) = actor.view() else {
                return true;
            };
            motion = motion.map(|v| v * 0.98);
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
            if let Some(data) = primed.encode() {
                event.actor.set_data(&data);
            }
        }
    }
    true
}
