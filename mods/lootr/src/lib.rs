//! Lootr per-player inventory storage.
mod admin;
mod break_loot;
mod brush;
pub mod journal;
mod lifecycle;
mod native_containers;
mod notifications;
mod pot;
mod progression;
mod scheduler;
mod shards;
pub mod state;
mod structures;
mod team;
mod variants;
mod visual;

use moddedmc_api::{
    InterfaceUnavailable, Mod, Player, RegistrationError, Registry,
    commands::{self, Argument, Branch, Node},
    container_conversion::{self, Candidate, Conversion, Decision},
    container_loot::{self, ContainerLoot},
    content::{self, Content, EntitySnapshot, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, EntitiesExtension, Entity},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, PlayerBlockAction,
        PlayerBlockPermission, RedstoneQuery, UseBlock,
    },
    inventory_menu::{self, Access, Change, MenuKind, Openers, Validated, Validity, ValiditySlots},
    mobs::{self, Mobs, MobsExtension},
    saved_data::{self, Key, SavedData},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};

#[derive(Clone, Copy)]
struct Interfaces {
    conversion: Conversion,
    private_containers: moddedmc_api::private_container::PrivateContainers,
    archive_drops: moddedmc_api::block_output::ArchiveDrops,
    held_archive_drops: moddedmc_api::block_output::HeldArchiveDrops,
    block_outputs: moddedmc_api::block_output::BlockOutputs,
    content: Content,
    effects: Effects,
    physics: moddedmc_api::block_physics::BlockPhysics,
    interaction: Interaction,
    menus: Validated,
    component_titles: inventory_menu::ComponentTitles,
    presentation: Option<moddedmc_api::block_entity_presentation::Variants>,
    openers: Openers,
    admin_menus: inventory_menu::Managed,
    entities: entities::Entities,
    mobs: Mobs,
    saved: SavedData,
    loot: ContainerLoot,
    stacks: ItemStacks,
    tags: Tags,
    status: moddedmc_api::lifecycle::Lifecycle,
    reward_give: moddedmc_api::player_transactions::DurableOverflowGive,
}
#[derive(Clone, Copy)]
struct Runtime {
    api: Interfaces,
    legacy: Key,
    manifest: Key,
    keys: &'static [Key; shards::COUNT],
    previous_keys: [Key; shards::PREVIOUS_COUNT],
    previous_manifest: Key,
    score_keys: [Key; progression::SCORE_SHARDS],
    initial_save: bool,
    menu: MenuKind,
    admin_menu: MenuKind,
    randomise_seed: bool,
}
static API: OnceLock<Interfaces> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());
static POLICY: OnceLock<lifecycle::Config> = OnceLock::new();
static QUEUES: LazyLock<Mutex<HashMap<String, scheduler::Queue>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const SIZE: usize = 27;
fn placement_facing(yaw: f32) -> Option<usize> {
    // Minecraft yaw zero looks south; a chest faces the opposite direction.
    yaw.is_finite()
        .then(|| ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize)
}

// Temporary bounded diagnostics for the protocol-client smoke tests.
static DIAGNOSTICS: AtomicUsize = AtomicUsize::new(0);
fn trace(message: &str) {
    if DIAGNOSTICS.fetch_add(1, Ordering::Relaxed) < 128 {
        moddedmc_api::info(&format!("lootr diagnostic: {message}"));
    }
}

fn failed(message: &str) -> BlockUseResult {
    trace(message);
    BlockUseResult::Fail
}

struct Lootr;

impl Mod for Lootr {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let commands = commands::require()?;
        commands.require_selectors()?;
        commands.require_tree()?;
        let content = content::require()?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::ChestObstruction)?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::CompareTransition)?;
        content.require_extension(WorldExtension::GameTime)?;
        content.require_extension(WorldExtension::StructureBounds)?;
        content.require_block_material()?;
        content.require_state_shapes()?;
        content.require_collision_envelope()?;
        content.require_comparator_output()?;
        content.require_sneak_use()?;
        content.require_external_nbt_events()?;
        moddedmc_api::block_light::require()?;
        moddedmc_api::items::require_block_defaults()?;
        let physics = moddedmc_api::block_physics::require()?;
        physics.require_state_predicates()?;
        physics.require_falling_with_entity()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HeldBlockUse)?;
        interaction.require_extension(InteractionExtension::HeldBlockUseTicks)?;
        interaction.require_extension(InteractionExtension::BlockUseAllowed)?;
        interaction.require_extension(InteractionExtension::Redstone)?;
        interaction.require_extension(InteractionExtension::BlockAttackStart)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::GlobalLookup)?;
        entities.require_extension(EntitiesExtension::ScoreboardTags)?;
        entities.require_extension(EntitiesExtension::SimulatedPlayer)?;
        entities.require_extension(EntitiesExtension::Projectiles)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::CriterionTriggers)?;
        mobs.require_extension(MobsExtension::CustomStatistics)?;
        mobs.require_extension(MobsExtension::AdvancementCompletion)?;
        mobs.require_extension(MobsExtension::ProjectileImpacts)?;
        let effects = effects::require()?;
        effects.require_particle_options()?;
        // Require the joint archive/player/cursor checkpoint, including the
        // authoritative pre-click image. No archive-only fallback is safe.
        inventory_menu::require_durable_checkpoint()?;
        let block_outputs = moddedmc_api::block_output::require()?;
        block_outputs.require_break_drops()?;
        let loot = container_loot::require()?;
        loot.require_first_stack()?;
        let presentation = moddedmc_api::block_entity_presentation::require_variants()
            .ok()
            .filter(|presentation| presentation.set_viewer(visual::viewer));
        let _ = API.set(Interfaces {
            conversion: container_conversion::require()?.require_extended()?,
            private_containers: moddedmc_api::private_container::require()?,
            archive_drops: moddedmc_api::block_output::require_archive_drops()?,
            held_archive_drops: moddedmc_api::block_output::require_held_archive_drops()?,
            block_outputs,
            content,
            effects,
            physics,
            interaction,
            menus: inventory_menu::require_validity()?,
            component_titles: inventory_menu::require_component_titles()?,
            presentation,
            openers: inventory_menu::require_openers()?,
            admin_menus: inventory_menu::require_managed()?,
            entities,
            mobs,
            saved: saved_data::require()?,
            loot,
            stacks: stacks::require()?,
            tags: tags::require()?,
            status: moddedmc_api::lifecycle::require()?.require_components()?,
            reward_give: moddedmc_api::player_transactions::require_durable_overflow_give()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = *API.get().ok_or(RegistrationError::InvalidDefinition)?;
        let randomise_seed = seed_config(std::fs::read_to_string(
            moddedmc_api::data_dir().join("randomise_seed.txt"),
        ))?;
        let policy = refresh_config(std::fs::read_to_string(
            moddedmc_api::data_dir().join("lifecycle.txt"),
        ))?;
        let randomise_seed = policy.randomise_seed.unwrap_or(randomise_seed);
        team::publish(registry)?;
        if policy.team_loot {
            api.mobs
                .require_extension(MobsExtension::PetsSeats)
                .map_err(|_| RegistrationError::InvalidDefinition)?;
            entities::require()
                .and_then(|api| api.require_extension(EntitiesExtension::GlobalLookup))
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        }
        if policy.replace_when_decayed {
            api.content
                .require_extension(WorldExtension::ContentEntityReplacement)
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        }
        let legacy = api.saved.register(registry, "inventories")?;
        let previous_manifest = api.saved.register(registry, "inventories/v2/manifest")?;
        let manifest = api.saved.register(registry, "inventories/v3/manifest")?;
        let mut previous_keys = [legacy; shards::PREVIOUS_COUNT];
        for (i, key) in previous_keys.iter_mut().enumerate() {
            *key = api
                .saved
                .register(registry, &format!("inventories/v2/{i:02x}"))?;
        }
        let mut keys = [legacy; shards::COUNT];
        for (i, key) in keys.iter_mut().enumerate() {
            let prefix = shards::section_prefix(i);
            *key = api
                .saved
                .register(registry, &format!("inventories/v3/{prefix:02x}"))?;
        }
        static KEYS: OnceLock<[Key; shards::COUNT]> = OnceLock::new();
        let keys = KEYS.get_or_init(|| keys);
        let menu = api.menus.register(registry, changed, valid)?;
        let admin_menu = admin::register(api.admin_menus, registry)?;
        progression::register(api.mobs, registry)?;
        api.status.on_player_join(registry, progression::joined)?;
        let score_keys = progression::register_scores(api.saved, registry)?;
        variants::register(
            api.content,
            registry,
            policy.power_comparators,
            api.physics,
            policy.blast_resistance,
        )?;
        api.physics.set_falling_with_entity(
            registry,
            &["lootr:suspicious_sand", "lootr:suspicious_gravel"],
            !policy.brushables_self_support,
            brush::land,
        )?;
        api.content
            .on_tick_with_external_nbt(registry, lifecycle_tick)?;
        api.interaction
            .on_redstone(registry, trapped_signal, trapped_connects)?;
        let mut command_nodes = vec![
            Node {
                parent: None,
                name: "id",
                argument: Argument::Literal,
                tag: Some(1),
            },
            Node {
                parent: None,
                name: "clear",
                argument: Argument::Literal,
                tag: Some(2),
            },
            Node {
                parent: None,
                name: "refresh",
                argument: Argument::Literal,
                tag: Some(3),
            },
            Node {
                parent: None,
                name: "decay",
                argument: Argument::Literal,
                tag: Some(4),
            },
            Node {
                parent: None,
                name: "cclear",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(4),
                name: "entities",
                argument: Argument::Entities,
                tag: Some(5),
            },
            Node {
                parent: Some(1),
                name: "profile",
                argument: Argument::String,
                tag: Some(6),
            },
            Node {
                parent: None,
                name: "openers",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(7),
                name: "x",
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: None,
            },
            Node {
                parent: Some(8),
                name: "y",
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: None,
            },
            Node {
                parent: Some(9),
                name: "z",
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: Some(7),
            },
            Node {
                parent: None,
                name: "open_as",
                argument: Argument::Literal,
                tag: Some(8),
            },
            Node {
                parent: Some(11),
                name: "player",
                argument: Argument::String,
                tag: Some(9),
            },
            Node {
                parent: None,
                name: "open_as_uuid",
                argument: Argument::Literal,
                tag: Some(10),
            },
            Node {
                parent: Some(13),
                name: "uuid",
                argument: Argument::String,
                tag: Some(11),
            },
        ];
        admin::add_creation_nodes(&mut command_nodes);
        admin::add_conversion_nodes(&mut command_nodes);
        let branches: Vec<_> = command_nodes
            .into_iter()
            .map(|node| Branch { node, op_level: 0 })
            .collect();
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_tree(
                registry,
                "lootr",
                "Lootr administration",
                2,
                None,
                &branches,
            )?;
        api.interaction.on_use_block(registry, used)?;
        api.interaction
            .on_block_attack_start(registry, pot::attacked)?;
        api.mobs
            .on_projectile_impact(registry, pot::projectile_hit)?;
        api.interaction
            .on_player_block_permission(registry, block_permission)?;
        if policy.should_drop_player_loot {
            moddedmc_api::equipment::require()
                .and_then(|equipment| equipment.require_living_hands())
                .map_err(|_| RegistrationError::InvalidDefinition)?;
        }
        if policy.should_drop_player_loot || policy.break_to_drop_loot {
            api.block_outputs
                .on_player_break(registry, break_loot::attempt)?;
        }
        if policy.check_world_border {
            api.conversion.register(registry, convert)?;
        } else {
            api.conversion
                .register_ignoring_world_border(registry, convert)?;
        }
        api.private_containers
            .register(registry, native_containers::event)?;
        api.private_containers.end_ship_elytra(
            registry,
            (!policy.disable_conversion
                && !policy.convert_elytras_to_item_frames
                && policy.convert_elytras_to_chests)
                .then_some("lootr:chests/elytra"),
        )?;
        let reduce_files = [
            "ATERNOS_SERVER_ID",
            "EXAROTON_SERVER_ID",
            "LOOTR_REDUCE_DATA_FILE_QUANTITY",
        ]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some());
        let initial_save = policy.save_mode.initial_save(reduce_files);
        POLICY
            .set(policy)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let _ = RUNTIME.set(Runtime {
            api,
            legacy,
            manifest,
            keys,
            previous_keys,
            previous_manifest,
            score_keys,
            initial_save,
            menu,
            admin_menu,
            randomise_seed,
        });
        Ok(())
    }

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        if admin::is_creation_tag(tag) {
            return admin::create(tag, &command);
        }
        if admin::is_conversion_tag(tag) {
            return admin::force_conversion(tag, &command);
        }
        if (7..=11).contains(&tag) {
            return admin::command(tag, &command);
        }
        if tag == 2 {
            command.reply("Must provide player name.");
            return 1;
        }
        if tag == 5 {
            return clear_selected(&command);
        }
        if tag == 6 {
            return clear_profile(&command);
        }
        if !matches!(tag, 1 | 3 | 4) {
            return 0;
        }
        let Some(runtime) = RUNTIME.get().copied() else {
            return 0;
        };
        let Some(player) = &command.player else {
            command.reply("Please stand on a valid Lootr container.");
            return 0;
        };
        let Some(world) = runtime.api.content.command_world(&command) else {
            return 0;
        };
        if tag != 1 && clock(world).is_none() {
            command.reply("Persisted game time unavailable.");
            return 0;
        }
        let point = player.position();
        if ![point.x, point.y, point.z]
            .into_iter()
            .all(|n| n.is_finite() && n >= f64::from(i32::MIN) && n < f64::from(i32::MAX))
        {
            return 0;
        }
        let mut pos = moddedmc_api::Pos {
            x: point.x.floor() as i32,
            y: point.y.floor() as i32,
            z: point.z.floor() as i32,
        };
        if container_kind(runtime.api.content, world, pos).is_none() {
            let Some(y) = pos.y.checked_sub(1) else {
                return 0;
            };
            pos.y = y;
        }
        let Ok(_guard) = LOCK.lock() else { return 0 };
        let Some(dimension) = world.dimension_id() else {
            return 0;
        };
        if site_decaying(dimension, position(pos)) {
            command.reply("Container decay is in progress.");
            return 0;
        }
        if let Some((chest, _)) = chest_data(world, pos) {
            if tag == 1 {
                command.reply(&format!("The ID of this inventory is: {}", chest.id));
            } else if let Some(ticks) = begin_manual_timer(runtime, world, pos, &chest, tag == 4) {
                command.reply(&format!(
                    "Container with ID {} has been set to {} with a delay of {ticks}",
                    chest.id,
                    if tag == 4 { "decay" } else { "refresh" }
                ));
            } else {
                command.reply("Could not persist the lifecycle deadline.");
                return 0;
            }
        } else {
            command.reply("Please stand on a valid Lootr container.");
        }
        1
    }
}

