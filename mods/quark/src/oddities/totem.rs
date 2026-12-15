//! Quark's optional Totem of Holding. The saved archive owns every stack;
//! the native interaction actor and its display are only projections.
mod archive;
mod recovery;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::actors::fresh_id;
use archive::{Archive, Id, Totem};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, ItemDisplay},
    block_output::{self, ArchiveDiscard, ArchiveDrops},
    content::{Content, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    equipment::{self, Equipment},
    lifecycle::{self, Lifecycle},
    mobs::{self, MobIdentity, MobLookup, Mobs, MobsExtension},
    native_entity::{self, ActorKind, Actors, DamageEvent, Event, Phase, Spawn, SpawnSource},
    player_death::{self, Death, DeathInventories},
    player_transactions::{self, ArchiveTransfers, EquippedArchiveTransactions},
    resources,
    saved_data::{self, Key, SavedData},
    stacks::{self, Displays, ItemInterpolation, ItemStacks, StacksExtension},
};

#[derive(Clone, Copy)]
struct Settings {
    dark_souls: bool,
    enable_on_pk: bool,
    destroy_lost_items: bool,
    allow_anyone: bool,
    drop_all: bool,
}

impl Settings {
    fn read(config: Option<&serde_json::Value>) -> Self {
        Self {
            dark_souls: super::flag(config, "darkSoulsMode", true),
            enable_on_pk: super::flag(config, "enableOnPK", false),
            destroy_lost_items: super::flag(config, "destroyLostItems", false),
            allow_anyone: super::flag(config, "allowAnyoneToCollect", true),
            drop_all: super::flag(config, "dropAllItemsOnHit", false),
        }
    }
}

#[derive(Clone, Copy)]
struct Interfaces {
    settings: Settings,
    death: DeathInventories,
    saved: SavedData,
    actors: Actors,
    entities: Entities,
    mobs: Mobs,
    lookup: MobLookup,
    transfers: ArchiveTransfers,
    equipped: EquippedArchiveTransactions,
    equipment: Equipment,
    stacks: ItemStacks,
    drops: ArchiveDrops,
    discard: ArchiveDiscard,
    displays: Displays,
    interpolation: ItemInterpolation,
    effects: Effects,
    chat: Lifecycle,
}

#[derive(Clone, Copy)]
struct Runtime {
    host: Interfaces,
    key: Key,
    kind: ActorKind,
}

#[derive(Default)]
struct Projection {
    entity: i32,
    age: u32,
    dying: u32,
    body: Option<i32>,
}

#[derive(Clone, Copy)]
struct Hit {
    totem: Id,
    player: Id,
    entity: i32,
}

