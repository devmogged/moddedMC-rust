//! The server-side port of Corpse 1.1.22+26.4.

mod history;
mod menus;
mod records;
mod rules;
mod settings;
mod smoke;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    block_output::{self, ArchiveDiscard, ArchiveDrops, ArchiveEdit},
    commands::{self, Argument, Branch, Commands, Node},
    content::{self, Content, ContentEvent, World},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, EntityChange, SET_MOTION},
    fluid_world::{self, FluidGeometry},
    inventory_menu::{self, Actions, MenuKind},
    mobs::{self, Mobs, MobsExtension},
    native_entity::{self, Actor, ActorKind, Actors, Event, Model, Phase, SleepingVisual, Spawn},
    player_actions::{self, ACTION_PRESSED, PlayerActions},
    player_death::{self, Death, DeathWithKeptInventory, PlayerDeaths},
    saved_data::{self, Key, SavedData},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use serde::Deserialize;

use menus::open_inventory;
use records::{Archive, Grave, SavedStack, unblob};
use rules::Lifetime;
use settings::{now_millis, settings};

const MODERATOR_LEVEL: u8 = 1;
const ADMIN_LEVEL: u8 = 3;
const RECOVER_COMMAND: u64 = 0;
const PERSONAL_HISTORY: u64 = 1;
const PLAYER_HISTORY: u64 = 2;
const UUID_HISTORY: u64 = 3;
const NEVER_EMPTY: u32 = u32::MAX;
const DEATH_HISTORY_ACTION: &str = "corpse:death_history";
/// History is trimmed past this, leaving room in the saved-data key for the new death itself.
const ARCHIVE_BUDGET: usize = moddedmc_api::abi::MAX_SAVED_DATA_BYTES / 4 * 3;

#[derive(Clone, Copy)]
struct Interfaces {
    content: Content,
    actors: Actors,
    entities: Entities,
    effects: Effects,
    mobs: Mobs,
    menus: Actions,
    player_actions: Option<PlayerActions>,
    commands: Option<Commands>,
    death: PlayerDeaths,
    saved: SavedData,
    stacks: ItemStacks,
    archive_drops: ArchiveDrops,
    archive_discard: ArchiveDiscard,
    fire: Option<FireDamage>,
}

#[derive(Clone, Copy)]
struct Runtime {
    interfaces: Interfaces,
    key: Key,
    preview_key: Key,
    actor: ActorKind,
    menu: MenuKind,
}

static INTERFACES: OnceLock<Interfaces> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static ARCHIVE_LOCK: Mutex<()> = Mutex::new(());
static SPILLING: LazyLock<Mutex<HashSet<[u8; 16]>>> = LazyLock::new(Mutex::default);
#[derive(Clone, Copy)]
struct Removal {
    id: i64,
    forced: bool,
}

#[derive(Clone, Copy)]
struct FireDamage {
    tags: Tags,
    fluid: FluidGeometry,
}

type Expiring = HashMap<usize, HashMap<[u8; 16], Removal>>;
static EXPIRING: LazyLock<Mutex<Expiring>> = LazyLock::new(Mutex::default);
static HAS_EXPIRING: AtomicBool = AtomicBool::new(false);
static INVENTORY_REVISION: AtomicU64 = AtomicU64::new(0);
type EmptyCache = HashMap<[u8; 16], (u64, bool)>;
static EMPTY: LazyLock<Mutex<EmptyCache>> = LazyLock::new(Mutex::default);

struct Corpse;