fn clear_selected(command: &moddedmc_api::Command<'_>) -> i32 {
    let (Some(runtime), Ok(commands)) = (RUNTIME.get().copied(), commands::require()) else {
        return 0;
    };
    let Some(policy) = POLICY.get() else {
        return 0;
    };
    let mut success = true;
    let resolved = commands.select(
        command,
        "entities",
        Argument::Entities,
        |world, entity, name| {
            if entity.as_player().is_none() {
                return;
            }
            let Some(owner) = inventory_owner(runtime.api.mobs, entity, policy.team_loot) else {
                success = false;
                return;
            };
            success &= clear_owner(runtime, world, owner, name, command, commands);
        },
    );
    i32::from(resolved && success)
}

fn clear_profile(command: &moddedmc_api::Command<'_>) -> i32 {
    let (Some(runtime), Ok(commands)) = (RUNTIME.get().copied(), commands::require()) else {
        return 0;
    };
    let Some(profile) = commands.string(command, "profile") else {
        return 0;
    };
    if let Some(owner) = admin::uuid(&profile) {
        let Some(world) = runtime.api.content.command_world(command) else {
            commands.failure(command, "A world is required to clear an offline UUID.");
            return 0;
        };
        return i32::from(clear_owner(
            runtime, world, owner, &profile, command, commands,
        ));
    }
    let mut success = false;
    let found = commands.online_player(command, &profile, |world, entity, name| {
        if let Some(owner) = runtime.api.mobs.uuid(entity) {
            success = clear_owner(runtime, world, owner, name, command, commands);
        }
    });
    if found {
        return i32::from(success);
    }
    let (Some(owner), Some(world)) = (
        commands.cached_player_uuid(command, &profile),
        runtime.api.content.command_world(command),
    ) else {
        commands.failure(
            command,
            &format!("Invalid player name: {profile}, profile not found in the cache."),
        );
        return 0;
    };
    i32::from(clear_owner(
        runtime, world, owner, &profile, command, commands,
    ))
}

fn clear_owner(
    runtime: Runtime,
    world: World<'_>,
    owner: [u8; 16],
    name: &str,
    command: &moddedmc_api::Command<'_>,
    commands: commands::Commands,
) -> bool {
    let Ok(_guard) = LOCK.lock() else {
        return false;
    };
    let mut store = ShardStore { runtime, world };
    match shards::clear_player(&mut store, owner, |_, index, bytes, sites| {
        if sites
            .iter()
            .any(|site| site_decaying(&site.dimension, site.position))
        {
            return false;
        }
        if runtime.api.saved.commit(&world, runtime.keys[index], bytes) != Some(true) {
            return false;
        }
        for site in sites {
            let _ = with_queue(&site.dimension, |queue| {
                queue.invalidate(site.position);
                queue.schedule(site.position, Some(0));
            });
        }
        true
    }) {
        Ok(0) => command.reply(&format!("No stored inventories for {name} to clear")),
        Ok(_) => command.reply(&format!("Cleared stored inventories for {name}")),
        Err(count) => {
            commands.failure(command, &format!("Could not finish clearing stored inventories for {name}; {count} inventories cleared before failure"));
            return false;
        }
    }
    true
}

fn refresh_config(value: std::io::Result<String>) -> Result<lifecycle::Config, RegistrationError> {
    match value {
        Ok(value) => lifecycle::Config::parse(&value).ok_or(RegistrationError::InvalidDefinition),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(lifecycle::Config::default())
        }
        Err(_) => Err(RegistrationError::InvalidDefinition),
    }
}

/// The configuration is read once during registration; a missing file uses
/// the upstream default, but malformed or unreadable configuration is rejected.
fn seed_config(value: std::io::Result<String>) -> Result<bool, RegistrationError> {
    match value {
        Ok(value) => match value.trim() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(RegistrationError::InvalidDefinition),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(_) => Err(RegistrationError::InvalidDefinition),
    }
}

struct ShardStore<'a> {
    runtime: Runtime,
    world: World<'a>,
}