static INTERFACES: OnceLock<Interfaces> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// Death callbacks can arrive concurrently with another dimension's serial tick.
// Actor callbacks never take this lock: publication and discard can call them.
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());
type Projections = HashMap<(usize, Id), Projection>;
static LIVE: LazyLock<Mutex<Projections>> = LazyLock::new(Mutex::default);
static HAS_LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HITS: LazyLock<Mutex<HashMap<usize, Vec<Hit>>>> = LazyLock::new(Mutex::default);
static HAS_HITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let config = super::config("totem-of-holding.json");
    if !super::enabled(resources::require()?) || !super::flag(config.as_ref(), "enabled", true) {
        return Ok(());
    }
    for extension in [
        WorldExtension::Dimension,
        WorldExtension::DimensionMinimumY,
        WorldExtension::Random,
    ] {
        content.require_extension(extension)?;
    }
    let actors = native_entity::require()?;
    actors.require_damage_details()?;
    actors.require_journaled_spawn()?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Player,
        EntitiesExtension::Carriers,
    ] {
        entities.require_extension(extension)?;
    }
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let equipment = equipment::require()?;
    equipment.require_stack_slot()?;
    equipment.require_armor_change()?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Match)?;
    let _ = INTERFACES.set(Interfaces {
        settings: Settings::read(config.as_ref()),
        death: player_death::require_inventories()?,
        saved: saved_data::require()?,
        actors,
        entities,
        mobs,
        lookup: mobs::require_lookup()?,
        transfers: player_transactions::require_archive_transfers()?,
        equipped: player_transactions::require_equipped_archive_transactions()?,
        equipment,
        stacks,
        drops: block_output::require_archive_drops()?,
        discard: block_output::require_archive_discard()?,
        displays: stacks::require_displays()?,
        interpolation: stacks::require_item_interpolation()?,
        effects: effects::require()?,
        chat: lifecycle::require()?.require_components()?,
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(&host) = INTERFACES.get() else {
        return Ok(());
    };
    let key = host.saved.register(reg, "holding_totems")?;
    let kind = crate::actors::kind(reg, host.actors)?;
    host.actors.on_damage(reg, hit)?;
    host.death.on_drops(reg, capture)?;
    let _ = RUNTIME.set(Runtime { host, key, kind });
    Ok(())
}

fn read(runtime: Runtime, world: World<'_>) -> Option<(Option<Vec<u8>>, Archive)> {
    let bytes = runtime.host.transfers.read(world, runtime.key)?;
    let archive = match &bytes {
        Some(data) => Archive::decode(data)?,
        None => Archive::default(),
    };
    Some((bytes, archive))
}

fn capture(mut death: Death<'_>) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    if !archive::eligible(
        death.player_uuid,
        death.causing_player,
        runtime.host.settings.enable_on_pk,
    ) {
        return;
    }
    let (Some(dimension), Some(min_y)) = (death.world.dimension_id(), death.world.min_y()) else {
        return;
    };
    let _lock = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((_, mut archive)) = read(runtime, death.world) else {
        return;
    };
    if death.drops().len() == 0 {
        // No inventory is debited. Persist supersession independently of the
        // inventory claim hook, which intentionally rejects empty claims.
        if archive.latest.remove(&death.player_uuid).is_some()
            && let Some(bytes) = archive.encode()
        {
            runtime.host.saved.commit(&death.world, runtime.key, &bytes);
        }
        return;
    }
    if !death
        .drops()
        .all(|drop| runtime.host.stacks.info(drop.stack).is_some())
    {
        return;
    }
    let mut position = death.position;
    position[1] = (position[1] + 1.0).max(f64::from(min_y) + 3.0);
    let id = fresh_id();
    let worn = recovery::equipped_types(death.world, &death.player_uuid);
    // A kept or destroyed item with no matching drop needs no restore hint.
    let curios = death
        .drops()
        .filter_map(|drop| recovery::item_id(drop.stack))
        .filter(|kind| worn.contains(kind))
        .collect();
    let record = Totem {
        id,
        owner: death.player_uuid,
        dimension: dimension.into(),
        name: death.player.name().into(),
        position,
        published: false,
        curios,
        items: death.drops().map(|drop| drop.stack.to_vec()).collect(),
        overflow: Vec::new(),
    };
    if archive.capture(death.player_uuid, Some(record))
        && let Some(bytes) = archive.encode()
        && death.claim(runtime.key, &bytes)
    {
        moddedmc_api::info("quark: captured Totem of Holding death drops");
    }
}

pub(crate) fn actor_event(event: Event<'_>) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    let key = (event.world.id(), event.actor.uuid);
    match event.phase {
        Phase::Loaded => {
            LIVE.lock().unwrap_or_else(PoisonError::into_inner).insert(
                key,
                Projection {
                    entity: event.actor.entity.id(),
                    ..Projection::default()
                },
            );
            HAS_LIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Phase::Unloaded | Phase::Removed => {
            let removed = {
                let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
                let removed = live.remove(&key);
                HAS_LIVE.store(!live.is_empty(), std::sync::atomic::Ordering::Relaxed);
                removed
            };
            if let Some(body) = removed.and_then(|p| p.body) {
                runtime.host.displays.remove(event.world, body);
            }
        }
        Phase::Tick | Phase::Used => {}
    }
    false
}

fn hit(event: DamageEvent<'_>) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    // The release collects on a direct player punch, not a projectile,
    // explosion, fire, or other damage dealt by that player's proxy.
    if event.registry_key != Some("minecraft:player_attack") {
        return false;
    }
    let Some(player) = event
        .source
        .or(event.cause)
        .filter(|e| e.as_player().is_some())
    else {
        return false;
    };
    let (Some(totem), Some(uuid)) = (
        runtime.host.mobs.uuid(event.actor),
        runtime.host.mobs.uuid(player),
    ) else {
        return false;
    };
    if !LIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&(event.world.id(), totem))
    {
        return false;
    }
    HITS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(event.world.id())
        .or_default()
        .push(Hit {
            totem,
            player: uuid,
            entity: player.id(),
        });
    HAS_HITS.store(true, std::sync::atomic::Ordering::Relaxed);
    // The original actor receives no damage; the serial tick owns recovery.
    false
}