impl Mod for Corpse {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Players)?;
        let effects = effects::require()?;
        effects.require_particle_options()?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        let actors = native_entity::require()?;
        actors.require_horizontal_visual()?;
        let fire = if settings().lava_damage {
            actors.require_damage_details()?;
            Some(FireDamage {
                tags: tags::require()?,
                fluid: fluid_world::require_geometry()?,
            })
        } else {
            None
        };
        let _ = INTERFACES.set(Interfaces {
            content: content::require()?,
            actors,
            entities,
            effects,
            mobs,
            menus: inventory_menu::require_actions()?,
            player_actions: player_actions::require().ok(),
            commands: commands::require()
                .ok()
                .filter(|commands| commands.require_tree().is_ok()),
            death: player_death::require()?,
            saved: saved_data::require()?,
            stacks: stacks::require()?,
            archive_drops: block_output::require_archive_drops()?,
            archive_discard: block_output::require_archive_discard()?,
            fire,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let &interfaces = INTERFACES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let key = interfaces.saved.register(registry, "deaths")?;
        let preview_key = interfaces.saved.register(registry, "history_preview")?;
        let actor = interfaces.actors.register(registry, actor_event)?;
        if interfaces.fire.is_some() {
            interfaces.actors.on_damage(registry, on_damage)?;
        }
        let menu = interfaces
            .menus
            .menus()
            .register(registry, menus::changed)?;
        interfaces.menus.on_action(registry, menus::clicked)?;
        if let Ok(death) = player_death::require_inventories() {
            death.on_drops(registry, capture)?;
        } else if let Ok(death) = player_death::require_context() {
            death.on_drops(registry, capture)?;
        } else {
            interfaces.death.on_drops(registry, capture)?;
        }
        if let Ok(death) = player_death::require_kept_inventory() {
            death.observe(registry, capture_kept)?;
        }
        interfaces.content.on_tick(registry, retry_pending)?;
        registry.add_command(
            "corpse_recover",
            "Recover your saved items at a missing corpse",
            RECOVER_COMMAND,
        )?;
        if let Some(commands) = interfaces.commands {
            commands.add_tree(
                registry,
                "deathhistory",
                "Open death history",
                0,
                Some(PERSONAL_HISTORY),
                &[
                    Branch {
                        node: Node {
                            parent: None,
                            name: "player",
                            argument: Argument::Player,
                            tag: Some(PLAYER_HISTORY),
                        },
                        op_level: MODERATOR_LEVEL,
                    },
                    Branch {
                        node: Node {
                            parent: None,
                            name: "player_uuid",
                            argument: Argument::Uuid,
                            tag: Some(UUID_HISTORY),
                        },
                        op_level: MODERATOR_LEVEL,
                    },
                ],
            )?;
        } else {
            registry.add_command("deathhistory", "Open your death history", PERSONAL_HISTORY)?;
        }
        if let Some(actions) = interfaces.player_actions {
            actions.add(
                registry,
                DEATH_HISTORY_ACTION,
                "key.corpse.death_history",
                "key.keyboard.u",
                ACTION_PRESSED,
                history_key,
            )?;
        }
        let _ = RUNTIME.set(Runtime {
            interfaces,
            key,
            preview_key,
            actor,
            menu,
        });
        moddedmc_api::services::corpse::publish(registry, capture_mob)?;
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Some(&runtime), Some(player)) = (RUNTIME.get(), command.player) else {
            return 0;
        };
        if tag == PERSONAL_HISTORY {
            return i32::from(
                player.with_entity_context(|world, _| history::personal(runtime, world, &player))
                    == Some(true),
            );
        }
        if matches!(tag, PLAYER_HISTORY | UUID_HISTORY) {
            return i32::from(history::moderated(runtime, player, tag, &command));
        }
        let Some(uuid) = player_uuid(runtime, &player).filter(|_| tag == RECOVER_COMMAND) else {
            return 0;
        };
        i32::from(
            player.with_entity_context(|world, _| {
                let Some(dimension) = world.dimension_id() else {
                    return false;
                };
                let pos = player.position();
                let near = archive(runtime, world, |current| {
                    current
                        .deaths
                        .iter()
                        .rev()
                        .find(|grave| {
                            available(grave, dimension)
                                && !grave.is_empty()
                                && grave.owns(&uuid)
                                && distance_squared(grave.body_position, [pos.x, pos.y, pos.z])
                                    <= 16.0
                        })
                        .map(|grave| grave.id)
                })
                .flatten();
                if let Some(id) = near {
                    open_inventory(runtime, world, &player, id)
                } else {
                    player.send_message("You have no recoverable corpse nearby.");
                    false
                }
            }) == Some(true),
        )
    }

    fn menu_click(&self, player: Player<'_>, action: &str) {
        history::click(player, action);
    }
}

fn history_key(world: World<'_>, entity: entities::Entity<'_>, action: &str, phase: u8) {
    if action == DEATH_HISTORY_ACTION
        && phase == ACTION_PRESSED
        && let (Some(&runtime), Some(player)) = (RUNTIME.get(), entity.as_player())
    {
        history::personal(runtime, world, &player);
    }
}