impl shards::Store for ShardStore<'_> {
    fn legacy(&self) -> Option<Vec<u8>> {
        self.runtime
            .api
            .saved
            .read(&self.world, self.runtime.legacy)
    }

    fn manifest(&self) -> Option<Vec<u8>> {
        self.runtime
            .api
            .saved
            .read(&self.world, self.runtime.manifest)
    }

    fn write_manifest(&mut self, bytes: &[u8]) -> bool {
        self.runtime
            .api
            .saved
            .write(&self.world, self.runtime.manifest, bytes)
    }

    fn read(&self, index: usize) -> Option<Vec<u8>> {
        self.runtime
            .api
            .saved
            .read(&self.world, *self.runtime.keys.get(index)?)
    }

    fn write(&mut self, index: usize, bytes: &[u8]) -> bool {
        self.runtime
            .keys
            .get(index)
            .is_some_and(|key| self.runtime.api.saved.write(&self.world, *key, bytes))
    }

    fn previous_manifest(&self) -> Option<Vec<u8>> {
        self.runtime
            .api
            .saved
            .read(&self.world, self.runtime.previous_manifest)
    }

    fn read_previous(&self, index: usize) -> Option<Vec<u8>> {
        self.runtime
            .api
            .saved
            .read(&self.world, *self.runtime.previous_keys.get(index)?)
    }

    fn retire_previous(&mut self, index: usize, bytes: &[u8]) -> bool {
        self.runtime
            .previous_keys
            .get(index)
            .is_some_and(|key| self.runtime.api.saved.write(&self.world, *key, bytes))
    }

    fn mark_migrated(&mut self, bytes: &[u8]) -> bool {
        self.runtime
            .api
            .saved
            .write(&self.world, self.runtime.legacy, bytes)
    }
}

/// A live menu can only refer to an already initialized shard; a missing
/// shard must never be recreated by a click or a menu-load callback.
fn archive(runtime: Runtime, world: World<'_>, index: usize) -> Option<shards::Shard> {
    shards::read_initialized(&ShardStore { runtime, world }, index)
}

fn with_queue<T>(dimension: &str, f: impl FnOnce(&mut scheduler::Queue) -> T) -> Option<T> {
    let mut queues = QUEUES.lock().ok()?;
    if let Some(queue) = queues.get_mut(dimension) {
        return Some(f(queue));
    }
    Some(f(queues.entry(dimension.into()).or_default()))
}

fn position(pos: moddedmc_api::Pos) -> scheduler::Position {
    [pos.x, pos.y, pos.z]
}

fn clock(world: World<'_>) -> Option<i64> {
    world.game_time().filter(|now| *now >= 0)
}

fn site_decaying(dimension: &str, pos: scheduler::Position) -> bool {
    // Fail closed on poisoned queue state.
    with_queue(dimension, |q| q.decaying(pos)) != Some(false)
}

/// A reservation spans the unlocked host swap call. All archive operations
/// touching the target check this under LOCK before changing claims.
struct DecayReservation<'a> {
    dimension: &'a str,
    pos: scheduler::Position,
    committed: bool,
}

impl<'a> DecayReservation<'a> {
    fn reserve(dimension: &'a str, pos: scheduler::Position) -> Option<Self> {
        (with_queue(dimension, |q| q.reserve_decay(pos)) == Some(true)).then(|| Self {
            dimension,
            pos,
            committed: false,
        })
    }
}

impl Drop for DecayReservation<'_> {
    fn drop(&mut self) {
        let _ = with_queue(self.dimension, |q| q.finish_decay(self.pos, self.committed));
    }
}

/// Keep the old identity's history so a restored pre-swap world remains due.
fn execute_decay(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    snapshot: &EntitySnapshot,
    mut reservation: DecayReservation<'_>,
) -> bool {
    let Some(config) = POLICY.get() else {
        return false;
    };
    reservation.committed = if config.replace_when_decayed {
        let Some((destination, replacement)) =
            variants::decay_replacement(runtime.api.content, snapshot.state, pos)
        else {
            return false;
        };
        world.compare_replace_entity(pos, snapshot, destination, replacement.as_deref())
    } else {
        decay_with_drops(runtime, world, pos, snapshot).is_some()
    };
    reservation.committed
}

fn decay_with_drops(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    snapshot: &EntitySnapshot,
) -> Option<()> {
    let cell = break_loot::removal(runtime, world, pos, snapshot)?;
    let drops = block_drops(runtime, world, pos, snapshot, &[])?;
    let drops = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    runtime
        .api
        .block_outputs
        .break_drops(world, cell, &drops)
        .then_some(())
}

fn block_drops(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    snapshot: &EntitySnapshot,
    tool: &[u8],
) -> Option<Vec<Vec<u8>>> {
    let variant = variants::kind(runtime.api.content, snapshot.state)?;
    let mut drops =
        runtime
            .api
            .loot
            .roll_block(world, pos, snapshot.state, tool, rand::random())?;
    // The release transfers only the custom name to its corresponding vanilla container.
    let data: ChestData = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    if let Some(name) = &data.name {
        for drop in &mut drops {
            let mut fields: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(drop).ok()?;
            if matches!(fields.get("id"), Some(fastnbt::Value::String(id)) if id == variant.physical || id == variant.vanilla)
            {
                let components = fields
                    .entry("components".into())
                    .or_insert_with(|| fastnbt::Value::Compound(HashMap::new()));
                let fastnbt::Value::Compound(components) = components else {
                    return None;
                };
                components.insert("minecraft:custom_name".into(), name.clone());
                *drop = fastnbt::to_bytes(&fields).ok()?;
            }
        }
    }
    Some(drops)
}

fn next_refresh(archive: &state::Archive, id: &str, config: &lifecycle::Config) -> Option<i64> {
    let schedule = archive.schedule(id)?;
    if !archive.has_claims(id) {
        return None;
    }
    let refresh = config
        .refresh
        .perform_while_ticking
        .then_some(schedule.refresh_at)
        .flatten();
    let decay = config
        .decay
        .perform_while_ticking
        .then_some(schedule.decay_at)
        .flatten();
    refresh.into_iter().chain(decay).min()
}

fn next_probe(
    archive: &state::Archive,
    id: &str,
    config: &lifecycle::Config,
    now: i64,
    tagged: lifecycle::StructureMatches,
) -> Option<i64> {
    if let Some(deadline) = next_refresh(archive, id, config) {
        return scheduler::next_check(deadline, id, config.tick_delay);
    }
    // A block-entity table may be changed without a block state event.
    // Only the opt-in start-while-ticking policy needs occasional probes
    // of already-opened, currently unscheduled containers.
    if ((config.refresh.start_while_ticking && (config.refresh.enabled() || tagged.refresh))
        || (config.decay.start_while_ticking && (config.decay.enabled() || tagged.decay)))
        && archive.has_claims(id)
        && archive
            .schedule(id)
            .is_none_or(|s| s.refresh_at.is_none() && s.decay_at.is_none())
    {
        return scheduler::next_check(now.checked_add(1)?, id, config.tick_delay);
    }
    None
}

fn tagged_policies(tags: Tags) -> lifecycle::StructureMatches {
    lifecycle::StructureMatches {
        refresh: structures::enabled(tags, structures::REFRESH),
        decay: structures::enabled(tags, structures::DECAY),
    }
}

fn structure_policies(
    tags: Tags,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    config: &lifecycle::Config,
) -> lifecycle::StructureMatches {
    lifecycle::StructureMatches {
        refresh: structures::matches(
            tags,
            world,
            pos,
            structures::REFRESH,
            config.perform_piecewise_check,
        ),
        decay: structures::matches(
            tags,
            world,
            pos,
            structures::DECAY,
            config.perform_piecewise_check,
        ),
    }
}

/// Source /lootr refresh resets the deadline even if a timer already exists.
/// The caller holds LOCK; a new timer becomes visible only after the shard write.
fn begin_manual_timer(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    chest: &ChestData,
    decay: bool,
) -> Option<i64> {
    if container_kind(runtime.api.content, world, pos)?.single_slot() {
        return None;
    }
    let now = clock(world)?;
    let config = POLICY.get()?;
    let dimension = world.dimension_id()?;
    let site = state::Site {
        dimension: dimension.into(),
        position: position(pos),
    };
    let index = shards::shard_for(&chest.id)?;
    let mut store = ShardStore { runtime, world };
    let mut shard = shards::load_or_init(&mut store, index)?;
    if !shard.archive.bind_site(&chest.id, &site) {
        return None;
    }
    let mut schedule = shard
        .archive
        .schedule(&chest.id)
        .cloned()
        .unwrap_or_default();
    let ticks = if decay {
        schedule.decay_at = Some(now.checked_add(config.decay.ticks)?);
        config.decay.ticks
    } else {
        schedule.refresh_at = Some(now.checked_add(config.refresh.ticks)?);
        config.refresh.ticks
    };
    if !shard.archive.set_schedule(&chest.id, schedule) {
        return None;
    }
    let bytes = shard.encode()?;
    if !runtime.api.saved.write(&world, runtime.keys[index], &bytes) {
        return None;
    }
    with_queue(dimension, |q| {
        q.set_menu_expiry(
            site.position,
            shard
                .archive
                .schedule(&chest.id)
                .and_then(|s| s.active_menu_deadline(config)),
        );
        q.schedule(
            site.position,
            next_probe(
                &shard.archive,
                &chest.id,
                config,
                now,
                tagged_policies(runtime.api.tags),
            ),
        )
    })?;
    Some(ticks)
}

/// Loaded/state events are cheap, deduplicated queue updates. Only a bounded
/// number of sites can deserialize an archive or write a shard each tick.
/// A persisted timer is rehydrated on load without scanning the world's blocks.
fn lifecycle_tick(world: World<'_>, _: u64, events: &[content::ContentEvent]) {
    let Some(runtime) = RUNTIME.get().copied() else {
        return;
    };
    let Some(config) = POLICY.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    visual::tick_lids(runtime, world, dimension);
    pot::forget_unloaded(world, events);
    let now = clock(world);
    let Some(ready) = with_queue(dimension, |q| {
        for event in events {
            let pos = position(event.position);
            if event.reason == content::UNLOADED {
                q.unload(pos);
            } else if matches!(
                event.reason,
                content::LOADED
                    | content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
                    | content::EXTERNAL_NBT_CHANGED
            ) {
                if variants::kind(runtime.api.content, event.state).is_some() {
                    // A state transition need not invalidate the existing
                    // incarnation; re-probe metadata instead.
                    // Zero is just the queue's immediate-probe priority
                    // if the clock is unavailable, never a lifecycle time.
                    q.schedule(pos, Some(now.unwrap_or(0)));
                } else {
                    q.unload(pos);
                }
            }
        }
        now.map_or_else(Vec::new, |now| q.ready(now))
    }) else {
        return;
    };
    let Some(now) = now else { return };
    for pos in ready {
        refresh_loaded(runtime, world, config, dimension, pos, now);
    }
}

