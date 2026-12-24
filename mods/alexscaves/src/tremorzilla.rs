//! Paid Waste Drum taming and owner access of the released Tremorzilla.

mod beam;
mod combat;
pub(crate) mod encounter;
mod riding;
mod tail;
mod terrain;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    content::{Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mobs::{self, Mobs, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:tremorzilla";
const DRUM: &str = "alexscaves:waste_drum";
const DATA: &str = "alexscaves:tremorzilla_tame";
const RESOLVE_FRAME: i32 = 34;
const CHEW_LENGTH: i32 = 35;
const MIN_ATTEMPTS: i32 = 4;

type Key = (&'static str, i32, [u8; 16]);

struct Chew {
    started: i32,
    tick: i64,
    feeder: Option<[u8; 16]>,
    last_feedback: i32,
}

static CHEWING: LazyLock<Mutex<HashMap<Key, Chew>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    let entities = entities::require()?;
    entities.require_opaque_data()?;
    for field in [
        EntitiesExtension::Movement,
        EntitiesExtension::CombatRandom,
        EntitiesExtension::RidingQueries,
        EntitiesExtension::CollisionBox,
    ] {
        entities.require_extension(field)?;
    }
    mobs::require_lifecycle()?;
    mobs::require()?.require_extension(MobsExtension::Advancements)?;
    moddedmc_api::effects::require()?.require_entity_sound()?;
    moddedmc_api::effects::require()?.require_particle_options()?;
    riding::require()?;
    combat::require()?;
    beam::require(content)?;
    interaction::require()?.require_extension(InteractionExtension::BlockUse)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(
            registry,
            ID,
            0,
            Some(crate::mob_catalog::tick),
            Some(crate::mob_catalog::travel),
        )?;
    combat::register(registry)?;
    beam::register(registry)
}

pub(crate) use riding::travel;

pub(crate) fn is_sounding_sirens(mob: Entity<'_>) -> bool {
    beam::is_sounding(mob)
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
}

pub(crate) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(api), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Fail;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Fail;
    }
    let item = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Held>(&bytes).ok());
    let kind = item.as_ref().map_or("", |item| item.id.as_str());
    let owner = api.pet_owner(mob);
    if owner.is_none() && kind == DRUM {
        return chew(ctx, mob, player, api);
    }
    if owner.is_some()
        && owner == api.uuid(player)
        && !ctx.sneaking
        && !crate::release_diets::matches_food(ID, kind, true)
    {
        return if mount(api, mob, player) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    crate::pet_commands::feed(ctx)
}

fn mount(api: Mobs, mob: Entity<'_>, player: Entity<'_>) -> bool {
    if api.age(mob).is_none_or(|age| age < 0)
        || player.vehicle().is_some()
        || !api.passengers(mob).is_empty()
    {
        return false;
    }
    let (Some(body), Some(view)) = (mob.body(), mob.view()) else {
        return false;
    };
    // The release places the rider at the top center of the actual body box.
    api.set_seat_offset(mob, 0, [0., body.max[1] - view.position[1], 0.])
        && player.start_riding(mob.id(), false)
}

fn location(world: World<'_>, mob: Entity<'_>, api: Mobs) -> Option<(Key, i64, i32)> {
    Some((
        (world.dimension_id()?, mob.id(), api.uuid(mob)?),
        world.game_time()?,
        mob.age()?,
    ))
}

fn chew(ctx: &mut UseMob<'_>, mob: Entity<'_>, player: Entity<'_>, api: Mobs) -> UseResult {
    let (Some((key, tick, age)), Some(feeder)) = (location(ctx.world, mob, api), api.uuid(player))
    else {
        return UseResult::Fail;
    };
    let mut all = CHEWING.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|&(world, _, _), chew| world != key.0 || tick.saturating_sub(chew.tick) < 80);
    if all
        .get(&key)
        .is_some_and(|chew| (0..CHEW_LENGTH).contains(&(age - chew.started)))
        || ctx.stack.count() == 0
    {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    all.insert(
        key,
        Chew {
            started: age,
            tick,
            feeder: Some(feeder),
            last_feedback: 0,
        },
    );
    drop(all);
    // Released animation begins at frame zero, after the real paid drum.
    crate::creature_food_feedback::tremorzilla_chew(ctx.world, mob, api);
    UseResult::Success
}

fn chewing(key: Key, mob: Entity<'_>) -> bool {
    let Some(age) = mob.age() else { return false };
    CHEWING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|chew| (0..CHEW_LENGTH).contains(&(age - chew.started)))
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(api) = mobs::require() else { return };
    let Some((key, tick, age)) = location(world, mob, api) else {
        return;
    };
    beam::tick(world, mob, key, tick);
    combat::tick(world, mob, key, tick);
    let (feeder, feedback) = {
        let mut all = CHEWING.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(chew) = all.get_mut(&key) else {
            return;
        };
        let frame = age - chew.started;
        if !(0..CHEW_LENGTH).contains(&frame) || mob.flags() & ENTITY_ALIVE == 0 {
            all.remove(&key);
            return;
        }
        chew.tick = tick;
        let feedback = frame > chew.last_feedback && frame <= 30 && frame.rem_euclid(6) == 0;
        if feedback {
            chew.last_feedback = frame;
        }
        (
            if frame == RESOLVE_FRAME {
                chew.feeder.take()
            } else {
                None
            },
            feedback,
        )
    };
    if feedback {
        crate::creature_food_feedback::tremorzilla_chew(world, mob, api);
    }
    let Some(feeder) = feeder else { return };
    if api.pet_owner(mob).is_some() {
        return;
    }
    let previous = mob
        .opaque_data(DATA)
        .as_deref()
        .and_then(|data| <[u8; 4]>::try_from(data).ok())
        .map_or(0, i32::from_le_bytes);
    let attempts = previous.max(0).saturating_add(1);
    if !mob.set_opaque_data(DATA, &attempts.to_le_bytes()) {
        return;
    }
    let tamed = attempts >= MIN_ATTEMPTS
        && mob.combat_random_int(3) == Some(0)
        && api.update_native_pet(mob, feeder, false);
    if tamed {
        api.make_persistent(mob);
        if let (Ok(entities), Some(player)) = (entities::require(), api.by_uuid(world, &feeder)) {
            entities.with_entity(world, player, |owner| {
                api.award_advancement(owner, "alexscaves:alexscaves/tame_tremorzilla", "killed");
            });
        }
    }
    api.tame_effect(world, mob, tamed);
}