fn archive<T>(
    runtime: Runtime,
    world: World<'_>,
    visit: impl FnOnce(&mut Archive) -> T,
) -> Option<T> {
    // Dimensions in one save share the same key. Read the current save under the
    // same lock used for writes, including when another dimension changed it.
    let _guard = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut current = match runtime.interfaces.saved.read(&world, runtime.key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok()?,
        None => Archive::default(),
    };
    Some(visit(&mut current))
}

fn capture(mut death: Death<'_>) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let Some(dimension) = death.world.dimension_id() else {
        return;
    };
    let mut items = Vec::new();
    let mut additional = Vec::new();
    for drop in death.drops() {
        if runtime.interfaces.stacks.info(drop.stack).is_none() {
            return;
        }
        let saved = SavedStack::new(drop.slot as i32, drop.stack);
        if drop.is_additional() {
            additional.push(saved);
        } else {
            items.push(saved);
        }
    }
    let Some(profile) = runtime.interfaces.actors.player_profile(&death.player) else {
        return;
    };
    let world = death.world;
    let player = death.player;
    let player_uuid = death.player_uuid;
    let position = death.position;
    save_player_grave(
        runtime,
        world,
        |id| {
            let mut grave = Grave::player(
                id,
                dimension,
                &player,
                player_uuid,
                position,
                profile,
                items,
            );
            grave.add_death_items(additional)?;
            Some(grave)
        },
        |grave, bytes| {
            if grave.is_empty() {
                commit_empty_grave(runtime, world, bytes)
            } else {
                death.claim(runtime.key, bytes)
            }
        },
    );
}

fn capture_kept(death: DeathWithKeptInventory<'_>) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    let (Some(dimension), Some(profile)) = (
        death.world.dimension_id(),
        runtime.interfaces.actors.player_profile(&death.player),
    ) else {
        return;
    };
    let equipment = death
        .player
        .with_entity_context(|_, entity| {
            equipment_slots(entity.player_selected_slot().unwrap_or(0) as i32)
                .into_iter()
                .filter_map(|slot| {
                    let bytes = entity.player_inventory_stack(slot as u32)?;
                    Some(SavedStack::new(slot, &bytes))
                })
                .collect()
        })
        .unwrap_or_default();
    save_player_grave(
        runtime,
        death.world,
        |id| {
            let mut grave = Grave::player(
                id,
                dimension,
                &death.player,
                death.player_uuid,
                death.position,
                profile,
                Vec::new(),
            );
            grave.kept_equipment = equipment;
            Some(grave)
        },
        |_, bytes| commit_empty_grave(runtime, death.world, bytes),
    );
}

fn commit_empty_grave(runtime: Runtime, world: World<'_>, bytes: &[u8]) -> bool {
    let saved = runtime.interfaces.saved;
    saved
        .commit(&world, runtime.key, bytes)
        .unwrap_or_else(|| saved.write(&world, runtime.key, bytes))
}

fn save_player_grave(
    runtime: Runtime,
    world: World<'_>,
    create: impl FnOnce(i64) -> Option<Grave>,
    commit: impl FnOnce(&Grave, &[u8]) -> bool,
) {
    let saved = archive(runtime, world, |current| {
        let id = i64::from(u32::try_from(current.next_id.checked_add(1)?).ok()?);
        let grave = create(id)?;
        for old in &mut current.deaths {
            old.prune_history(grave.created_at);
        }
        let dropped = current.compact(grave.created_at, ARCHIVE_BUDGET);
        if dropped > 0 {
            moddedmc_api::warn(&format!(
                "Corpse: forgot the {dropped} oldest death history entries to keep room for new corpses."
            ));
        }
        current.next_id = id;
        current.deaths.push(grave.clone());
        let bytes = fastnbt::to_bytes(current).ok()?;
        commit(&grave, &bytes).then_some(grave)
    })
    .flatten();
    if let Some(grave) = saved {
        spawn(runtime, world, &grave);
    }
}