enum LoadedProbe {
    Deadline(i64),
    Decay(EntitySnapshot),
}

fn refresh_loaded(
    runtime: Runtime,
    world: World<'_>,
    config: &lifecycle::Config,
    dimension: &str,
    position: scheduler::Position,
    now: i64,
) {
    let Ok(guard) = LOCK.lock() else { return };
    if site_decaying(dimension, position) {
        let _ = with_queue(dimension, |q| q.schedule(position, now.checked_add(20)));
        return;
    }
    match probe_loaded(runtime, world, config, dimension, position, now) {
        Some(LoadedProbe::Decay(snapshot)) => {
            let Some(reservation) = DecayReservation::reserve(dimension, position) else {
                return;
            };
            // Install bounded retry before releasing LOCK. A later successful
            // open cannot have its new timer overwritten by this old probe.
            let _ = with_queue(dimension, |q| q.schedule(position, now.checked_add(20)));
            drop(guard);
            // Host may close screens synchronously; never hold LOCK across CAS.
            let [x, y, z] = position;
            let pos = moddedmc_api::Pos { x, y, z };
            let _ = execute_decay(runtime, world, pos, &snapshot, reservation);
        }
        result => {
            let deadline = match result {
                Some(LoadedProbe::Deadline(at)) => Some(at),
                _ => None,
            };
            // Publish the result while serialized with the archive operation.
            let _ = with_queue(dimension, |q| q.schedule(position, deadline));
        }
    }
}

fn probe_loaded(
    runtime: Runtime,
    world: World<'_>,
    config: &lifecycle::Config,
    dimension: &str,
    position: scheduler::Position,
    now: i64,
) -> Option<LoadedProbe> {
    let [x, y, z] = position;
    let pos = moddedmc_api::Pos { x, y, z };
    let snapshot = world.entity_snapshot(pos)?;
    let kind = variants::kind(runtime.api.content, snapshot.state)?;
    let chest: ChestData = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let Some(index) = shards::shard_for(&chest.id) else {
        visual::publish(runtime, world, pos, &chest, None);
        return None;
    };
    let site = state::Site {
        dimension: dimension.into(),
        position,
    };
    let mut shard = if runtime.initial_save && chest.protected() {
        let mut store = ShardStore { runtime, world };
        let mut shard = shards::load_or_init(&mut store, index)?;
        if !shard.archive.has_binding(&chest.id) {
            if !shard.archive.bind_site(&chest.id, &site) {
                return None;
            }
            if !chest_matches(world, &site, &chest.id, Some(snapshot.incarnation))
                || !runtime
                    .api
                    .saved
                    .write(&world, runtime.keys[index], &shard.encode()?)
            {
                return now.checked_add(20).map(LoadedProbe::Deadline);
            }
        }
        shard
    } else if let Some(shard) = archive(runtime, world, index) {
        shard
    } else {
        visual::publish(runtime, world, pos, &chest, None);
        return None;
    };
    visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
    if kind.single_slot()
        || !shard.archive.site_available(&chest.id, &site)
        || !shard.archive.has_claims(&chest.id)
    {
        return None;
    }
    let previous = shard.archive.schedule(&chest.id).cloned();
    let structure_matches = structure_policies(runtime.api.tags, world, pos, config);
    let tagged = tagged_policies(runtime.api.tags);
    // Nothing to do for an ordinary container with no running deadline
    // and no enabled start-on-tick filter.
    if previous.is_none()
        && !(config.refresh.start_while_ticking
            && (config.refresh.matches(chest.table.as_deref(), dimension)
                || structure_matches.refresh))
        && !(config.decay.start_while_ticking
            && (config.decay.matches(chest.table.as_deref(), dimension) || structure_matches.decay))
    {
        let _ = with_queue(dimension, |q| q.set_menu_expiry(position, None));
        return next_probe(&shard.archive, &chest.id, config, now, tagged)
            .map(LoadedProbe::Deadline);
    }
    if !shard.archive.bind_site(&chest.id, &site) {
        return None;
    }
    let action = shard.archive.advance_lifecycle(
        &chest.id,
        config,
        now,
        chest.table.as_deref(),
        true,
        structure_matches,
    )?;
    if action == lifecycle::Action::Decay {
        return Some(LoadedProbe::Decay(snapshot));
    }
    if action == lifecycle::Action::Refresh
        || previous.as_ref() != shard.archive.schedule(&chest.id)
    {
        // This only mutates the old identity's saved data, never the block.
        // Recheck the snapshot before the write to avoid a stale event.
        if !chest_matches(world, &site, &chest.id, Some(snapshot.incarnation)) {
            return None;
        }
        let bytes = shard.encode()?;
        if !runtime.api.saved.write(&world, runtime.keys[index], &bytes) {
            return now.checked_add(20).map(LoadedProbe::Deadline);
        }
        visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
        if action == lifecycle::Action::Refresh {
            let _ = with_queue(dimension, |q| q.invalidate(position));
        }
    }
    let expiry = shard
        .archive
        .schedule(&chest.id)
        .and_then(|s| s.active_menu_deadline(config));
    let _ = with_queue(dimension, |q| q.set_menu_expiry(position, expiry));
    next_probe(&shard.archive, &chest.id, config, now, tagged).map(LoadedProbe::Deadline)
}

#[derive(Default, serde::Deserialize)]
struct ChestData {
    #[serde(rename = "id", default)]
    entity_type: String,
    #[serde(rename = "LootrId", default)]
    id: String,
    #[serde(rename = "LootTable", default)]
    table: Option<String>,
    #[serde(rename = "LootTableSeed", default)]
    seed: i64,
    #[serde(rename = "CustomName", alias = "custom_name", default)]
    name: Option<fastnbt::Value>,
    #[serde(rename = "lock", default)]
    lock: Option<fastnbt::Value>,
    #[serde(rename = "Lock", default)]
    legacy_lock: Option<fastnbt::Value>,
    #[serde(rename = "LootrIsCustomInventory", default)]
    reference: i8,
    #[serde(rename = "LootrCustomInventory", default)]
    reference_items: Vec<fastnbt::Value>,
}

impl ChestData {
    fn protected(&self) -> bool {
        self.table.as_ref().is_some_and(|table| !table.is_empty()) || self.reference != 0
    }

    fn locked(&self) -> bool {
        fn present(lock: &fastnbt::Value) -> bool {
            match lock {
                fastnbt::Value::Compound(fields) => !fields.is_empty(),
                fastnbt::Value::String(value) => !value.is_empty(),
                _ => true,
            }
        }
        self.lock.as_ref().is_some_and(present) || self.legacy_lock.as_ref().is_some_and(present)
    }

    fn unlocks(&self, loot: ContainerLoot, actor: Entity<'_>) -> bool {
        if !self.locked() {
            return true;
        }
        let locks: HashMap<_, _> = [("lock", &self.lock), ("Lock", &self.legacy_lock)]
            .into_iter()
            .filter_map(|(name, lock)| lock.as_ref().map(|value| (name, value)))
            .collect();
        fastnbt::to_bytes(&locks).is_ok_and(|nbt| loot.unlocks(actor, &nbt))
    }

    fn title(&self, kind: variants::Variant) -> String {
        let default = if kind.barrel() {
            "Barrel"
        } else if kind.shulker() {
            "Shulker Box"
        } else {
            "Chest"
        };
        let text = match self.name.as_ref() {
            Some(fastnbt::Value::String(text)) => Some(text),
            Some(fastnbt::Value::Compound(fields)) => match fields.get("text") {
                Some(fastnbt::Value::String(text)) => Some(text),
                _ => None,
            },
            _ => None,
        };
        // Native menu ABI accepts at most 256 UTF-8 bytes, not characters.
        // Avoid reserving a claim which cannot be shown due to its title.
        text.filter(|text| !text.is_empty() && text.len() <= 256)
            .map_or_else(|| default.into(), |text| text.clone())
    }

    fn title_component(&self) -> Vec<u8> {
        self.name
            .as_ref()
            .filter(|name| match name {
                fastnbt::Value::String(text) => !text.is_empty(),
                fastnbt::Value::Compound(_) | fastnbt::Value::List(_) => true,
                _ => false,
            })
            .and_then(|name| fastnbt::to_bytes(&HashMap::from([("title", name)])).ok())
            .filter(|bytes| bytes.len() <= moddedmc_api::abi::MAX_MENU_VALIDITY_CONTEXT)
            .unwrap_or_default()
    }

    fn reference_slots(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = vec![None; SIZE];
        if self.reference == 0 {
            return Some(slots);
        }
        if self.reference != 1 || self.reference_items.len() > SIZE {
            return None;
        }
        for item in &self.reference_items {
            let fastnbt::Value::Compound(mut fields) = item.clone() else {
                return None;
            };
            let index = match fields.remove("Slot") {
                None => 0,
                Some(fastnbt::Value::Byte(n)) => usize::try_from(n).ok()?,
                Some(fastnbt::Value::Int(n)) => usize::try_from(n).ok()?,
                _ => return None,
            };
            let target = slots.get_mut(index)?;
            if target.is_some()
                || !matches!(fields.get("id"), Some(fastnbt::Value::String(id)) if !id.is_empty() && id != "minecraft:air" && id != "air")
                || fields
                    .get("components")
                    .is_some_and(|value| !matches!(value, fastnbt::Value::Compound(_)))
            {
                return None;
            }
            match fields.get("count") {
                None => {
                    fields.insert("count".into(), fastnbt::Value::Int(1));
                }
                Some(fastnbt::Value::Int(n)) if (1..=99).contains(n) => {}
                _ => return None,
            }
            let bytes = fastnbt::to_bytes(&fields).ok()?;
            if bytes.len() > moddedmc_api::abi::MAX_STACK_BYTES {
                return None;
            }
            *target = Some(bytes);
        }
        Some(slots)
    }
}