fn publish_pending(runtime: Runtime, world: World<'_>) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Some((_, archive)) = read(runtime, world) else {
        return;
    };
    for record in archive
        .records
        .into_iter()
        .filter(|r| r.dimension == dimension)
    {
        let pos = Pos {
            x: record.position[0].floor() as i32,
            y: record.position[1].floor() as i32,
            z: record.position[2].floor() as i32,
        };
        let mut state = [abi::UNLOADED_STATE];
        if !world.read(&[pos], &mut state) || state[0] == abi::UNLOADED_STATE {
            continue;
        }
        if runtime.host.mobs.by_uuid(world, &record.id).is_some() {
            continue;
        }
        // Never recreate a dormant saved actor. A missing published actor
        // (for example an interrupted external removal) can be repaired only
        // after an authoritative UUID lookup reports absence.
        if record.published && runtime.host.lookup.lookup(world, record.id) != MobIdentity::Absent {
            continue;
        }
        let Some((Some(_), mut current)) = read(runtime, world) else {
            continue;
        };
        let Some(current_record) = current.get_mut(record.id) else {
            continue;
        };
        if current_record.published {
            current_record.published = false;
            let Some(reset) = current.encode() else {
                continue;
            };
            if runtime.host.saved.commit(&world, runtime.key, &reset) != Some(true) {
                continue;
            }
        }
        let Some((Some(expected), mut current)) = read(runtime, world) else {
            continue;
        };
        let Some(current_record) = current.get_mut(record.id) else {
            continue;
        };
        current_record.published = true;
        let Some(replacement) = current.encode() else {
            continue;
        };
        runtime.host.actors.spawn_journaled(
            &world,
            runtime.kind,
            &Spawn {
                uuid: record.id,
                position: record.position,
                width: 0.5,
                height: 1.0,
                physics: false,
                data: &record.id,
            },
            SpawnSource::Archive {
                key: runtime.key,
                expected: &expected,
                replacement: &replacement,
            },
        );
    }
}

fn player_id(runtime: Runtime, world: World<'_>, uuid: Id) -> Option<i32> {
    let id = runtime.host.mobs.by_uuid(world, &uuid)?;
    runtime
        .host
        .entities
        .with_entity(world, id, |e| e.as_player().is_some())
        .filter(|yes| *yes)
        .map(|_| id)
}

fn collect(runtime: Runtime, world: World<'_>, hit: Hit) {
    let Some(actor_id) = runtime.host.mobs.by_uuid(world, &hit.totem) else {
        return;
    };
    let Some((_, archive)) = read(runtime, world) else {
        return;
    };
    let Some(record) = archive
        .get(hit.totem)
        .filter(|r| world.dimension_id() == Some(r.dimension.as_str()))
    else {
        return;
    };
    // Expired totems retire before admitting a hit while the owner is here.
    if runtime.host.settings.dark_souls
        && archive.superseded(hit.totem)
        && player_id(runtime, world, record.owner).is_some()
    {
        return;
    }
    let roll = world
        .random_int(4)
        .unwrap_or_else(|| rand::random_range(0..4)) as u8;
    let count = archive::hit_count(record.items.len(), runtime.host.settings.drop_all, roll);
    let released = runtime
        .host
        .entities
        .with_entity(world, hit.entity, |player| {
            if runtime.host.mobs.uuid(player) != Some(hit.player) || player.as_player().is_none() {
                return 0;
            }
            let mode = runtime.host.mobs.game_mode(player);
            if mode == Some(3)
                || (!runtime.host.settings.allow_anyone
                    && record.owner != hit.player
                    && mode != Some(1))
            {
                return 0;
            }
            // The engine validated the attack at input time; the target must still
            // be the same live actor at settlement time.
            if runtime.host.mobs.by_uuid(world, &hit.totem) != Some(actor_id) {
                return 0;
            }
            (0..count)
                .take_while(|_| recovery::withdraw(runtime, world, player, hit.totem))
                .count()
        })
        .unwrap_or(0);
    if released > 0 {
        let mut position = record.position;
        position[1] += 0.5;
        runtime.host.effects.particles(
            world,
            "minecraft:damage_indicator",
            position,
            [0.1, 0.5, 0.1],
            0.0,
            released as u32,
        );
        runtime.host.effects.particles(
            world,
            "minecraft:enchanted_hit",
            position,
            [0.4, 0.5, 0.4],
            0.0,
            released as u32,
        );
    }
}

fn retire(runtime: Runtime, world: World<'_>, actor: Entity<'_>, id: Id, expired: bool) -> bool {
    let Some((Some(expected), mut archive)) = read(runtime, world) else {
        return false;
    };
    let Some(record) = archive.remove(id) else {
        return false;
    };
    let mut drops = record.overflow;
    if expired && !runtime.host.settings.destroy_lost_items {
        drops.extend(record.items);
    } else if !expired && !record.items.is_empty() {
        return false;
    }
    let Some(replacement) = archive.encode() else {
        return false;
    };
    if !runtime
        .host
        .discard
        .discard(world, actor, runtime.key, Some(&expected), |_| {
            Some((replacement, drops))
        })
    {
        return false;
    }
    if expired && let Some(owner) = player_id(runtime, world, record.owner) {
        runtime.host.entities.with_entity(world, owner, |entity| {
            if let Some(player) = entity.as_player() {
                runtime.host.chat.send_component(
                    player,
                    r#"{"translate":"quark.misc.totem_darksouls","bold":true}"#,
                    false,
                );
            }
        });
    }
    true
}