fn capture_mob(
    world: World<'_>,
    entity: moddedmc_api::entities::Entity<'_>,
    drops: &[(i32, &[u8])],
) -> bool {
    let Some(&runtime) = RUNTIME.get() else {
        return false;
    };
    let (Some(dimension), Some(view), Some(uuid)) = (
        world.dimension_id(),
        entity.view(),
        runtime.interfaces.mobs.uuid(entity),
    ) else {
        return false;
    };
    let mut items = Vec::new();
    let mut overflow = Vec::new();
    for &(slot, stack) in drops {
        if runtime.interfaces.stacks.info(stack).is_none() {
            return false;
        }
        if (0..=40).contains(&slot) && !items.iter().any(|item: &SavedStack| item.slot == slot) {
            items.push(SavedStack::new(slot, stack));
        } else {
            overflow.push(records::blob(stack));
        }
    }
    let name = entity.display_name().unwrap_or_else(|| "Recruit".into());
    let saved = archive(runtime, world, |current| {
        let id = i64::from(u32::try_from(current.next_id.checked_add(1)?).ok()?);
        let grave = Grave::mob(
            id,
            dimension,
            uuid,
            name,
            view.position,
            view.yaw,
            items,
            overflow,
        )?;
        current.compact(grave.created_at, ARCHIVE_BUDGET);
        current.next_id = id;
        current.deaths.push(grave.clone());
        let bytes = fastnbt::to_bytes(current).ok()?;
        runtime
            .interfaces
            .saved
            .write(&world, runtime.key, &bytes)
            .then_some(grave)
    })
    .flatten();
    if let Some(grave) = saved {
        HAS_PENDING.store(true, Ordering::Relaxed);
        spawn(runtime, world, &grave);
        true
    } else {
        false
    }
}

static HAS_PENDING: AtomicBool = AtomicBool::new(true);

fn retry_pending(world: World<'_>, tick: u64, _: &[ContentEvent]) {
    let Some(&runtime) = RUNTIME.get() else {
        return;
    };
    expire_queued(runtime, world);
    if !tick.is_multiple_of(20) || !HAS_PENDING.load(Ordering::Relaxed) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Some((pending, any_pending)) = archive(runtime, world, |current| {
        let mut any = false;
        let mut in_dim = Vec::new();
        for grave in &current.deaths {
            if grave.pending && grave.present {
                any = true;
                if grave.dimension == dimension {
                    in_dim.push(grave.clone());
                }
            }
        }
        (in_dim, any)
    }) else {
        return;
    };
    if !any_pending {
        HAS_PENDING.store(false, Ordering::Relaxed);
    }
    for grave in &pending {
        spawn(runtime, world, grave);
    }
}

fn spawn(runtime: Runtime, world: World<'_>, grave: &Grave) {
    let Some(uuid) = grave.uuid() else {
        return;
    };
    let mut position = grave.body_position;
    if let Some(min_y) = min_height(world) {
        position[1] = position[1].max(min_y);
    }
    position[1] = clear_floor_overlap(world, position);
    runtime.interfaces.actors.spawn(
        &world,
        runtime.actor,
        &Spawn {
            uuid,
            position,
            width: 2.0,
            height: 0.5,
            physics: true,
            data: &actor_data(grave.id, Lifetime::default()),
        },
    );
}

fn clear_floor_overlap(world: World<'_>, [x, y, z]: [f64; 3]) -> f64 {
    let block = Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    };
    let x = x - f64::from(block.x);
    let local_y = y - f64::from(block.y);
    let z = z - f64::from(block.z);
    let Some(shapes) = world.collision_shape(block) else {
        return y;
    };
    // The dying player's feet can be just below the surface on the final movement
    // tick. Entity sweeps cannot land on a collision box they already overlap.
    shapes
        .into_iter()
        .filter_map(|shape| {
            let gap = shape.max[1] - local_y;
            ((0.0..=0.125).contains(&gap)
                && shape.min[0] <= x
                && x <= shape.max[0]
                && shape.min[2] <= z
                && z <= shape.max[2])
                .then_some(y + gap)
        })
        .fold(y, f64::max)
}

fn actor_data(id: i64, life: Lifetime) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&id.to_le_bytes());
    bytes[8..12].copy_from_slice(&life.age_ticks.to_le_bytes());
    bytes[12..].copy_from_slice(&life.first_empty_tick.unwrap_or(NEVER_EMPTY).to_le_bytes());
    bytes
}