fn can_destroy_or_break(config: &lifecycle::Config, player: Entity<'_>) -> bool {
    config.break_mode == lifecycle::BreakMode::Always
        || (config.enable_fake_player_break && player.is_simulated_player())
}

fn block_permission(ctx: &PlayerBlockPermission<'_>) -> bool {
    if ctx.action == PlayerBlockAction::Place {
        return true;
    }
    let (Some(api), Some(config)) = (API.get(), POLICY.get()) else {
        return false;
    };
    let Some(variant) = variants::kind(api.content, ctx.state) else {
        return true;
    };
    if can_destroy_or_break(config, ctx.player) {
        return true;
    }
    // The Fabric release checks these datapack tags before consulting the
    // block entity. Resolve the current pack data so replacement and nested
    // tag overrides also take effect after a reload.
    let Some(protected) = api.tags.values("block", "lootr:prevent_break") else {
        // A missing built-in tag cannot safely authorize private loot destruction.
        return false;
    };
    if !protected.iter().any(|id| id == variant.id)
        || api.tags.contains("block", "lootr:enable_break", variant.id)
    {
        return true;
    }
    // Read the existing block entity without allocating a loot identity or
    // accessing any private inventory. A missing/malformed snapshot must not
    // authorize the destruction of potentially unclaimed loot.
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return false;
    };
    let Ok(data) = fastnbt::from_bytes::<ChestData>(&snapshot.nbt) else {
        return false;
    };
    if snapshot.state != ctx.state {
        return false;
    }
    if config
        .break_mode
        .permits(data.protected(), ctx.creative, ctx.sneaking)
    {
        return true;
    }
    if (ctx.sneaking || !config.break_to_drop_loot)
        && let Some(player) = ctx.player.as_player()
    {
        notifications::break_denied(api.status, player, config, ctx.creative);
    }
    false
}

fn assign_chest_id(bytes: &[u8], id: &str) -> Option<Vec<u8>> {
    // Preserve metadata owned by the container, including fields we do not interpret.
    let mut fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(bytes).ok()?;
    fields.insert("LootrId".into(), fastnbt::Value::String(id.into()));
    fastnbt::to_bytes(&fields).ok()
}

fn convert(candidate: Candidate<'_>) -> Decision {
    let Some(policy) = POLICY.get() else {
        return Decision::Defer;
    };
    // The release's Conversion.disable prevents automatic conversion, but
    // deliberately leaves existing Lootr blocks and private inventories usable.
    if policy.disable_conversion {
        return Decision::Pass;
    }
    let Some(api) = API.get() else {
        return Decision::Defer;
    };
    let Some(state) = variants::converted(api.content, api.tags, candidate.state) else {
        return Decision::Pass;
    };
    let Ok(metadata) = fastnbt::from_bytes::<ChestData>(candidate.nbt) else {
        return Decision::Pass;
    };
    // BlockEntityTicker checks the actual entity type before conversion,
    // independently of the block's provider tag. Copper chests, for example,
    // share the vanilla chest entity type.
    if metadata.entity_type.is_empty()
        || api.tags.contains(
            "block_entity_type",
            "lootr:convert/blacklist",
            &metadata.entity_type,
        )
    {
        return Decision::Pass;
    }
    if metadata.reference != 0 {
        return Decision::Pass;
    }
    if metadata.locked()
        && variants::kind(api.content, state).is_none_or(|kind| kind.pot() || kind.brushable())
    {
        return Decision::Pass;
    }
    let Some(dimension) = candidate.world.dimension_id() else {
        return Decision::Defer;
    };
    let Some(table) = metadata.table.as_deref() else {
        return Decision::Pass;
    };
    if policy.restrictions.dimension_blocked(dimension) || policy.restrictions.table_blocked(table)
    {
        return Decision::Pass;
    }
    match structures::conversion_allowed(
        api.tags,
        candidate.world,
        candidate.position,
        policy.perform_piecewise_check,
    ) {
        Some(true) => {}
        Some(false) => return Decision::Pass,
        None => return Decision::Defer,
    }
    let Some(nbt) = assign_chest_id(candidate.nbt, &format!("{:032x}", rand::random::<u128>()))
    else {
        return Decision::Defer;
    };
    Decision::Convert { state, nbt }
}

fn container_kind(
    content: Content,
    world: World<'_>,
    pos: moddedmc_api::Pos,
) -> Option<variants::Variant> {
    let mut states = [moddedmc_api::content::UNLOADED_STATE];
    world.read(&[pos], &mut states).then_some(())?;
    variants::kind(content, states[0])
}

fn chest_data(world: World<'_>, pos: moddedmc_api::Pos) -> Option<(ChestData, u64)> {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        trace("world.entity missing");
        return None;
    };
    variants::kind(API.get()?.content, snapshot.state)?;
    let mut data: ChestData = match fastnbt::from_bytes(&snapshot.nbt) {
        Ok(data) => data,
        Err(error) => {
            trace(&format!("chest NBT decoding: {error}"));
            return None;
        }
    };
    if data.id.is_empty() {
        data.id = format!("{:032x}", rand::random::<u128>());
        let bytes = match assign_chest_id(&snapshot.nbt, &data.id) {
            Some(bytes) => bytes,
            None => {
                trace("chest NBT encoding failed");
                return None;
            }
        };
        if !world.compare_entity(pos, &snapshot, &bytes) {
            trace("world.compare_entity failed");
            return None;
        }
    }
    trace("chest_data decoded");
    state::valid_id(&data.id).then_some((data, snapshot.incarnation))
}

// Resolve only when an actual first claim needs loot. A failed roll never
// publishes an empty claim or hides a known missing table behind a generic error.
fn roll_private_loot(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    table: &str,
    seed: i64,
    pos: moddedmc_api::Pos,
    size: usize,
) -> Result<Vec<Option<Vec<u8>>>, &'static str> {
    runtime
        .api
        .loot
        .generate(
            world,
            player,
            table,
            loot_seed(seed, runtime.randomise_seed),
            pos,
            size,
        )
        .ok_or_else(|| {
            if runtime.api.loot.table_exists(world, table) == Some(false) {
                "could not resolve"
            } else {
                "could not resolve or generate"
            }
        })
}

fn report_loot_failure(
    player: &Player<'_>,
    dimension: &str,
    pos: moddedmc_api::Pos,
    table: &str,
    failure: &str,
) {
    let name: String = table.chars().take(256).collect();
    moddedmc_api::warn(&format!(
        "Lootr {failure} loot table {name:?} in {dimension} at {}, {}, {}",
        pos.x, pos.y, pos.z,
    ));
    if POLICY
        .get()
        .is_some_and(|policy| policy.report_unresolved_tables)
    {
        player.send_message(&format!(
            "Lootr could not load loot from table {name:?}. Check the server log. No private inventory was claimed."
        ));
    }
}

fn loot_seed(stored: i64, randomise: bool) -> i64 {
    select_seed(stored, randomise, rand::random)
}

fn select_seed(stored: i64, randomise: bool, generate: impl FnOnce() -> i64) -> i64 {
    if randomise || stored == 0 || stored == -1 {
        generate()
    } else {
        stored
    }
}

fn chest_matches(world: World<'_>, site: &state::Site, id: &str, incarnation: Option<u64>) -> bool {
    if world.dimension_id() != Some(site.dimension.as_str()) {
        return false;
    }
    let [x, y, z] = site.position;
    let pos = moddedmc_api::Pos { x, y, z };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    if incarnation.is_some_and(|expected| expected != snapshot.incarnation)
        || !API
            .get()
            .and_then(|api| variants::kind(api.content, snapshot.state))
            .is_some()
    {
        return false;
    }
    fastnbt::from_bytes::<ChestData>(&snapshot.nbt)
        .ok()
        .is_some_and(|chest| chest.id == id)
}

fn site_matches(world: World<'_>, record: &state::Record) -> bool {
    record.site.as_ref().is_some_and(|site| {
        !site_decaying(&site.dimension, site.position)
            && chest_matches(world, site, &record.container, None)
    })
}

#[derive(serde::Deserialize, serde::Serialize)]
struct ViewContext {
    site: state::Site,
    container: String,
    incarnation: i64,
    epoch: i64,
    // The actual persisted expiry is distinct from a scheduler probe time.
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default)]
    team_owner: Option<String>,
}

/// Java UUID.nameUUIDFromBytes on the scoreboard team's UTF-8 name.
fn owner_for_team(player: [u8; 16], team: Option<&str>) -> [u8; 16] {
    let Some(team) = team else { return player };
    let mut uuid = md5::compute(team.as_bytes()).0;
    uuid[6] = (uuid[6] & 0x0f) | 0x30;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid
}

fn inventory_owner(mobs: Mobs, entity: Entity<'_>, team_loot: bool) -> Option<[u8; 16]> {
    if team_loot {
        team::owner(mobs, entity, POLICY.get()?.pinned_team_resolver.as_deref())
    } else {
        mobs.uuid(entity)
    }
}

fn owner_hex(owner: [u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(owner))
}

fn within_reach(player: &Player<'_>, site: &state::Site) -> bool {
    let [x, y, z] = site.position;
    let pos = player.position();
    let distance = (pos.x - f64::from(x) - 0.5).powi(2)
        + (pos.y - f64::from(y) - 0.5).powi(2)
        + (pos.z - f64::from(z) - 0.5).powi(2);
    player.dimension() == site.dimension && distance.is_finite() && distance <= 64.0
}

fn valid(view: Validity<'_>) -> bool {
    if let Ok(context) = fastnbt::from_bytes::<native_containers::View>(view.context) {
        return native_containers::valid(view, &context);
    }
    let Ok(context) = fastnbt::from_bytes::<ViewContext>(view.context) else {
        trace("validity context decode failed");
        return false;
    };
    valid_context(view.player, view.world, &context)
}