fn body_stack(record: &Totem) -> Option<Vec<u8>> {
    let actor_uuid = fastnbt::IntArray::new(
        record
            .id
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| i32::from_be_bytes(*b))
            .collect(),
    );
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:item_model": "quark:moddedmc/parts/totem_of_holding",
            "minecraft:custom_name": record.name.clone(),
            "minecraft:custom_data": {"quark:totem_actor": actor_uuid, "moddedmc:display_full_block_light": 1i8}
        }
    })).ok()
}

fn pose(position: [f64; 3], age: u32, dying: u32) -> ItemDisplay {
    let time = age as f32;
    let dying = dying as f32;
    let scale = (1.0 - dying / 40.0).clamp(0.001, 1.0);
    let bob = if dying > 0.0 {
        dying / 40.0 * 5.0
    } else {
        (time * 0.03).sin() * 0.1
    };
    let angle = (time + dying * 5.0).to_radians() * 0.5;
    ItemDisplay {
        position: [
            position[0],
            position[1] + f64::from(bob + scale * 0.5),
            position[2],
        ],
        rotation: [0.0, angle.sin(), 0.0, angle.cos()],
        scale,
        context: 0,
        interpolation: 1,
    }
}

fn animate(runtime: Runtime, world: World<'_>, record: &Totem) -> bool {
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(projection) = live.get_mut(&(world.id(), record.id)) else {
        return false;
    };
    projection.age = projection.age.wrapping_add(1);
    if record.items.is_empty() && record.overflow.is_empty() {
        projection.dying = projection.dying.saturating_add(1);
    }
    if projection.dying > 40 {
        return true;
    }
    let transform = pose(record.position, projection.age, projection.dying);
    if !projection.body.is_some_and(|body| {
        runtime
            .host
            .interpolation
            .update(world, body, &transform, 1)
    }) && let Some(stack) = body_stack(record)
    {
        projection.body = runtime.host.displays.spawn_item(world, &stack, &transform);
    }
    if projection.dying == 0 {
        runtime.host.effects.particles(
            world,
            "minecraft:portal",
            record.position,
            [0.5, 0.1, 0.5],
            0.0,
            1,
        );
    }
    false
}

pub(crate) fn tick(world: World<'_>, tick: u64) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let active: Vec<_> = if !HAS_LIVE.load(std::sync::atomic::Ordering::Relaxed) {
        Vec::new()
    } else {
        let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if live.is_empty() {
            HAS_LIVE.store(false, std::sync::atomic::Ordering::Relaxed);
            Vec::new()
        } else {
            live.iter()
                .filter(|((w, _), _)| *w == world.id())
                .map(|((_, id), projection)| (*id, projection.entity))
                .collect()
        }
    };
    let hits = if !HAS_HITS.load(std::sync::atomic::Ordering::Relaxed) {
        Vec::new()
    } else {
        let mut hits = HITS.lock().unwrap_or_else(PoisonError::into_inner);
        if hits.is_empty() {
            HAS_HITS.store(false, std::sync::atomic::Ordering::Relaxed);
            Vec::new()
        } else {
            let drained = hits.remove(&world.id()).unwrap_or_default();
            HAS_HITS.store(!hits.is_empty(), std::sync::atomic::Ordering::Relaxed);
            drained
        }
    };
    if active.is_empty() && hits.is_empty() && !tick.is_multiple_of(20) {
        return;
    }
    let _lock = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if tick.is_multiple_of(20) {
        publish_pending(runtime, world);
    }
    for request in hits {
        collect(runtime, world, request);
    }
    for (id, entity_id) in active {
        let Some((_, archive)) = read(runtime, world) else {
            continue;
        };
        let Some(record) = archive
            .get(id)
            .filter(|r| world.dimension_id() == Some(r.dimension.as_str()))
        else {
            continue;
        };
        let expired = runtime.host.settings.dark_souls
            && archive.superseded(id)
            && player_id(runtime, world, record.owner).is_some();
        if expired {
            runtime
                .host
                .entities
                .with_entity(world, entity_id, |actor| {
                    if runtime.host.mobs.uuid(actor) == Some(id) {
                        retire(runtime, world, actor, id, true);
                    }
                });
            continue;
        }
        if !record.overflow.is_empty() {
            recovery::flush(runtime, world, id);
        }
        if animate(runtime, world, record) {
            runtime
                .host
                .entities
                .with_entity(world, entity_id, |actor| {
                    if runtime.host.mobs.uuid(actor) == Some(id) {
                        retire(runtime, world, actor, id, false);
                    }
                });
        }
    }
}