fn read_actor_data(actor: Actor<'_>) -> Option<(i64, Lifetime)> {
    let bytes = actor.data()?;
    let id = i64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
    let age_ticks = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
    let empty = u32::from_le_bytes(bytes.get(12..)?.try_into().ok()?);
    Some((
        id,
        Lifetime {
            age_ticks,
            first_empty_tick: (empty != NEVER_EMPTY).then_some(empty),
        },
    ))
}

fn actor_event(event: Event<'_>) -> bool {
    let Some(&runtime) = RUNTIME.get() else {
        return false;
    };
    let Some((id, mut life)) = read_actor_data(event.actor) else {
        return false;
    };
    let Some(dimension) = event.world.dimension_id() else {
        return false;
    };
    let policy = settings().life;
    match event.phase {
        Phase::Loaded => {
            let grave = archive(runtime, event.world, |current| current.get(id).cloned()).flatten();
            let Some(grave) = grave.filter(|grave| {
                grave.uuid() == Some(event.actor.uuid) && grave.dimension == dimension
            }) else {
                moddedmc_api::info("Corpse archive record is unavailable. The carrier was kept.");
                return false;
            };
            if !grave.present {
                event.actor.entity.discard();
                return false;
            }
            if !render(event.actor, &grave, life.age_ticks >= policy.skeleton_after) {
                return false;
            }
            remember_position(runtime, &event, id);
        }
        Phase::Tick => {
            if runtime
                .interfaces
                .fire
                .is_some_and(|fire| fire.touches_lava(event.world, event.actor.entity))
                || advance_motion(event.actor, event.world)
            {
                queue_removal(event.world, event.actor.uuid, Removal { id, forced: true });
                return true;
            }
            let was_skeleton = life.age_ticks >= policy.skeleton_after;
            let Some(empty) = is_empty(runtime, &event, id) else {
                return false;
            };
            let result = life.tick(empty, policy);
            event.actor.set_data(&actor_data(id, life));
            if result.remove {
                // Archive discard is admitted only during the serial content tick.
                queue_removal(event.world, event.actor.uuid, Removal { id, forced: false });
            }
            if result.is_skeleton != was_skeleton {
                let grave =
                    archive(runtime, event.world, |current| current.get(id).cloned()).flatten();
                if let Some(grave) = grave {
                    render(event.actor, &grave, true);
                }
            }
        }
        Phase::Used => {
            let Some(player) = event.player else {
                return false;
            };
            let access = settings().access;
            if access.only_owner {
                let is_owner = player_uuid(runtime, &player).is_some_and(|uuid| {
                    archive(runtime, event.world, |current| {
                        current.get(id).is_some_and(|grave| {
                            grave.uuid() == Some(event.actor.uuid) && grave.owns(&uuid)
                        })
                    }) == Some(true)
                });
                let is_admin = player
                    .permission_level()
                    .is_some_and(|level| level >= ADMIN_LEVEL);
                if !access.permits(is_owner, is_admin, life.age_ticks >= policy.skeleton_after) {
                    return true;
                }
            }
            return open_inventory(runtime, event.world, &player, id);
        }
        Phase::Removed => spill(runtime, event, id),
        Phase::Unloaded => {
            EMPTY
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&event.actor.uuid);
            remember_position(runtime, &event, id);
        }
    }
    true
}

fn remember_position(runtime: Runtime, event: &Event<'_>, id: i64) {
    let Some(view) = event.actor.entity.view() else {
        return;
    };
    archive(runtime, event.world, |current| {
        let Some(grave) = current
            .get_mut(id)
            .filter(|grave| grave.present && grave.uuid() == Some(event.actor.uuid))
        else {
            return;
        };
        if !grave.pending && grave.body_position == view.position {
            return;
        }
        grave.pending = false;
        grave.body_position = view.position;
        if let Ok(bytes) = fastnbt::to_bytes(current) {
            runtime
                .interfaces
                .saved
                .write(&event.world, runtime.key, &bytes);
        }
    });
}

fn is_empty(runtime: Runtime, event: &Event<'_>, id: i64) -> Option<bool> {
    let revision = INVENTORY_REVISION.load(Ordering::Acquire);
    if let Some((read_at, empty)) = EMPTY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&event.actor.uuid)
        .copied()
        && read_at == revision
    {
        return Some(empty);
    }
    let empty = archive(runtime, event.world, |current| {
        current
            .get(id)
            .filter(|grave| grave.uuid() == Some(event.actor.uuid))
            .map(Grave::is_empty)
    })
    .flatten()?;
    EMPTY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(event.actor.uuid, (revision, empty));
    Some(empty)
}