fn valid_context(player: Player<'_>, world: World<'_>, context: &ViewContext) -> bool {
    if !within_reach(&player, &context.site) {
        trace("validity reach failed");
        return false;
    }
    if let Some(expected) = &context.team_owner {
        let Some(runtime) = RUNTIME.get() else {
            return false;
        };
        let current = player.with_entity_context(|_, entity| {
            inventory_owner(runtime.api.mobs, entity, true).map(owner_hex)
        });
        if current.flatten().as_deref() != Some(expected.as_str()) {
            return false;
        }
    }
    let Some(now) = clock(world) else {
        return false;
    };
    if with_queue(&context.site.dimension, |q| {
        q.valid_at(
            context.site.position,
            context.epoch,
            now,
            context.expires_at,
        )
    }) != Some(true)
    {
        return false;
    }
    if !chest_matches(
        world,
        &context.site,
        &context.container,
        Some(context.incarnation as u64),
    ) {
        trace("validity chest identity failed");
        return false;
    }
    true
}

/// Sneaking never creates a private inventory or assigns a new identity.
fn mark_unopened(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    site: &state::Site,
    owner: [u8; 16],
) {
    let Ok(_guard) = LOCK.lock() else { return };
    if site_decaying(&site.dimension, site.position) {
        return;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    if variants::kind(runtime.api.content, snapshot.state).is_none() {
        return;
    }
    let Ok(chest) = fastnbt::from_bytes::<ChestData>(&snapshot.nbt) else {
        return;
    };
    let Some(index) = shards::shard_for(&chest.id) else {
        return;
    };
    let mut store = ShardStore { runtime, world };
    let Some(mut shard) = shards::load_or_init(&mut store, index) else {
        return;
    };
    if !shard.archive.site_available(&chest.id, site)
        || !shard.archive.mark_visual(&chest.id, owner, false)
    {
        return;
    }
    if let Some(bytes) = shard.encode()
        && runtime.api.saved.write(&world, runtime.keys[index], &bytes)
    {
        visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
    }
}

fn used(context: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(runtime) = RUNTIME.get().copied() else {
        return failed("runtime missing");
    };
    if variants::is_trophy(runtime.api.content, context.state) {
        return BlockUseResult::Pass;
    }
    let Some(kind) = variants::kind(runtime.api.content, context.state) else {
        return failed("not a Lootr container");
    };
    let Some(policy) = POLICY.get() else {
        return failed("lifecycle policy unavailable");
    };
    let bypass_spawn_protection = policy.bypass_spawn_protection
        && runtime
            .api
            .tags
            .contains("block", "lootr:interact_whitelist_blocks", kind.id);
    if !context.block_use_allowed(bypass_spawn_protection) {
        return BlockUseResult::Fail;
    }
    if kind.brushable() {
        return brush::used(runtime, context);
    }
    if kind.pot() {
        return pot::used(runtime, context);
    }
    // LootrChestBlock overrides useWithoutItem only. Vanilla runs that
    // fallback for the main hand and does not open a menu from off-hand use.
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    trace("block use hook entered");
    let Some(entity) = context.player else {
        return failed("use context has no player");
    };
    let Some(player) = entity.as_player() else {
        return failed("use context entity is not a player");
    };
    let Some(owner) = inventory_owner(runtime.api.mobs, entity, policy.team_loot) else {
        return failed("owner UUID missing");
    };
    let world = context.world;
    let pos = context.position;
    if clock(world).is_none() {
        return failed("persisted game time unavailable");
    }
    if container_kind(runtime.api.content, world, pos) != Some(kind) {
        return failed("container block state changed");
    }
    if runtime
        .api
        .mobs
        .game_mode(entity)
        .is_none_or(|mode| mode == 3)
    {
        return BlockUseResult::Success;
    }
    let Some(dimension) = world.dimension_id() else {
        return failed("world dimension missing");
    };
    let site = state::Site {
        dimension: dimension.into(),
        position: [pos.x, pos.y, pos.z],
    };
    if !within_reach(&player, &site) {
        trace(&format!(
            "initial reach failed: player dimension {:?}, site dimension {:?}, position {:?}",
            player.dimension(),
            site.dimension,
            player.position()
        ));
        return BlockUseResult::Fail;
    }
    // The Java chest handles sneak-use before checking overhead obstruction.
    // The shulker checks its own lid clearance before either kind of use.
    if kind.shulker()
        && !variants::shulker_lid_clear(runtime.api.content, world, pos, context.state)
    {
        return BlockUseResult::Pass;
    }
    if context.sneaking {
        mark_unopened(runtime, world, pos, &site, owner);
        return BlockUseResult::Success;
    }
    if !kind.barrel() && !kind.shulker() && world.chest_blocked(pos) != Some(false) {
        return BlockUseResult::Success;
    }
    let (index, id, inventory, incarnation, validity_context, title, award, statuses, tracked) = {
        let Ok(guard) = LOCK.lock() else {
            return failed("archive lock poisoned");
        };
        if site_decaying(dimension, site.position) {
            return failed("container decay is in progress");
        }
        let Some(now) = clock(world) else {
            return failed("persisted game time unavailable");
        };
        if container_kind(runtime.api.content, world, pos) != Some(kind) {
            return failed("container state changed before claim");
        }
        let Some((chest, incarnation)) = chest_data(world, pos) else {
            return failed("chest_data failed");
        };
        if !chest.unlocks(runtime.api.loot, entity) {
            return BlockUseResult::Success;
        }
        let title = (chest.title(kind), chest.title_component());
        let tracked = kind.shulker()
            || kind.chest()
            || kind.barrel()
            || (policy.custom_trapped && chest.reference == 1);
        let Some(index) = shards::shard_for(&chest.id) else {
            return failed("invalid shard prefix");
        };
        let mut store = ShardStore { runtime, world };
        let Some(mut shard) = shards::load_or_init(&mut store, index) else {
            return failed("shard initialization failed");
        };
        // Loading or migrating the shard may already have persisted it.
        // A read-only reopen should not rewrite an unchanged participant.
        let Some(before_open) = shard.encode() else {
            return failed("shard baseline encoding failed");
        };
        let data = &mut shard.archive;
        if !data.bind_site(&chest.id, &site) {
            return failed("site binding failed");
        }
        let before_schedule = data.schedule(&chest.id).cloned().unwrap_or_default();
        let Some(action) = data.advance_lifecycle(
            &chest.id,
            policy,
            now,
            chest.table.as_deref(),
            false,
            structure_policies(runtime.api.tags, world, pos, policy),
        ) else {
            return failed("lifecycle site missing");
        };
        let after_schedule = data.schedule(&chest.id).cloned().unwrap_or_default();
        let mut statuses =
            notifications::transition(&before_schedule, &after_schedule, action, now);
        if action == lifecycle::Action::Decay {
            let Some(snapshot) = world.entity_snapshot(pos) else {
                return failed("decay snapshot unavailable");
            };
            if snapshot.incarnation != incarnation
                || variants::kind(runtime.api.content, snapshot.state) != Some(kind)
                || !fastnbt::from_bytes::<ChestData>(&snapshot.nbt)
                    .is_ok_and(|data| data.id == chest.id && data.unlocks(runtime.api.loot, entity))
            {
                return failed("decay snapshot identity changed");
            }
            let Some(reservation) = DecayReservation::reserve(dimension, site.position) else {
                return failed("decay already reserved");
            };
            drop(guard);
            return if execute_decay(runtime, world, pos, &snapshot, reservation) {
                notifications::send(runtime.api.status, player, policy, &statuses);
                BlockUseResult::Success
            } else {
                failed("guarded decay failed")
            };
        }
        if action == lifecycle::Action::Refresh {
            // Persist the deletion even if new loot generation later fails.
            let Some(bytes) = shard.encode() else {
                return failed("refresh encoding failed");
            };
            if !runtime.api.saved.write(&world, runtime.keys[index], &bytes) {
                return failed("refresh save failed");
            }
            visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
            notifications::send(runtime.api.status, player, policy, &statuses);
            statuses.clear();
            if with_queue(dimension, |q| q.invalidate(site.position)).is_none() {
                return failed("view invalidation failed");
            }
        }
        let data = &mut shard.archive;
        let mut table_failure = None;
        let first_open = !data.has_owner_claim(&chest.id, owner);
        let Some(id) = data.open_bounded(&chest.id, owner, SIZE, shards::MAX_ID, || {
            let slots = if chest.reference != 0 {
                chest.reference_slots()
            } else {
                match chest.table.as_deref() {
                    Some(table) => {
                        roll_private_loot(runtime, world, &player, table, chest.seed, pos, SIZE)
                            .map_err(|failure| table_failure = Some(failure))
                            .ok()
                    }
                    None => Some(vec![None; SIZE]),
                }
            }?;
            // Validate through the same host stack codec used to initialize
            // the native menu BEFORE reserving or saving a new claim.
            // Otherwise a typo in a custom item id permanently consumes the
            // claim despite the menu failing to open.
            slots
                .iter()
                .flatten()
                .all(|stack| {
                    runtime
                        .api
                        .stacks
                        .info(stack)
                        .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
                })
                .then_some(slots)
        }) else {
            drop(guard);
            if let (Some(failure), Some(table)) = (table_failure, chest.table.as_deref()) {
                report_loot_failure(&player, dimension, pos, table, failure);
            }
            return failed("archive open / loot generation failed");
        };
        let Some(record) = data.get_mut(id, owner) else {
            return failed("new record lookup failed");
        };
        if record.site.as_ref().is_some_and(|old| old != &site) {
            return failed("record site mismatch");
        }
        record.site = Some(site.clone());
        data.mark_visual(&chest.id, owner, true);
        let expires_at = data
            .schedule(&chest.id)
            .and_then(|schedule| schedule.active_menu_deadline(policy));
        let deadline = next_probe(
            data,
            &chest.id,
            policy,
            now,
            tagged_policies(runtime.api.tags),
        );
        let Some(Some(epoch)) = with_queue(dimension, |q| q.epoch(site.position)) else {
            return failed("view epoch unavailable");
        };
        let Ok(validity_context) = fastnbt::to_bytes(&ViewContext {
            site: site.clone(),
            container: chest.id.clone(),
            incarnation: incarnation as i64,
            epoch,
            expires_at,
            team_owner: policy.team_loot.then(|| owner_hex(owner)),
        }) else {
            return failed("view context encoding failed");
        };
        let Some(inventory) = shards::menu_id(index, id) else {
            return failed("menu id invalid");
        };
        let award = if first_open {
            let Some(award) = progression::book(
                runtime,
                world,
                entity,
                progression::container_trigger(kind),
                &mut shard,
            ) else {
                return failed("could not record progression");
            };
            Some(award)
        } else {
            None
        };
        let Some(bytes) = shard.encode() else {
            return failed("shard encoding failed");
        };
        let saved = if award.is_some() {
            runtime
                .api
                .saved
                .commit(&world, runtime.keys[index], &bytes)
                == Some(true)
        } else {
            bytes == before_open || runtime.api.saved.write(&world, runtime.keys[index], &bytes)
        };
        if !saved {
            return failed("shard save failed");
        }
        visual::publish(runtime, world, pos, &chest, Some(&shard.archive));
        if let Some(award) = award {
            award.committed();
        }
        let _ = with_queue(dimension, |q| {
            q.set_menu_expiry(site.position, expires_at);
            q.schedule(site.position, deadline);
        });
        (
            index,
            id,
            inventory,
            incarnation,
            validity_context,
            title,
            award,
            statuses,
            tracked,
        )
    };
    notifications::send(runtime.api.status, player, policy, &statuses);
    let slots = ValiditySlots {
        world,
        access: &[Access {
            take: true,
            insert: true,
        }; SIZE],
        context: &validity_context,
    };
    let load = || {
        trace("menu initializer entered");
        let _guard = LOCK.lock().ok()?;
        let shard = archive(runtime, world, index)?;
        let record = shard.archive.get(id, owner)?;
        site_matches(world, record).then(|| record.slots())
    };
    let opened = runtime.api.component_titles.open(
        &player,
        runtime.menu,
        inventory,
        (&title.0, &title.1),
        slots,
        tracked.then_some((pos, incarnation)),
        load,
    );
    if let Some(award) = award {
        award.project(runtime, entity);
    }
    if opened {
        if kind.shulker() || kind.chest() || kind.barrel() {
            visual::watch_lid(world, pos);
        }
        if kind.shulker() {
            runtime.api.mobs.award_stat(
                entity,
                "minecraft:custom",
                "minecraft:open_shulker_box",
                1,
            );
        }
        trace("menu opened");
        BlockUseResult::Success
    } else {
        failed("validated menu open rejected")
    }
}

fn trapped_connects(state: u32, _direction: u8) -> bool {
    API.get()
        .and_then(|api| variants::kind(api.content, state))
        .is_some_and(|kind| {
            kind.trapped()
                || (!kind.single_slot() && POLICY.get().is_some_and(|policy| policy.custom_trapped))
        })
}

fn trapped_signal(query: &RedstoneQuery<'_>) -> u8 {
    let Some(api) = API.get() else {
        return 0;
    };
    if !trapped_connects(query.state, query.direction) || (query.direct && query.direction != 1) {
        return 0;
    }
    let count = api.openers.count(query.world, query.position).min(15) as u8;
    if count == 0 {
        return 0;
    }
    // Every menu now tracks viewers for lid presentation. Only an actual
    // trapped chest or a configured reference inventory emits power.
    if variants::kind(api.content, query.state).is_some_and(|kind| kind.trapped()) {
        return count;
    }
    #[derive(serde::Deserialize)]
    struct Reference {
        #[serde(rename = "LootrIsCustomInventory", default)]
        reference: i8,
    }
    if query
        .world
        .entity_snapshot(query.position)
        .and_then(|snapshot| fastnbt::from_bytes::<Reference>(&snapshot.nbt).ok())
        .is_some_and(|data| data.reference == 1)
    {
        count
    } else {
        0
    }
}

fn changed(change: Change<'_>) {
    let Some(runtime) = RUNTIME.get().copied() else {
        return;
    };
    let Some(policy) = POLICY.get() else {
        return;
    };
    let owner = if policy.team_loot {
        let Some(owner) = entities::require()
            .ok()
            .and_then(|entities| {
                entities.with_entity_uuid(change.world, change.player_uuid, |_, entity| {
                    inventory_owner(runtime.api.mobs, entity, true)
                })
            })
            .flatten()
        else {
            return;
        };
        owner
    } else {
        change.player_uuid
    };
    changed_owner(runtime, policy, change, owner, None);
}

fn changed_owner(
    runtime: Runtime,
    policy: &lifecycle::Config,
    mut change: Change<'_>,
    owner: [u8; 16],
    expected: Option<&ViewContext>,
) {
    let Ok(_guard) = LOCK.lock() else { return };
    let Some(now) = clock(change.world) else {
        return;
    };
    let Some((index, id)) = shards::split_menu(change.inventory) else {
        return;
    };
    let Some(mut shard) = archive(runtime, change.world, index) else {
        return;
    };
    let Some(record) = shard.archive.get(id, owner) else {
        return;
    };
    if expected.is_some_and(|context| {
        record.container != context.container
            || record.site.as_ref() != Some(&context.site)
            || with_queue(&context.site.dimension, |queue| {
                queue.valid_at(
                    context.site.position,
                    context.epoch,
                    now,
                    context.expires_at,
                )
            }) != Some(true)
            || !chest_matches(
                change.world,
                &context.site,
                &context.container,
                Some(context.incarnation as u64),
            )
    }) {
        return;
    }
    // The budgeted scheduler may not yet have serviced a due claim. Also
    // reject a click while an identity-bound decay replacement is in flight.
    if shard.archive.claim_due(&record.container, policy, now)
        || record
            .site
            .as_ref()
            .is_some_and(|site| site_decaying(&site.dimension, site.position))
    {
        return;
    }
    let Some(record) = shard.archive.get_mut(id, owner) else {
        return;
    };
    if let Some(native) = &record.native {
        if expected.is_some()
            || !native_containers::valid_change(runtime, change.world, change.player_uuid, native)
        {
            return;
        }
    } else if !site_matches(change.world, record) {
        return;
    }
    // Refuse a transaction that would discard displaced items.
    if change.overflow().len() != 0 {
        return;
    }
    // Validate complete native stack after-images before persisting them.
    if !change.slots().flatten().all(|bytes| {
        runtime
            .api
            .stacks
            .info(bytes)
            .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
    }) {
        return;
    }
    let Some(before) = change.before_slots() else {
        trace("menu preimage unavailable; rejected click");
        return;
    };
    if record.replace_if_matches(before, change.slots()).is_none() {
        trace("menu preimage or proposed stack mismatch; rejected click");
        return;
    }
    if let Some(bytes) = shard.encode() {
        change.commit(runtime.keys[index], &bytes);
    }
}

moddedmc_api::export_mod!(Lootr);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn scoreboard_team_owners_share_one_persisted_claim() {
        let alice = [1; 16];
        let bob = [2; 16];
        let red = owner_for_team(alice, Some("red"));
        assert_eq!(owner_hex(red), "bda9643ac6603722a28f238714274da4");
        assert_eq!(red, owner_for_team(bob, Some("red")));
        assert_ne!(red, owner_for_team(bob, Some("blue")));
        assert_eq!(owner_for_team(alice, None), alice);
        assert_eq!(owner_for_team(bob, None), bob);
        let mut archive = state::Archive::default();
        let chest = "00000000000000000000000000000001";
        let id = archive
            .open_bounded(chest, red, SIZE, shards::MAX_ID, || Some(vec![None; SIZE]))
            .unwrap();
        assert_eq!(
            archive.open_bounded(
                chest,
                owner_for_team(bob, Some("red")),
                SIZE,
                shards::MAX_ID,
                || None
            ),
            Some(id)
        );
        assert!(archive.get(id, bob).is_none());
        assert!(!lifecycle::Config::default().team_loot);
        assert!(
            lifecycle::Config::parse("team_loot=true")
                .unwrap()
                .team_loot
        );
        assert!(lifecycle::Config::parse("team_loot=1").is_none());
    }

    #[test]
    fn unchanged_private_claim_reopens_without_a_shard_write() {
        let chest = "00000000000000000000000000000001";
        let owner = [1; 16];
        let site = state::Site {
            dimension: "minecraft:overworld".into(),
            position: [1025, 100, 1025],
        };
        let mut archive = state::Archive::default();
        assert!(archive.bind_site(chest, &site));
        let id = archive
            .open_bounded(chest, owner, SIZE, shards::MAX_ID, || {
                Some(vec![None; SIZE])
            })
            .unwrap();
        archive.get_mut(id, owner).unwrap().site = Some(site.clone());
        let mut shard = shards::Shard::new(0, archive);
        let baseline = shard.encode().unwrap();
        assert!(shard.archive.bind_site(chest, &site));
        assert_eq!(
            shard
                .archive
                .open_bounded(chest, owner, SIZE, shards::MAX_ID, || panic!(
                    "reopen rerolled claim"
                )),
            Some(id)
        );
        assert!(!shard.archive.mark_visual(chest, owner, true));
        assert_eq!(shard.encode().unwrap(), baseline);
        let other = [2; 16];
        assert!(
            shard
                .archive
                .open_bounded(chest, other, SIZE, shards::MAX_ID, || Some(vec![
                    None;
                    SIZE
                ]))
                .is_some()
        );
        assert_ne!(shard.encode().unwrap(), baseline);
    }

    #[test]
    fn menu_context_preserves_absolute_expiry_not_scheduler_probe() {
        let site = state::Site {
            dimension: "minecraft:overworld".into(),
            position: [7, 80, -2],
        };
        let mut queue = scheduler::Queue::default();
        let epoch = queue.epoch(site.position).unwrap();
        queue.schedule(site.position, Some(200));
        for expires_at in [None, Some(120)] {
            let context = ViewContext {
                site: site.clone(),
                container: "00000000000000000000000000000001".into(),
                incarnation: 17,
                epoch,
                expires_at,
                team_owner: None,
            };
            let restored: ViewContext =
                fastnbt::from_bytes(&fastnbt::to_bytes(&context).unwrap()).unwrap();
            assert_eq!(restored.expires_at, expires_at);
            assert_eq!(restored.epoch, epoch);
        }
        assert_eq!(queue.ready(200), vec![site.position]);
        assert!(queue.valid(site.position, epoch));
    }

    #[test]
    fn placement_faces_opposite_horizontal_view() {
        for (yaw, facing) in [(0., 0), (90., 1), (180., 2), (270., 3), (-90., 3)] {
            assert_eq!(placement_facing(yaw), Some(facing));
        }
        assert_eq!(placement_facing(44.9), Some(0));
        assert_eq!(placement_facing(45.), Some(1));
        assert_eq!(placement_facing(-45.), Some(0));
        assert_eq!(placement_facing(f32::NAN), None);
    }

    #[test]
    fn reference_inventory_keeps_slot_components_and_lock_is_not_bypassed() {
        use fastnbt::Value;
        use std::collections::HashMap;
        let mut data = ChestData {
            reference: 1,
            reference_items: vec![Value::Compound(HashMap::from([
                ("Slot".into(), Value::Byte(5)),
                ("id".into(), Value::String("minecraft:diamond".into())),
                ("count".into(), Value::Int(7)),
                ("components".into(), Value::Compound(HashMap::new())),
            ]))],
            name: Some(Value::String("Private diamonds".into())),
            ..ChestData::default()
        };
        assert_eq!(data.title(variants::VARIANTS[0]), "Private diamonds");
        assert!(!data.locked());
        let slots = data.reference_slots().unwrap();
        assert_eq!(slots.iter().filter(|slot| slot.is_some()).count(), 1);
        let stack: HashMap<String, Value> =
            fastnbt::from_bytes(slots[5].as_ref().unwrap()).unwrap();
        assert_eq!(stack.get("count"), Some(&Value::Int(7)));
        assert!(!stack.contains_key("Slot"));
        data.reference_items.push(data.reference_items[0].clone());
        assert!(data.reference_slots().is_none());
        data.lock = Some(Value::Compound(HashMap::from([(
            "items".into(),
            Value::String("minecraft:diamond".into()),
        )])));
        assert!(data.locked());
    }

    #[test]
    fn malformed_reference_items_and_long_title_fail_safely() {
        use fastnbt::Value;
        use std::collections::HashMap;
        let item = |id: &str, count: Value, components: Value| {
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), count),
                ("components".into(), components),
            ]))
        };
        let compound = || Value::Compound(HashMap::new());
        let mut data = ChestData {
            reference: 1,
            ..ChestData::default()
        };
        for invalid in [
            item("minecraft:air", Value::Int(1), compound()),
            item("minecraft:diamond", Value::Int(0), compound()),
            item("minecraft:diamond", Value::Int(100), compound()),
            item(
                "minecraft:diamond",
                Value::Int(1),
                Value::String("bad".into()),
            ),
        ] {
            data.reference_items = vec![invalid];
            assert!(data.reference_slots().is_none());
        }
        data.reference_items = vec![Value::Compound(HashMap::from([(
            "id".into(),
            Value::String("minecraft:diamond".into()),
        )]))];
        let slots = data.reference_slots().unwrap();
        let stack: HashMap<String, Value> =
            fastnbt::from_bytes(slots[0].as_ref().unwrap()).unwrap();
        assert_eq!(stack.get("count"), Some(&Value::Int(1)));
        data.name = Some(Value::String("é".repeat(129)));
        assert_eq!(data.title(variants::VARIANTS[2]), "Barrel");
        data.name = Some(Value::String("é".repeat(128)));
        assert_eq!(data.title(variants::VARIANTS[2]).len(), 256);
    }

    #[test]
    fn native_title_preserves_translation_and_style() {
        use fastnbt::Value;
        let name = Value::Compound(HashMap::from([
            ("translate".into(), Value::String("container.chest".into())),
            ("color".into(), Value::String("gold".into())),
        ]));
        let mut data = ChestData {
            name: Some(name.clone()),
            ..ChestData::default()
        };
        let title: HashMap<String, Value> = fastnbt::from_bytes(&data.title_component()).unwrap();
        assert_eq!(title.get("title"), Some(&name));
        data.name = Some(Value::String("x".repeat(4096)));
        assert!(data.title_component().is_empty());
    }

    #[test]
    fn assigning_identity_preserves_container_metadata() {
        use fastnbt::Value;
        use std::collections::HashMap;
        let original = HashMap::from([
            (
                "LootTable".to_owned(),
                Value::String("minecraft:chests/simple_dungeon".into()),
            ),
            ("LootTableSeed".to_owned(), Value::Long(-42)),
            ("CustomName".to_owned(), Value::String("Example".into())),
            (
                "Unrecognised".to_owned(),
                Value::Compound(HashMap::from([("flag".into(), Value::Byte(1))])),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&original).unwrap();
        let id = "a1234567890123456789012345678901";
        let updated = assign_chest_id(&bytes, id).unwrap();
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&updated).unwrap();
        assert_eq!(fields.remove("LootrId"), Some(Value::String(id.into())));
        assert_eq!(fields, original);
    }

    #[test]
    fn explicit_seed_is_preserved_when_randomisation_is_off() {
        for seed in [1, 12345, -42, i64::MAX, i64::MIN] {
            assert_eq!(loot_seed(seed, false), seed);
            assert_eq!(
                select_seed(seed, false, || panic!("explicit seed rerolled")),
                seed
            );
            assert_eq!(select_seed(seed, true, || 123), 123);
        }
        for seed in [0, -1] {
            assert_eq!(select_seed(seed, false, || 456), 456);
            assert_eq!(select_seed(seed, true, || 789), 789);
        }
    }

    #[test]
    fn seed_configuration_defaults_only_for_missing_file() {
        use std::io::{Error, ErrorKind};
        assert!(seed_config(Err(Error::from(ErrorKind::NotFound))).unwrap());
        assert!(seed_config(Ok("true\r\n".into())).unwrap());
        assert!(!seed_config(Ok(" false ".into())).unwrap());
        for invalid in ["", "TRUE", "0", "false\ntrue"] {
            assert!(seed_config(Ok(invalid.into())).is_err());
        }
        assert!(seed_config(Err(Error::from(ErrorKind::PermissionDenied))).is_err());
        assert!(seed_config(Err(Error::from(ErrorKind::InvalidData))).is_err());
    }

    #[test]
    fn refresh_configuration_requires_explicit_supported_policy() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            refresh_config(Err(Error::from(ErrorKind::NotFound))).unwrap(),
            lifecycle::Config::default()
        );
        let config = refresh_config(Ok("refresh_all=true\nrefresh_value=100".into())).unwrap();
        assert!(config.refresh.all);
        assert_eq!(config.refresh.ticks, 100);
        let destruct = refresh_config(Ok("decay_all=true".into())).unwrap();
        assert!(destruct.decay.all && !destruct.replace_when_decayed);
        for invalid in ["refresh_value=-1", "unknown=true"] {
            assert!(refresh_config(Ok(invalid.into())).is_err());
        }
        let guarded =
            refresh_config(Ok("decay_all=true\nreplace_when_decayed=true".into())).unwrap();
        assert!(guarded.decay.all && guarded.replace_when_decayed);
        assert!(refresh_config(Err(Error::from(ErrorKind::PermissionDenied))).is_err());
    }

    #[test]
    fn pending_refresh_index_ignores_unclaimed_and_open_only_timers() {
        let id = "00000000000000000000000000000001";
        let mut archive = state::Archive::default();
        let site = state::Site {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
        };
        assert!(archive.bind_site(id, &site));
        assert!(archive.set_schedule(
            id,
            lifecycle::Schedule {
                refresh_at: Some(20),
                decay_at: None
            }
        ));
        let mut config = lifecycle::Config::default();
        assert_eq!(next_refresh(&archive, id, &config), None);
        archive
            .open(id, [1; 16], SIZE, || Some(vec![None; SIZE]))
            .unwrap();
        assert_eq!(next_refresh(&archive, id, &config), Some(20));
        config.refresh.perform_while_ticking = false;
        assert_eq!(next_refresh(&archive, id, &config), None);
        config.refresh.perform_while_ticking = true;
        assert!(archive.set_schedule(
            id,
            lifecycle::Schedule {
                refresh_at: Some(20),
                decay_at: Some(19)
            }
        ));
        assert_eq!(next_refresh(&archive, id, &config), Some(19));
        config.replace_when_decayed = true;
        assert_eq!(next_refresh(&archive, id, &config), Some(19));
        config.refresh.perform_while_ticking = false;
        assert_eq!(next_refresh(&archive, id, &config), Some(19));
        config.decay.perform_while_ticking = false;
        assert_eq!(next_refresh(&archive, id, &config), None);
        config.refresh.perform_while_ticking = true;
        config.replace_when_decayed = false;
        config.refresh.all = true;
        config.refresh.start_while_ticking = true;
        assert!(archive.set_schedule(id, lifecycle::Schedule::default()));
        assert_eq!(
            next_probe(
                &archive,
                id,
                &config,
                100,
                lifecycle::StructureMatches::default()
            ),
            Some(120)
        );
    }
}