fn distance_squared(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.into_iter()
        .zip(right)
        .map(|(left, right)| (left - right).powi(2))
        .sum()
}

fn player_uuid(runtime: Runtime, player: &Player<'_>) -> Option<[u8; 16]> {
    profile_uuid(&runtime.interfaces.actors.player_profile(player)?)
}

fn profile_uuid(profile: &[u8]) -> Option<[u8; 16]> {
    #[derive(Deserialize)]
    struct Identity {
        id: fastnbt::IntArray,
    }
    let identity = fastnbt::from_bytes::<Identity>(profile).ok()?;
    let values: &[i32; 4] = (&identity.id[..]).try_into().ok()?;
    let mut result = [0; 16];
    for (bytes, value) in result.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        bytes.copy_from_slice(&value.to_be_bytes());
    }
    Some(result)
}

/// Returns true when the corpse has fallen past the vanilla void boundary.
fn advance_motion(actor: Actor<'_>, world: World<'_>) -> bool {
    let Some(view) = actor.entity.view() else {
        return false;
    };
    let [x, y, z] = view.position;
    let [vx, vy, vz] = view.motion;
    let min_y = min_height(world);
    let fall = settings().fall_into_void;
    if let Some(min_y) = min_y {
        if fall && y < min_y - 64.0 {
            return true;
        }
        if !fall && y < min_y {
            actor.entity.set_position([x, min_y, z]);
        }
    }
    let eye = Pos {
        x: x.floor() as i32,
        y: (y + 0.425).floor() as i32,
        z: z.floor() as i32,
    };
    let floating = matches!(
        world.fluid_id(eye).as_deref(),
        Some(
            "minecraft:water"
                | "minecraft:flowing_water"
                | "minecraft:lava"
                | "minecraft:flowing_lava"
        )
    );
    let vy = if floating {
        vy + if vy < 0.0 {
            0.01
        } else if vy < 0.03 {
            0.0005
        } else {
            0.0
        }
    } else if fall || min_y.is_none_or(|min_y| y > min_y) {
        (vy - 0.0625).max(-2.0)
    } else {
        0.0
    };
    let motion = [vx * 0.75, vy, vz * 0.75];
    actor.entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..EntityChange::default()
    });
    actor.entity.move_by(motion);
    false
}

fn min_height(world: World<'_>) -> Option<f64> {
    world.min_y().map(f64::from)
}

#[derive(Deserialize)]
struct ProfileSettings {
    #[serde(default)]
    hotbar_slot: i32,
}

fn equipment_slots(held: i32) -> [i32; 6] {
    [held, 40, 36, 37, 38, 39]
}

fn render(actor: Actor<'_>, grave: &Grave, skeleton: bool) -> bool {
    let profile = grave.profile();
    let held =
        fastnbt::from_bytes::<ProfileSettings>(&profile).map_or(0, |profile| profile.hotbar_slot);
    let equipment = equipment_slots(held).map(|key| {
        if !settings().show_equipment {
            return None;
        }
        grave
            .kept_equipment
            .iter()
            .chain(&grave.original)
            .find(|stack| stack.slot == key)
            .map(SavedStack::bytes)
    });
    actor.show_horizontal(
        &SleepingVisual {
            model: if skeleton {
                Model::Skeleton
            } else {
                Model::Player
            },
            yaw: grave.yaw,
            offset: [0.0; 3],
            profile: Some(&profile),
            equipment: std::array::from_fn(|index| equipment[index].as_deref()),
        },
        settings().lie_on_face,
    )
}

fn available(grave: &Grave, dimension: &str) -> bool {
    grave.present
        && grave.dimension == dimension
        && grave.uuid().is_some_and(|uuid| {
            !SPILLING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&uuid)
        })
}

struct Spill([u8; 16]);

impl Spill {
    fn claim(uuid: [u8; 16]) -> Option<Self> {
        SPILLING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(uuid)
            .then(|| Self(uuid))
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        SPILLING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn queue_removal(world: World<'_>, uuid: [u8; 16], removal: Removal) {
    HAS_EXPIRING.store(true, Ordering::Relaxed);
    EXPIRING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_default()
        .entry(uuid)
        .and_modify(|existing| existing.forced |= removal.forced)
        .or_insert(removal);
}

fn on_damage(event: native_entity::DamageEvent<'_>) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    let Some(fire) = runtime.interfaces.fire else {
        return false;
    };
    if event.amount < 2.0
        || !event
            .registry_key
            .is_some_and(|kind| fire.tags.contains("damage_type", "minecraft:is_fire", kind))
    {
        return false;
    }
    let (Some(uuid), Some(data)) = (
        runtime.interfaces.mobs.uuid(event.actor),
        runtime.interfaces.actors.data(event.actor),
    ) else {
        return false;
    };
    let Some(id) = data
        .get(..8)
        .and_then(|bytes| bytes.try_into().ok())
        .map(i64::from_le_bytes)
    else {
        return false;
    };
    queue_removal(event.world, uuid, Removal { id, forced: true });
    true
}

impl FireDamage {
    fn touches_lava(self, world: World<'_>, entity: entities::Entity<'_>) -> bool {
        let Some(body) = entity.body() else {
            return false;
        };
        let min = body.min.map(|value| value + 0.001);
        let max = body.max.map(|value| value - 0.001);
        for x in min[0].floor() as i32..max[0].ceil() as i32 {
            for y in min[1].floor() as i32..max[1].ceil() as i32 {
                for z in min[2].floor() as i32..max[2].ceil() as i32 {
                    let pos = Pos { x, y, z };
                    if world
                        .fluid_id(pos)
                        .is_some_and(|id| self.tags.contains("fluid", "minecraft:lava", &id))
                        && self
                            .fluid
                            .heights(world, pos)
                            .is_some_and(|height| f64::from(y) + f64::from(height.height) >= min[1])
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn expire_queued(runtime: Runtime, world: World<'_>) {
    if !HAS_EXPIRING.load(Ordering::Relaxed) {
        return;
    }
    let queued = {
        let mut expiring = EXPIRING.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = expiring.remove(&world.id());
        if expiring.is_empty() {
            HAS_EXPIRING.store(false, Ordering::Relaxed);
        }
        queued
    };
    let (Some(queued), Some(dimension)) = (queued, world.dimension_id()) else {
        return;
    };
    for (uuid, removal) in queued {
        let Some(entity_id) = runtime.interfaces.mobs.by_uuid(world, &uuid) else {
            continue;
        };
        runtime
            .interfaces
            .entities
            .with_entity(world, entity_id, |entity| {
                let retired = expire(runtime, world, dimension, entity, uuid, removal);
                if removal.forced && retired != Some(true) {
                    queue_removal(world, uuid, removal);
                }
            });
    }
}

fn expire(
    runtime: Runtime,
    world: World<'_>,
    dimension: &str,
    entity: entities::Entity<'_>,
    uuid: [u8; 16],
    removal: Removal,
) -> Option<bool> {
    if runtime.interfaces.mobs.uuid(entity)? != uuid {
        return None;
    }
    let position = entity.view()?.position;
    let _archive = ARCHIVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let saved = runtime.interfaces.saved;
    let expected = saved.read(&world, runtime.key)?;
    let mut replacement: Archive = fastnbt::from_bytes(&expected).ok()?;
    let grave = replacement.get_mut(removal.id).filter(|grave| {
        grave.present && grave.dimension == dimension && grave.uuid() == Some(uuid)
    })?;
    // An empty timer can be queued right before a player refills the corpse.
    // Only a still-active force timer may release items from that corpse.
    if !grave.is_empty() && !removal.forced && !force_expiry(runtime, entity) {
        return None;
    }
    let yaw = grave.yaw;
    let stacks = grave.take_expiry_drops();
    let retire = grave.is_empty();
    if retire {
        grave.finish_spill(position);
        grave.prune_history(now_millis());
    }
    let replacement = fastnbt::to_bytes(&replacement).ok()?;
    let _spill = Spill::claim(uuid)?;
    // Loading and unloading can stage a position-only change in memory.
    // Persist the exact preimage under the same lock as all Corpse writers.
    if saved.commit(&world, runtime.key, &expected) != Some(true) {
        return None;
    }
    let applied = if retire {
        runtime.interfaces.archive_discard.discard(
            world,
            entity,
            runtime.key,
            Some(&expected),
            |_| Some((replacement, stacks)),
        )
    } else {
        // Each published batch debits these exact slots. The live carrier
        // keeps the remainder until it can be retired in a later tick.
        let stacks: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
        runtime.interfaces.archive_drops.spawn(
            world,
            position,
            &stacks,
            ArchiveEdit {
                key: runtime.key,
                expected: Some(&expected),
                replacement: &replacement,
            },
            None,
        )
    };
    if applied {
        INVENTORY_REVISION.fetch_add(1, Ordering::Release);
    }
    drop(_archive);
    if applied && retire {
        smoke::emit(
            runtime.interfaces.effects,
            runtime.interfaces.entities,
            world,
            position,
            yaw,
        );
    }
    applied.then_some(retire)
}

fn force_expiry(runtime: Runtime, entity: entities::Entity<'_>) -> bool {
    let Some(limit) = settings().life.force_despawn_after else {
        return false;
    };
    runtime
        .interfaces
        .actors
        .data(entity)
        .and_then(|data| Some(u32::from_le_bytes(data.get(8..12)?.try_into().ok()?)))
        .is_some_and(|age| age > limit)
}

fn spill(runtime: Runtime, event: Event<'_>, id: i64) {
    EMPTY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&event.actor.uuid);
    // The journaled removal calls Removed synchronously under ARCHIVE_LOCK.
    if SPILLING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&event.actor.uuid)
    {
        return;
    }
    let Some(view) = event.actor.entity.view() else {
        return;
    };
    let started = archive(runtime, event.world, |current| {
        let mut grave = current
            .get(id)
            .filter(|grave| grave.present && grave.uuid() == Some(event.actor.uuid))?
            .clone();
        grave.migrate_overflow()?;
        if !grave.can_restore_spill() {
            return None;
        }
        let spill = Spill::claim(event.actor.uuid)?;
        if !current.claim_spill(id, view.position, |claimed| {
            let Ok(bytes) = fastnbt::to_bytes(claimed) else {
                return Some(false);
            };
            runtime
                .interfaces
                .saved
                .commit(&event.world, runtime.key, &bytes)
        }) {
            moddedmc_api::warn("Corpse spill claim failed; the saved items remain recoverable.");
            return None;
        }
        Some((spill, grave))
    })
    .flatten();
    let Some((_spill, mut grave)) = started else {
        return;
    };
    let yaw = grave.yaw;
    let failed = |bytes: &[u8]| {
        runtime
            .interfaces
            .stacks
            .spawn(event.world, view.position, [0.0, 0.2, 0.0], bytes)
            .is_none()
    };
    grave.items.retain(|stack| failed(&stack.bytes()));
    let mut failed_overflow = Vec::new();
    for page in std::mem::take(&mut grave.pages) {
        failed_overflow.extend(
            page.slots
                .into_iter()
                .filter(|bytes| !bytes.is_empty() && failed(&unblob(bytes))),
        );
    }
    if grave.append_overflow(failed_overflow).is_none() {
        return;
    }
    grave.present = !grave.is_empty();
    grave.pending = grave.present;
    if grave.pending {
        HAS_PENDING.store(true, Ordering::Relaxed);
    }
    grave.body_position = view.position;
    grave.prune_history(now_millis());
    archive(runtime, event.world, |current| {
        let Some(record) = current.get_mut(id) else {
            return;
        };
        *record = grave;
        if let Ok(bytes) = fastnbt::to_bytes(current) {
            let saved = runtime.interfaces.saved;
            let written = match saved.commit(&event.world, runtime.key, &bytes) {
                Some(true) => true,
                Some(false) => {
                    // Only failed spawns are restored; staging them cannot replay a
                    // successful spawn because the original claim was already persisted.
                    moddedmc_api::warn(
                        "Corpse spill remainder could not be committed; staging for the next save.",
                    );
                    saved.write(&event.world, runtime.key, &bytes)
                }
                None => saved.write(&event.world, runtime.key, &bytes),
            };
            if written {
                INVENTORY_REVISION.fetch_add(1, Ordering::Release);
            }
        }
    });
    smoke::emit(
        runtime.interfaces.effects,
        runtime.interfaces.entities,
        event.world,
        view.position,
        yaw,
    );
}

moddedmc_api::export_mod!(Corpse);
